//! The upgrade file, `wrenway-<version>-<platform>[-debug].wwupdate`: one platform's new system
//! version, which a box writes into its other slot (`docs/design/upgrades.md`, ADR 0014).
//!
//! It is an uncompressed tar archive (ustar), read as a stream, so a box reads it straight off a
//! USB stick without room to unpack it:
//!
//! 1. [`MANIFEST`], first: the [`Manifest`], as JSON.
//! 2. [`SIGNATURE`]: an Ed25519 signature of the manifest's bytes ([`sign`], [`verify`]).
//! 3. [`SIGNERS`]: the signers file the build carried (`release/signers.md`), signed by the root
//!    ([`signers`]), or empty. It isn't part of the manifest: only the root's signature vouches
//!    for it.
//! 4. The payloads, in the manifest's order, each checked by its SHA-256 as it is written.
//!
//! `cargo xtask image` writes it ([`Writer`]); the box reads it ([`open`], [`Reader`]) and decides
//! whether to take it ([`check`]). Everything here is pure, over [`std::io`].

pub mod signers;

pub use signers::Signers;

use std::io::{self, Read, Write};

use ring::{
    digest::{Context, SHA256},
    signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey},
};
use serde::{Deserialize, Serialize};

/// The format this crate writes and reads.
pub const FORMAT: u32 = 2;

/// The manifest's name in the archive: its first member.
pub const MANIFEST: &str = "manifest.json";

/// The signature's name in the archive: its second member.
pub const SIGNATURE: &str = "manifest.sig";

/// The signers file's name in the archive: its third member, empty when the build had none.
pub const SIGNERS: &str = "signers.md";

/// An upgrade file's extension.
pub const EXTENSION: &str = "wwupdate";

/// The platforms, as the manifest and the file's name spell them.
pub const X86_64: &str = "x86-64";
pub const RPI5: &str = "rpi5";

/// The profiles, as the manifest spells them.
pub const SHIPPED: &str = "shipped";
pub const DEBUG: &str = "debug";

/// The largest manifest a box reads: far more than one with a few payloads takes.
const MOST_MANIFEST: u64 = 64 * 1024;

/// The largest signers file a box reads: a line per signer, and later per genuine release.
const MOST_SIGNERS: u64 = 1024 * 1024;

/// An upgrade file's name: `wrenway-0.2.0-rpi5.wwupdate`, `wrenway-0.2.0-x86-64-debug.wwupdate`.
pub fn file_name(version: &str, platform: &str, profile: &str) -> String {
    let debug = if profile == DEBUG { "-debug" } else { "" };
    format!("wrenway-{version}-{platform}{debug}.{EXTENSION}")
}

/// What an upgrade file holds, as its first member says it.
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
    /// What it writes, in the archive's order.
    pub payloads: Vec<Payload>,
}

/// One payload: a member of the archive, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Payload {
    /// Its name in the archive.
    pub name: String,
    /// Where it goes in the other slot.
    pub target: Target,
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

impl Manifest {
    /// The manifest as the archive holds it.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a manifest always serializes")
    }

    /// The payload going to `target`, if the manifest has one.
    pub fn payload(&self, target: Target) -> Option<&Payload> {
        self.payloads.iter().find(|p| p.target == target)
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

/// Whether version `a` is older than `b`, by semantic versioning's precedence: the numbers first,
/// then a pre-release (`0.2.0-rc`) before its release, its dot-separated identifiers compared in
/// turn (numbers by value, below words). Build metadata (`+a1b2c3d`) doesn't count.
pub fn older(a: &str, b: &str) -> bool {
    use std::cmp::Ordering;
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
    let order = na.cmp(&nb).then_with(|| match (pa, pb) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(pa), Some(pb)) => {
            let (ia, ib): (Vec<&str>, Vec<&str>) = (pa.split('.').collect(), pb.split('.').collect());
            ia.iter().zip(&ib).map(|(a, b)| identifier(a, b)).find(|o| o.is_ne()).unwrap_or(ia.len().cmp(&ib.len()))
        }
    });
    order == Ordering::Less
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

/// An upgrade file opened: its manifest, verified, and the archive positioned at its first payload.
pub struct Opened<R: Read> {
    pub manifest: Manifest,
    pub reader: Reader<R>,
}

/// The keys a box takes upgrade files from: the signers its image carries, and the development key
/// a development image carries beside them (`/usr/lib/wrenway/upgrade-keys/`). An official image
/// carries no development key.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// The image's own signers file, if it has one.
    pub signers: Option<Signers>,
    /// Further public keys, as hex: the development key, in a development image only.
    pub keys: Vec<String>,
}

impl Trust {
    /// The public keys a file is checked with, given the signers file it carries: the signers of
    /// the newer of the image's own signers file and the carried one, and [`Trust::keys`].
    pub fn keys_for(&self, carried: &[u8]) -> Vec<String> {
        let newer = self.signers.as_ref().and_then(|own| own.newer(carried));
        let signers = newer.as_ref().or(self.signers.as_ref());
        self.keys.iter().cloned().chain(signers.into_iter().flat_map(|s| s.keys().iter().cloned())).collect()
    }
}

/// Opens an upgrade file read from `from`: reads its manifest, signature and signers file, and
/// checks the signature with the keys `trust` gives for that signers file. Nothing of the payloads
/// is read yet.
pub fn open<R: Read>(from: R, trust: &Trust) -> Result<Opened<R>, Refusal> {
    let mut reader = Reader::new(from);
    let manifest = reader.small(MANIFEST, MOST_MANIFEST).map_err(|_| Refusal::Unreadable)?;
    let signature = reader.small(SIGNATURE, MOST_MANIFEST).map_err(|_| Refusal::Unreadable)?;
    let signers = reader.small(SIGNERS, MOST_SIGNERS).map_err(|_| Refusal::Unreadable)?;
    if !verify(&manifest, &signature, &trust.keys_for(&signers)) {
        return Err(Refusal::NotSigned);
    }
    let manifest: Manifest = serde_json::from_slice(&manifest).map_err(|_| Refusal::Unreadable)?;
    Ok(Opened { manifest, reader })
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
    fn small(&mut self, name: &str, most: u64) -> io::Result<Vec<u8>> {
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

    fn manifest() -> Manifest {
        Manifest {
            format: FORMAT,
            platform: RPI5.into(),
            profile: DEBUG.into(),
            version: "0.2.0".into(),
            usrhash: "ab".repeat(32),
            layout: 1,
            payloads: vec![Payload {
                name: "usr.erofs".into(),
                target: Target::Usr,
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

    /// An archive of `manifest`, signed with `key`, carrying the signers file `signers`, and
    /// `payload` as its one payload.
    fn carrying(manifest: &Manifest, key: &[u8], signers: &[u8], payload: &[u8]) -> Vec<u8> {
        let bytes = manifest.to_bytes();
        let signature = sign(&bytes, key).unwrap();
        let mut writer = Writer::new(Vec::new());
        writer.member(MANIFEST, bytes.len() as u64, &mut bytes.as_slice()).unwrap();
        writer.member(SIGNATURE, signature.len() as u64, &mut signature.as_slice()).unwrap();
        writer.member(SIGNERS, signers.len() as u64, &mut &signers[..]).unwrap();
        writer.member("usr.erofs", payload.len() as u64, &mut &payload[..]).unwrap();
        writer.finish().unwrap()
    }

    /// An archive of `manifest`, signed with `key`, carrying no signers file.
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
    fn a_file_signed_by_a_key_the_box_carries_opens_with_its_manifest_and_then_its_payload() {
        let key = new_key();
        let payload: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        let file = archive(&manifest(), &key, &payload);
        assert_eq!(file.len() % 512, 0);

        let mut opened = open(file.as_slice(), &development(&key)).ok().unwrap();
        assert_eq!(opened.manifest, manifest());
        let member = opened.reader.next_member().unwrap().unwrap();
        assert_eq!(member, Member { name: "usr.erofs".into(), size: 1000 });
        let mut read = Vec::new();
        opened.reader.read_to_end(&mut read).unwrap();
        assert_eq!(read, payload);
        assert_eq!(opened.reader.next_member().unwrap(), None, "the archive ends");
    }

    #[test]
    fn a_file_signed_by_another_key_or_changed_after_signing_is_not_signed() {
        let key = new_key();
        let other = new_key();
        let file = archive(&manifest(), &key, b"x");
        assert_eq!(open(file.as_slice(), &development(&other)).err(), Some(Refusal::NotSigned));
        assert_eq!(open(file.as_slice(), &Trust::default()).err(), Some(Refusal::NotSigned));

        let mut changed = file.clone();
        let at = changed.windows(5).position(|w| w == b"0.2.0").unwrap();
        changed[at..at + 5].copy_from_slice(b"9.2.0");
        // The header's checksum still matches: only the manifest's bytes changed.
        assert_eq!(open(changed.as_slice(), &development(&key)).err(), Some(Refusal::NotSigned));
    }

    #[test]
    fn anything_but_an_upgrade_file_is_unreadable() {
        let key = new_key();
        let trust = development(&key);
        assert_eq!(open(&b"not a tar archive"[..], &trust).err(), Some(Refusal::Unreadable));
        assert_eq!(open(&[0u8; 1024][..], &trust).err(), Some(Refusal::Unreadable));
        let mut writer = Writer::new(Vec::new());
        writer.member("something.txt", 3, &mut &b"abc"[..]).unwrap();
        assert_eq!(open(writer.finish().unwrap().as_slice(), &trust).err(), Some(Refusal::Unreadable));

        // Format 1: the payloads follow the signature at once.
        let bytes = manifest().to_bytes();
        let signature = sign(&bytes, &key).unwrap();
        let mut writer = Writer::new(Vec::new());
        writer.member(MANIFEST, bytes.len() as u64, &mut bytes.as_slice()).unwrap();
        writer.member(SIGNATURE, signature.len() as u64, &mut signature.as_slice()).unwrap();
        writer.member("usr.erofs", 1, &mut &b"x"[..]).unwrap();
        assert_eq!(open(writer.finish().unwrap().as_slice(), &trust).err(), Some(Refusal::Unreadable));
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
        assert_eq!(refused(&|m| m.format = 1), Some(Refusal::Unreadable));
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
        assert_eq!(file_name("0.2.0", RPI5, SHIPPED), "wrenway-0.2.0-rpi5.wwupdate");
        assert_eq!(file_name("0.2.0", X86_64, DEBUG), "wrenway-0.2.0-x86-64-debug.wwupdate");
    }

    #[test]
    fn gnu_tar_reads_what_the_writer_writes() {
        let dir = std::env::temp_dir().join(format!("wwupdate-tar-{}", std::process::id()));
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
