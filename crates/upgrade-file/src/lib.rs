//! The upgrade file, `wrenway-<version>-<platform>[-debug].img.zst`: one platform's new system
//! version, which a box writes into its other slot (`docs/design/upgrades.md`, ADR 0014). It is the
//! image itself, compressed with Zstandard: the file the owner flashes to install is the one a box
//! takes to upgrade.
//!
//! A box reads it as a stream, straight off a USB stick, without room to unpack it:
//!
//! 1. At [`MANIFEST_AT`], in the image's first mebibyte, between the GPT's partition entries and
//!    the first partition, which nothing else uses: a tar archive (ustar) of the [`MANIFEST`]
//!    ([`Manifest`], as JSON), its [`SIGNATURE`] (Ed25519, [`sign`], [`verify`]) and the
//!    [`SIGNERS`] file the build carried (`release/signers.md`, signed by the root, [`signers`]),
//!    or empty. The signers file isn't part of the manifest: only the root's signature vouches for
//!    it. [`manifest_block`] makes it.
//! 2. The payloads, each a range of the image's bytes the manifest names, in the image's order: a
//!    partition whole, the used part of one, or the kernel image's file in the EFI system
//!    partition. Each is checked by its SHA-256 as it is written.
//!
//! `cargo xtask image` writes it; the box reads it ([`open`], [`Image`]) and decides whether to
//! take it ([`check`]). Everything here is pure, over [`std::io`].

pub mod signers;

pub use signers::Signers;

use std::{
    cmp::Ordering,
    io::{self, BufReader, Read, Write},
    path::Path,
};

use ring::{
    digest::{Context, SHA256},
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use serde::{Deserialize, Serialize};

/// The format this crate writes and reads: 3, the image as the upgrade file. (2 was a tar archive
/// of the payloads, `.wwupdate`.)
pub const FORMAT: u32 = 3;

/// Where the manifest's archive starts in the image: 64 KiB in, past the GPT's partition entries
/// (which end at 17 KiB).
pub const MANIFEST_AT: u64 = 64 * 1024;

/// Where the manifest's archive must end, and the payloads may start: the image's first partition
/// starts here or later.
pub const MANIFEST_END: u64 = 1024 * 1024;

/// The manifest's name in the archive: its first member.
pub const MANIFEST: &str = "manifest.json";

/// The signature's name in the archive: its second member.
pub const SIGNATURE: &str = "manifest.sig";

/// The signers file's name in the archive: its third member, empty when the build had none.
pub const SIGNERS: &str = "signers.md";

/// An upgrade file's extension: the compressed image's.
pub const EXTENSION: &str = "img.zst";

/// The platforms, as the manifest and the file's name spell them.
pub const X86_64: &str = "x86-64";
pub const RPI5: &str = "rpi5";

/// The profiles, as the manifest spells them.
pub const SHIPPED: &str = "shipped";
pub const DEBUG: &str = "debug";

/// The largest manifest a box reads: far more than one with a few payloads takes.
const MOST_MANIFEST: u64 = 64 * 1024;

/// The largest signers file a box reads: a line per signer, and later per genuine release. With the
/// manifest, it must fit before [`MANIFEST_END`].
const MOST_SIGNERS: u64 = 768 * 1024;

/// An upgrade file's name: `wrenway-0.2.0-rpi5.img.zst`, `wrenway-0.2.0-x86-64-debug.img.zst`.
pub fn file_name(version: &str, platform: &str, profile: &str) -> String {
    file_name_for(version, &box_name(platform, profile))
}

/// What a box is called in the names of its upgrade files: `rpi5`, `x86-64-debug`.
pub fn box_name(platform: &str, profile: &str) -> String {
    let debug = if profile == DEBUG { "-debug" } else { "" };
    format!("{platform}{debug}")
}

/// The name of the upgrade file that brings `version` to a box called `box_name` ([`box_name`]).
pub fn file_name_for(version: &str, box_name: &str) -> String {
    format!("wrenway-{version}-{box_name}.{EXTENSION}")
}

/// The version that the file called `name` brings to a box called `box_name`, when it is an upgrade file
/// for one: [`file_name_for`], the other way.
pub fn version_in<'a>(name: &'a str, box_name: &str) -> Option<&'a str> {
    let rest = name.strip_prefix("wrenway-")?.strip_suffix(EXTENSION)?.strip_suffix('.')?;
    rest.strip_suffix(box_name)?.strip_suffix('-')
}

/// What an upgrade file holds, as its manifest says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// [`FORMAT`].
    pub format: u32,
    /// [`X86_64`] or [`RPI5`].
    pub platform: String,
    /// [`SHIPPED`] or [`DEBUG`].
    pub profile: String,
    /// The system version, as the image's `IMAGE_VERSION` says it (`0.2.0`).
    pub version: String,
    /// The new slot's verity root hash, as its kernel's command line names it (`usrhash=`).
    pub usrhash: String,
    /// The disk layout the box needs: its version (1 for the first platform's installed disk and
    /// for the Raspberry Pi's card with a boot partition per slot).
    pub layout: u32,
    /// What it writes, in the image's order.
    pub payloads: Vec<Payload>,
}

/// One payload: a range of the image's bytes, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    /// Where it goes in the other slot.
    pub target: Target,
    /// Where it starts in the image, in bytes.
    pub offset: u64,
    /// Its size, in bytes.
    pub size: u64,
    /// Its SHA-256, as lowercase hex.
    pub sha256: String,
    /// For `/usr` and its verity hashes: the partition's UUID, which the kernel's command line finds
    /// it by (the halves of `usrhash`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    /// For `/usr` and its verity hashes: the partition's label, `wrenway_<version>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Where a payload goes in the other slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    /// The slot's own boot partition, whole (a Raspberry Pi's, which its firmware reads).
    Boot,
    /// The slot's unified kernel image, a file in the EFI system partition (the first platform's).
    Uki,
    /// The slot's `/usr` partition, whole.
    Usr,
    /// The slot's verity hashes partition, whole.
    UsrVerity,
}

impl Target {
    /// Its name, as the manifest spells it, for messages.
    pub fn name(self) -> &'static str {
        match self {
            Target::Boot => "boot",
            Target::Uki => "uki",
            Target::Usr => "usr",
            Target::UsrVerity => "usr-verity",
        }
    }
}

impl Manifest {
    /// The manifest as the archive holds it.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a manifest always serializes")
    }

    /// The payload going to `target`, if the manifest has one.
    pub fn payload(&self, target: Target) -> Option<&Payload> {
        self.payloads.iter().find(|p| p.target == target)
    }

    /// Whether the payloads lie in the image as a stream can read them: in its order, each after
    /// the one before and all after the manifest's archive.
    fn in_order(&self) -> bool {
        let mut end = MANIFEST_END;
        self.payloads.iter().all(|p| {
            let ok = p.offset >= end;
            end = p.offset.saturating_add(p.size);
            ok
        })
    }
}

/// Why a box doesn't take an upgrade file. Each is one line on the Settings tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Not an upgrade file, or a broken one.
    Unreadable,
    /// Not signed by a key the box carries.
    NotSigned,
    /// For another platform.
    AnotherPlatform,
    /// Of the other profile (debug or shipped).
    AnotherProfile,
    /// Needs another disk layout: a card written again, say.
    AnotherLayout,
    /// Older than the running version.
    Older,
    /// The very build the box runs.
    Running,
}

impl Refusal {
    /// Why, in a person's words, for logs.
    pub fn text(&self) -> &'static str {
        match self {
            Refusal::Unreadable => "isn't a readable upgrade file",
            Refusal::NotSigned => "isn't signed by a key this box takes",
            Refusal::AnotherPlatform => "is for another platform",
            Refusal::AnotherProfile => "is of the other profile (debug or shipped)",
            Refusal::AnotherLayout => "needs another disk layout",
            Refusal::Older => "is older than the running version",
            Refusal::Running => "is the build this box runs",
        }
    }
}

/// What a box is, for [`check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub platform: String,
    pub profile: String,
    pub version: String,
    pub usrhash: String,
    pub layout: u32,
}

/// Whether a box that is `running` takes the file whose (verified) manifest is `manifest`: of its
/// platform, profile and layout, not older than its version, and not the build it runs. Another
/// build of the same version is taken.
pub fn check(manifest: &Manifest, running: &Running) -> Result<(), Refusal> {
    if manifest.format != FORMAT {
        return Err(Refusal::Unreadable);
    }
    if manifest.platform != running.platform {
        return Err(Refusal::AnotherPlatform);
    }
    if manifest.profile != running.profile {
        return Err(Refusal::AnotherProfile);
    }
    if manifest.layout != running.layout {
        return Err(Refusal::AnotherLayout);
    }
    if older(&manifest.version, &running.version) {
        return Err(Refusal::Older);
    }
    if manifest.usrhash == running.usrhash {
        return Err(Refusal::Running);
    }
    Ok(())
}

/// Whether version `a` is older than `b` ([`compare`]).
pub fn older(a: &str, b: &str) -> bool {
    compare(a, b) == Ordering::Less
}

/// Which of two versions is the newer, by semantic versioning's precedence: the numbers first,
/// then a pre-release (`0.2.0-rc`) before its release, its dot-separated identifiers compared in
/// turn (numbers by value, below words). Build metadata (`+a1b2c3d`) doesn't count.
pub fn compare(a: &str, b: &str) -> Ordering {
    fn split(v: &str) -> (Vec<u64>, Option<&str>) {
        let v = v.split('+').next().unwrap_or_default();
        let (numbers, pre) = match v.split_once('-') {
            Some((n, p)) => (n, Some(p)),
            None => (v, None),
        };
        (numbers.split('.').map(|n| n.parse().unwrap_or(0)).collect(), pre)
    }
    fn identifier(a: &str, b: &str) -> Ordering {
        match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        }
    }
    let ((mut na, pa), (mut nb, pb)) = (split(a), split(b));
    let width = na.len().max(nb.len()).max(3);
    na.resize(width, 0);
    nb.resize(width, 0);
    na.cmp(&nb).then_with(|| match (pa, pb) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(pa), Some(pb)) => {
            let (ia, ib): (Vec<&str>, Vec<&str>) = (pa.split('.').collect(), pb.split('.').collect());
            ia.iter().zip(&ib).map(|(a, b)| identifier(a, b)).find(|o| o.is_ne()).unwrap_or(ia.len().cmp(&ib.len()))
        }
    })
}

/// A new signing key: Ed25519, as PKCS#8.
pub fn new_key() -> Vec<u8> {
    let rng = ring::rand::SystemRandom::new();
    Ed25519KeyPair::generate_pkcs8(&rng).expect("the system's randomness").as_ref().to_vec()
}

/// The key pair in `pkcs8`, of either PKCS#8 version (OpenSSL writes the first, `ring` the second).
fn key_pair(pkcs8: &[u8]) -> Result<Ed25519KeyPair, String> {
    Ed25519KeyPair::from_pkcs8_maybe_unchecked(pkcs8).map_err(|e| format!("not an Ed25519 key: {e}"))
}

/// The public half of `pkcs8`, as lowercase hex: what an image carries in
/// `/usr/lib/wrenway/upgrade-keys/`, and what a signers file names after `ed25519:`.
pub fn public_key(pkcs8: &[u8]) -> Result<String, String> {
    Ok(hex(key_pair(pkcs8)?.public_key().as_ref()))
}

/// The manifest's signature, with the key `pkcs8`.
pub fn sign(manifest: &[u8], pkcs8: &[u8]) -> Result<Vec<u8>, String> {
    Ok(key_pair(pkcs8)?.sign(manifest).as_ref().to_vec())
}

/// Whether `signature` is one of `manifest` by any of `keys`, each a public key as hex.
pub fn verify(manifest: &[u8], signature: &[u8], keys: &[String]) -> bool {
    keys.iter()
        .filter_map(|k| unhex(k.trim()))
        .any(|key| UnparsedPublicKey::new(&ED25519, key).verify(manifest, signature).is_ok())
}

/// `bytes` as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

/// A running SHA-256, as hex once finished.
pub struct Sha256(Context);

impl Default for Sha256 {
    fn default() -> Self {
        Sha256(Context::new(&SHA256))
    }
}

impl Sha256 {
    pub fn update(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    pub fn finish(self) -> String {
        hex(self.0.finish().as_ref())
    }
}

/// An upgrade file opened: its manifest, verified, and the image, read as far as the manifest's
/// archive.
pub struct Opened<R: Read> {
    pub manifest: Manifest,
    pub image: Image<R>,
}

/// Where an image carries whom it trusts: its signers file, [`SIGNERS`], and in a development image
/// the folder [`KEYS`].
pub const IMAGE_TRUST: &str = "/usr/lib/wrenway";

/// The folder of a development image's further keys, one per file, as hex. An official image has none.
pub const KEYS: &str = "upgrade-keys";

/// The keys a box takes upgrade files and plugins from: the signers its image carries, and the
/// development key a development image carries beside them (`/usr/lib/wrenway/upgrade-keys/`). An
/// official image carries no development key.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// The image's own signers file, if it has one.
    pub signers: Option<Signers>,
    /// Further public keys, as hex: the development key, in a development image only.
    pub keys: Vec<String>,
}

impl Trust {
    /// Whom the image that runs trusts ([`IMAGE_TRUST`]).
    pub fn of_the_image() -> Trust {
        Trust::read(Path::new(IMAGE_TRUST))
    }

    /// Whom `folder` says to trust, laid out as [`IMAGE_TRUST`] is. With nothing there it is
    /// nobody. A signers file that doesn't read is logged, and none of its keys trusted.
    pub fn read(folder: &Path) -> Trust {
        let signers_file = folder.join(SIGNERS);
        let signers = std::fs::read(&signers_file).ok().and_then(|bytes| {
            Signers::parse(&bytes).inspect_err(|e| tracing::error!("{}: {e}", signers_file.display())).ok()
        });
        let keys = std::fs::read_dir(folder.join(KEYS)).into_iter().flatten().flatten();
        let keys = keys
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .map(|key| key.trim().to_owned())
            .filter(|key| !key.is_empty())
            .collect();
        Trust { signers, keys }
    }

    /// The public keys a file is checked with, given the signers file it carries: the signers of
    /// the newer of the image's own signers file and the carried one, and [`Trust::keys`].
    pub fn keys_for(&self, carried: &[u8]) -> Vec<String> {
        let newer = self.signers.as_ref().and_then(|own| own.newer(carried));
        let signers = newer.as_ref().or(self.signers.as_ref());
        self.keys.iter().cloned().chain(signers.into_iter().flat_map(|s| s.keys().iter().cloned())).collect()
    }
}

/// Opens an upgrade file read from `from`: reads the manifest's archive out of the image, and
/// checks the manifest's signature with the keys `trust` gives for the signers file it carries.
/// Nothing of the payloads is read yet.
pub fn open<R: Read>(from: R, trust: &Trust) -> Result<Opened<R>, Refusal> {
    let unreadable = |_| Refusal::Unreadable;
    let mut image = Image::new(from).map_err(unreadable)?;
    image.skip_to(MANIFEST_AT).map_err(unreadable)?;
    let mut archive = Reader::new(&mut image);
    let manifest = archive.small(MANIFEST, MOST_MANIFEST).map_err(unreadable)?;
    let signature = archive.small(SIGNATURE, MOST_MANIFEST).map_err(unreadable)?;
    let signers = archive.small(SIGNERS, MOST_SIGNERS).map_err(unreadable)?;
    if !verify(&manifest, &signature, &trust.keys_for(&signers)) {
        return Err(Refusal::NotSigned);
    }
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|_| Refusal::Unreadable)?;
    if !manifest.in_order() {
        return Err(Refusal::Unreadable);
    }
    Ok(Opened { manifest, image })
}

/// The manifest's archive, as the image holds it at [`MANIFEST_AT`]: the manifest's bytes, their
/// signature and the signers file. Fails when it doesn't fit before [`MANIFEST_END`].
pub fn manifest_block(manifest: &[u8], signature: &[u8], signers: &[u8]) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new(Vec::new());
    writer.member(MANIFEST, manifest.len() as u64, &mut &manifest[..])?;
    writer.member(SIGNATURE, signature.len() as u64, &mut &signature[..])?;
    writer.member(SIGNERS, signers.len() as u64, &mut &signers[..])?;
    let block = writer.finish()?;
    if block.len() as u64 > MANIFEST_END - MANIFEST_AT || signers.len() as u64 > MOST_SIGNERS {
        return Err(invalid("the manifest's archive doesn't fit in the image's first mebibyte"));
    }
    Ok(block)
}

/// The image, unpacked as it is read, knowing how far it has read: a stream, which only goes on.
pub struct Image<R: Read> {
    from: zstd::stream::read::Decoder<'static, BufReader<R>>,
    at: u64,
}

impl<R: Read> Image<R> {
    fn new(from: R) -> io::Result<Self> {
        Ok(Image { from: zstd::stream::read::Decoder::new(from)?, at: 0 })
    }

    /// Reads past what lies before `offset`, which mustn't be behind what was read.
    fn skip_to(&mut self, offset: u64) -> io::Result<()> {
        let gap = offset.checked_sub(self.at).ok_or_else(|| invalid("a payload lies behind what was read"))?;
        let skipped = io::copy(&mut (&mut *self).take(gap), &mut io::sink())?;
        if skipped != gap {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    /// `payload`'s bytes, up to its end: read on from where the image is, so the manifest's
    /// payloads are read in its order.
    pub fn payload(&mut self, payload: &Payload) -> io::Result<io::Take<&mut Self>> {
        self.skip_to(payload.offset)?;
        Ok(self.take(payload.size))
    }
}

impl<R: Read> Read for Image<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(buf)?;
        self.at += read as u64;
        Ok(read)
    }
}

/// Reads a tar archive (ustar) member by member, as a stream.
pub struct Reader<R: Read> {
    from: R,
    /// What is left of the member being read, and its padding to the next block.
    left: u64,
    padding: u64,
}

/// One member's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub size: u64,
}

const BLOCK: usize = 512;

impl<R: Read> Reader<R> {
    pub fn new(from: R) -> Self {
        Reader { from, left: 0, padding: 0 }
    }

    /// The next member's header, skipping what was left of the one before; `None` at the archive's
    /// end.
    pub fn next_member(&mut self) -> io::Result<Option<Member>> {
        self.skip_rest()?;
        let mut header = [0u8; BLOCK];
        self.from.read_exact(&mut header)?;
        if header.iter().all(|b| *b == 0) {
            return Ok(None);
        }
        let stored: u32 = octal(&header[148..156]).ok_or_else(|| invalid("a header without a checksum"))? as u32;
        let sum: u32 =
            header.iter().enumerate().map(|(i, b)| if (148..156).contains(&i) { 32 } else { u32::from(*b) }).sum();
        if stored != sum {
            return Err(invalid("a header whose checksum doesn't match"));
        }
        if !matches!(header[156], b'0' | 0) {
            return Err(invalid("a member that isn't a regular file"));
        }
        let name = String::from_utf8(header[..100].split(|b| *b == 0).next().unwrap_or_default().to_vec())
            .map_err(|_| invalid("a member's name isn't UTF-8"))?;
        let size = octal(&header[124..136]).ok_or_else(|| invalid("a member without a size"))?;
        self.left = size;
        self.padding = (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64;
        Ok(Some(Member { name, size }))
    }

    /// The next member, which must be `name` and at most `most` bytes, read whole.
    pub fn small(&mut self, name: &str, most: u64) -> io::Result<Vec<u8>> {
        let member = self.next_member()?.ok_or_else(|| invalid("the archive ends early"))?;
        if member.name != name || member.size > most {
            return Err(invalid("an unexpected member"));
        }
        let mut bytes = Vec::new();
        self.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    fn skip_rest(&mut self) -> io::Result<()> {
        let rest = self.left + self.padding;
        let skipped = io::copy(&mut (&mut self.from).take(rest), &mut io::sink())?;
        if skipped != rest {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left = 0;
        self.padding = 0;
        Ok(())
    }
}

/// The member being read: up to its end.
impl<R: Read> Read for Reader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Ok(0);
        }
        let most = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let read = self.from.read(&mut buf[..most])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        Ok(read)
    }
}

fn octal(field: &[u8]) -> Option<u64> {
    let text = std::str::from_utf8(field).ok()?.trim_matches(|c: char| c == '\0' || c == ' ');
    u64::from_str_radix(text, 8).ok()
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// Writes a tar archive (ustar), member by member.
pub struct Writer<W: Write> {
    to: W,
}

impl<W: Write> Writer<W> {
    pub fn new(to: W) -> Self {
        Writer { to }
    }

    /// One member, `name`, of `size` bytes, read from `from`.
    pub fn member(&mut self, name: &str, size: u64, from: &mut impl Read) -> io::Result<()> {
        if name.len() >= 100 {
            return Err(invalid("a member's name is too long"));
        }
        let mut header = [0u8; BLOCK];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|b| u32::from(*b)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        self.to.write_all(&header)?;
        let copied = io::copy(&mut from.take(size), &mut self.to)?;
        if copied != size {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let padding = (BLOCK as u64 - size % BLOCK as u64) % BLOCK as u64;
        self.to.write_all(&vec![0; padding as usize])?;
        Ok(())
    }

    /// The archive's end: two empty blocks.
    pub fn finish(mut self) -> io::Result<W> {
        self.to.write_all(&[0; 2 * BLOCK])?;
        self.to.flush()?;
        Ok(self.to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the one payload of [`manifest`] lies in the image: at its first partition.
    const PAYLOAD_AT: u64 = MANIFEST_END;

    fn manifest() -> Manifest {
        Manifest {
            format: FORMAT,
            platform: RPI5.into(),
            profile: DEBUG.into(),
            version: "0.2.0".into(),
            usrhash: "ab".repeat(32),
            layout: 1,
            payloads: vec![Payload {
                target: Target::Usr,
                offset: PAYLOAD_AT,
                size: 1000,
                sha256: Sha256::default().finish(),
                uuid: Some("abababab-abab-abab-abab-abababababab".into()),
                label: Some("wrenway_0.2.0".into()),
            }],
        }
    }

    fn running() -> Running {
        Running {
            platform: RPI5.into(),
            profile: DEBUG.into(),
            version: "0.1.0".into(),
            usrhash: "cd".repeat(32),
            layout: 1,
        }
    }

    /// An image, compressed, with `block` at [`MANIFEST_AT`] and `payload` at [`PAYLOAD_AT`].
    fn image(block: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut raw = vec![0u8; PAYLOAD_AT as usize + payload.len() + 4096];
        raw[MANIFEST_AT as usize..MANIFEST_AT as usize + block.len()].copy_from_slice(block);
        raw[PAYLOAD_AT as usize..PAYLOAD_AT as usize + payload.len()].copy_from_slice(payload);
        zstd::stream::encode_all(raw.as_slice(), 3).unwrap()
    }

    /// An image of `manifest`, signed with `key`, carrying the signers file `signers`, and
    /// `payload` as its one payload.
    fn carrying(manifest: &Manifest, key: &[u8], signers: &[u8], payload: &[u8]) -> Vec<u8> {
        let bytes = manifest.to_bytes();
        image(&manifest_block(&bytes, &sign(&bytes, key).unwrap(), signers).unwrap(), payload)
    }

    /// An image of `manifest`, signed with `key`, carrying no signers file.
    fn archive(manifest: &Manifest, key: &[u8], payload: &[u8]) -> Vec<u8> {
        carrying(manifest, key, b"", payload)
    }

    /// What a development image trusts: the development key `key`, and no signers file.
    fn development(key: &[u8]) -> Trust {
        Trust { signers: None, keys: vec![public_key(key).unwrap()] }
    }

    /// A signers file of `root` naming `signers`, oldest first.
    fn signers_file(root: &[u8], signers: &[&[u8]]) -> Vec<u8> {
        let mut body = signers::first("2027-01-10", &public_key(root).unwrap(), &public_key(signers[0]).unwrap());
        for key in &signers[1..] {
            let row = format!("| 2027-03-01 | signer | `ed25519:{}` |\n", public_key(key).unwrap());
            body = body.replacen(signers::TABLE, &format!("{}{row}", signers::TABLE), 1);
        }
        signers::sign(&body, root).unwrap().into_bytes()
    }

    #[test]
    fn an_image_signed_by_a_key_the_box_carries_opens_with_its_manifest_and_then_its_payload() {
        let key = new_key();
        let payload: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let file = archive(&manifest(), &key, &payload);

        let mut opened = open(file.as_slice(), &development(&key)).ok().unwrap();
        assert_eq!(opened.manifest, manifest());
        let mut read = Vec::new();
        opened.image.payload(&manifest().payloads[0]).unwrap().read_to_end(&mut read).unwrap();
        assert_eq!(read, payload);
        let behind = opened.image.payload(&manifest().payloads[0]).map(|_| ()).unwrap_err();
        assert_eq!(behind.kind(), io::ErrorKind::InvalidData, "a stream doesn't go back");
    }

    #[test]
    fn a_file_signed_by_another_key_or_changed_after_signing_is_not_signed() {
        let key = new_key();
        let other = new_key();
        let file = archive(&manifest(), &key, b"x");
        assert_eq!(open(file.as_slice(), &development(&other)).err(), Some(Refusal::NotSigned));
        assert_eq!(open(file.as_slice(), &Trust::default()).err(), Some(Refusal::NotSigned));

        let bytes = manifest().to_bytes();
        let signature = sign(&bytes, &key).unwrap();
        let changed = String::from_utf8(bytes).unwrap().replace("0.2.0", "9.2.0").into_bytes();
        let file = image(&manifest_block(&changed, &signature, b"").unwrap(), b"x");
        assert_eq!(open(file.as_slice(), &development(&key)).err(), Some(Refusal::NotSigned));
    }

    #[test]
    fn anything_but_an_upgrade_file_is_unreadable() {
        let key = new_key();
        let trust = development(&key);
        assert_eq!(open(&b"not an image"[..], &trust).err(), Some(Refusal::Unreadable));
        assert_eq!(open(image(b"", b"x").as_slice(), &trust).err(), Some(Refusal::Unreadable), "no manifest");
        let mut writer = Writer::new(Vec::new());
        writer.member("something.txt", 3, &mut &b"abc"[..]).unwrap();
        let other = image(&writer.finish().unwrap(), b"x");
        assert_eq!(open(other.as_slice(), &trust).err(), Some(Refusal::Unreadable));

        // Format 2: an uncompressed tar archive, the manifest first.
        let bytes = manifest().to_bytes();
        let signature = sign(&bytes, &key).unwrap();
        let tar = manifest_block(&bytes, &signature, b"").unwrap();
        assert_eq!(open(tar.as_slice(), &trust).err(), Some(Refusal::Unreadable));
    }

    #[test]
    fn a_signed_manifest_whose_payloads_a_stream_cant_read_in_order_is_unreadable() {
        let key = new_key();
        let mut early = manifest();
        early.payloads[0].offset = MANIFEST_AT;
        assert_eq!(open(archive(&early, &key, b"x").as_slice(), &development(&key)).err(), Some(Refusal::Unreadable));

        let mut overlapping = manifest();
        let second = Payload { target: Target::UsrVerity, offset: PAYLOAD_AT + 999, ..manifest().payloads[0].clone() };
        overlapping.payloads.push(second);
        let file = archive(&overlapping, &key, b"x");
        assert_eq!(open(file.as_slice(), &development(&key)).err(), Some(Refusal::Unreadable));
    }

    #[test]
    fn the_manifests_archive_must_fit_in_the_images_first_mebibyte() {
        let bytes = manifest().to_bytes();
        assert!(manifest_block(&bytes, b"sig", &vec![b'x'; 512 * 1024]).is_ok());
        assert!(manifest_block(&bytes, b"sig", &vec![b'x'; 1024 * 1024]).is_err());
    }

    #[test]
    fn an_official_image_takes_files_its_signers_name_and_refuses_development_ones() {
        let (root, release, development_key) = (new_key(), new_key(), new_key());
        let signers = signers_file(&root, &[&release]);
        let official = Trust { signers: Some(Signers::parse(&signers).unwrap()), keys: vec![] };

        let released = carrying(&manifest(), &release, &signers, b"x");
        assert!(open(released.as_slice(), &official).is_ok());
        assert!(open(archive(&manifest(), &release, b"x").as_slice(), &official).is_ok(), "carrying none");

        let developed = carrying(&manifest(), &development_key, &signers, b"x");
        assert_eq!(open(developed.as_slice(), &official).err(), Some(Refusal::NotSigned));
        let by_root = carrying(&manifest(), &root, &signers, b"x");
        assert_eq!(open(by_root.as_slice(), &official).err(), Some(Refusal::NotSigned), "the root signs no file");
    }

    #[test]
    fn a_development_image_takes_its_own_files_and_official_ones() {
        let (root, release, development_key) = (new_key(), new_key(), new_key());
        let signers = signers_file(&root, &[&release]);
        let trust = Trust { signers: Some(Signers::parse(&signers).unwrap()), ..development(&development_key) };

        assert!(open(carrying(&manifest(), &release, &signers, b"x").as_slice(), &trust).is_ok());
        assert!(open(archive(&manifest(), &development_key, b"x").as_slice(), &trust).is_ok());
        assert_eq!(open(archive(&manifest(), &new_key(), b"x").as_slice(), &trust).err(), Some(Refusal::NotSigned));
    }

    #[test]
    fn an_images_trust_is_its_signers_file_and_a_development_images_keys() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Trust::read(dir.path()).keys_for(b"").is_empty(), "nothing there: nobody");

        let (root, release, development_key) = (new_key(), new_key(), new_key());
        std::fs::write(dir.path().join(SIGNERS), signers_file(&root, &[&release])).unwrap();
        assert_eq!(Trust::read(dir.path()).keys_for(b""), [public_key(&release).unwrap()], "an official image");

        std::fs::create_dir(dir.path().join(KEYS)).unwrap();
        let key = public_key(&development_key).unwrap();
        std::fs::write(dir.path().join(KEYS).join("development.pub"), format!("{key}\n")).unwrap();
        assert_eq!(Trust::read(dir.path()).keys_for(b""), [key.clone(), public_key(&release).unwrap()]);

        std::fs::write(dir.path().join(SIGNERS), "not a signers file").unwrap();
        assert_eq!(Trust::read(dir.path()).keys_for(b""), [key]);
    }

    #[test]
    fn a_newer_signers_file_a_file_carries_lets_its_new_release_key_sign_it() {
        let (root, first, second) = (new_key(), new_key(), new_key());
        let own = signers_file(&root, &[&first]);
        let trust = Trust { signers: Some(Signers::parse(&own).unwrap()), keys: vec![] };

        let newer = signers_file(&root, &[&first, &second]);
        assert!(open(carrying(&manifest(), &second, &newer, b"x").as_slice(), &trust).is_ok());
        assert!(open(carrying(&manifest(), &first, &newer, b"x").as_slice(), &trust).is_ok());
        assert_eq!(open(carrying(&manifest(), &second, &own, b"x").as_slice(), &trust).err(), Some(Refusal::NotSigned));

        let forged = signers_file(&new_key(), &[&first, &second]);
        let file = carrying(&manifest(), &second, &forged, b"x");
        assert_eq!(open(file.as_slice(), &trust).err(), Some(Refusal::NotSigned), "another root's");
    }

    #[test]
    fn a_box_takes_a_newer_version_or_another_build_of_its_own_and_refuses_the_rest() {
        assert_eq!(check(&manifest(), &running()), Ok(()));
        let same_version = Running { version: "0.2.0".into(), ..running() };
        assert_eq!(check(&manifest(), &same_version), Ok(()), "another build of the same version");

        let refused = |change: &dyn Fn(&mut Manifest)| {
            let mut m = manifest();
            change(&mut m);
            check(&m, &running()).err()
        };
        assert_eq!(refused(&|m| m.platform = X86_64.into()), Some(Refusal::AnotherPlatform));
        assert_eq!(refused(&|m| m.profile = SHIPPED.into()), Some(Refusal::AnotherProfile));
        assert_eq!(refused(&|m| m.layout = 0), Some(Refusal::AnotherLayout));
        assert_eq!(refused(&|m| m.version = "0.0.9".into()), Some(Refusal::Older));
        assert_eq!(refused(&|m| m.usrhash = "cd".repeat(32)), Some(Refusal::Running));
        assert_eq!(refused(&|m| m.format = 2), Some(Refusal::Unreadable));
    }

    #[test]
    fn versions_compare_by_semantic_versioning() {
        assert!(older("0.1.0", "0.2.0"));
        assert!(older("0.9.0", "0.10.0"));
        assert!(!older("0.2.0", "0.2.0"));
        assert!(!older("1.0.0", "0.99.99"));
        assert!(older("0.2.0-rc1", "0.2.0-rc2"));
        assert!(older("0.2.0-rc", "0.2.0"), "a pre-release before its release");
        assert!(!older("0.2.0", "0.2.0-rc"));
        assert!(older("0.1.9", "0.2.0-rc"));
        assert!(older("0.2.0-dev+a1b2c3d", "0.2.0"));
        assert!(!older("0.2.0+a1b2c3d", "0.2.0+b2c3d4e"), "build metadata doesn't count");
        assert!(!older("0.2.0+b2c3d4e", "0.2.0+a1b2c3d"));
        assert!(older("1.2.2-nightly.9", "1.2.2-nightly.10"), "numbers by value");
        assert!(older("1.0.0-alpha", "1.0.0-alpha.1"), "fewer identifiers first");
        assert!(older("1.0.0-1", "1.0.0-alpha"), "a number below a word");
        assert!(older("1.0.0-beta", "1.0.0-rc"));
    }

    #[test]
    fn names_say_the_version_the_platform_and_a_debug_build() {
        assert_eq!(file_name("0.2.0", RPI5, SHIPPED), "wrenway-0.2.0-rpi5.img.zst");
        assert_eq!(file_name("0.2.0", X86_64, DEBUG), "wrenway-0.2.0-x86-64-debug.img.zst");
        assert_eq!(version_in("wrenway-0.2.0-rpi5.img.zst", "rpi5"), Some("0.2.0"));
        assert_eq!(version_in("wrenway-0.2.7-canary.1-x86-64.img.zst", "x86-64"), Some("0.2.7-canary.1"));
        for other in ["wrenway-0.2.0-x86-64-debug.img.zst", "wrenway-0.2.0-rpi5.manifest", "SHA256SUMS"] {
            assert_eq!(version_in(other, "x86-64"), None, "{other}");
        }
    }

    #[test]
    fn gnu_tar_reads_what_the_writer_writes() {
        let dir = std::env::temp_dir().join(format!("upgrade-file-tar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("test.tar");
        let mut writer = Writer::new(Vec::new());
        writer.member("a.txt", 5, &mut &b"hello"[..]).unwrap();
        std::fs::write(&file, writer.finish().unwrap()).unwrap();
        let listed = std::process::Command::new("tar").arg("-tvf").arg(&file).output();
        let _ = std::fs::remove_dir_all(&dir);
        let Ok(listed) = listed else { return };
        assert!(listed.status.success(), "{}", String::from_utf8_lossy(&listed.stderr));
        assert!(String::from_utf8_lossy(&listed.stdout).contains("a.txt"));
    }
}
