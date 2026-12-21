//! The upgrade file `cargo xtask image` writes beside the image it built,
//! `wrenway-<version>-<platform>[-debug].wwupdate` (`docs/design/upgrades.md`, "The upgrade file";
//! the format is `crates/upgrade-file`), signed with the development key.
//!
//! - **The development key** is committed in the repository, [`DEVELOPMENT_KEY`], public on
//!   purpose: nobody makes or keeps a key to build. A development image carries its public half,
//!   as hex, in `/usr/lib/wrenway/upgrade-keys/development.pub`, through the extra tree the
//!   programs go in. An official image never does ([`Build::Official`]).
//! - **The signers file**, [`SIGNERS`], once the maintainer has made the release keys (`cargo xtask
//!   release keys`): every image carries it in `/usr/lib/wrenway/signers.md`, and every upgrade
//!   file carries it as its third member, so a development box takes official files too.
//! - **The payloads** are read out of the raw image where its GPT says its partitions are:
//!   `usr.erofs`, slot A's `/usr` partition whole, and `usr.verity`, its verity hashes' partition
//!   without the zeros after the hash tree (the partition is reserved at the slot's full size); then
//!   last, on the Raspberry Pi, `boot.vfat`, boot A whole but for the zeros at its end (the box
//!   zeroes the whole of the other boot partition before writing it), and on the first platform
//!   `wrenway.efi`, the one unified kernel image in the EFI system partition's `EFI/Linux/`.
//! - **The manifest** names the slot's verity root hash, `usrhash`, which is the two partitions'
//!   UUIDs (the data's, then the hashes'), and is checked against the root hash mkosi wrote beside
//!   the image (`.roothash`); and each payload's size and SHA-256, and for `/usr` and its hashes the
//!   partition UUID and label the box gives the other slot's partitions.
//!
//! The payloads are streamed from the image, hashed once and copied once, and the file is opened
//! again once written, with the public key, and each payload checked against the manifest.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Seek, SeekFrom},
    path::Path,
};

use wrenway_upgrade_file::{self as upgrade, Manifest, Payload, Sha256, Target};

use crate::{
    fat::Fat,
    layout::{Kind, Partition},
};

/// The format of the layout the payloads go into: the first platform's installed disk, and the
/// Raspberry Pi's card with a boot partition per slot.
const LAYOUT: u32 = 1;

/// Where the development key's public half goes in a development image, from its root.
pub const PUBLIC_KEY: &str = "usr/lib/wrenway/upgrade-keys/development.pub";

/// Where the signers file goes in an image, from its root.
pub const IMAGE_SIGNERS: &str = "usr/lib/wrenway/signers.md";

/// The development key, in the repository: PKCS#8 as PEM, after a few lines saying what it is.
pub const DEVELOPMENT_KEY: &str = "release/development-key.pem";

/// The signers file, in the repository, once the release keys are made.
pub const SIGNERS: &str = "release/signers.md";

/// The hash tree's block size, the verity hashes' (`VerityHashBlockSizeBytes=`), and the FAT's
/// zeros are stripped in blocks of it too.
const BLOCK: u64 = 4096;

/// The development key, as PKCS#8, from the repository `root`.
pub fn development_key(root: &Path) -> Result<Vec<u8>, String> {
    let file = root.join(DEVELOPMENT_KEY);
    let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let key = pem(&text, "PRIVATE KEY").ok_or(format!("{} holds no private key", file.display()))?;
    upgrade::public_key(&key).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(key)
}

/// The DER inside the PEM block `label` in `text`, ignoring the lines around it.
pub fn pem(text: &str, label: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let body: String = text.lines().skip_while(|l| l.trim() != begin).skip(1).take_while(|l| l.trim() != end).collect();
    base64::engine::general_purpose::STANDARD.decode(body.trim()).ok().filter(|der| !der.is_empty())
}

/// The repository `root`'s signers file, checked, if the release keys are made.
pub fn signers(root: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = root.join(SIGNERS);
    match fs::read(&file) {
        Ok(bytes) => {
            upgrade::Signers::parse(&bytes).map_err(|e| format!("{} {e}", file.display()))?;
            Ok(Some(bytes))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Fails unless the release key `pkcs8` is one the signers file `signers` names.
pub fn release_key_is_a_signer(pkcs8: &[u8], signers: Option<&[u8]>) -> Result<(), String> {
    let signers = signers.ok_or(format!("an official build needs {SIGNERS}"))?;
    let signers = upgrade::Signers::parse(signers).map_err(|e| format!("{SIGNERS} {e}"))?;
    let public = upgrade::public_key(pkcs8)?;
    if !signers.keys().contains(&public) {
        return Err(format!("the release key ed25519:{public} isn't a signer {SIGNERS} names"));
    }
    Ok(())
}

/// Which keys an image takes upgrade files from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    /// The development key, and the signers file if there is one.
    Development,
    /// The signers file alone: an official build, which comes from CI on `main`.
    Official,
}

/// Lays what the image takes upgrade files from into its extra tree `tree`: the signers file, and
/// for a development build the development key's public half. An official build must have a
/// signers file, and is checked never to trust the development key ([`check_official`]).
pub fn install_trust(tree: &Path, build: Build, signers: Option<&[u8]>, development_key: &[u8]) -> Result<(), String> {
    let put = |path: &str, bytes: &[u8]| {
        let file = tree.join(path);
        fs::create_dir_all(file.parent().expect("a directory")).map_err(|e| format!("{}: {e}", file.display()))?;
        fs::write(&file, bytes).map_err(|e| format!("{}: {e}", file.display()))
    };
    if let Some(signers) = signers {
        put(IMAGE_SIGNERS, signers)?;
    }
    match build {
        Build::Development => put(PUBLIC_KEY, format!("{}\n", upgrade::public_key(development_key)?).as_bytes()),
        Build::Official => {
            if signers.is_none() {
                return Err(format!("an official build needs {SIGNERS}"));
            }
            check_official(tree, development_key)
        }
    }
}

/// Fails unless the image tree `tree` trusts nothing but its signers file's release keys: no
/// development key's folder, and no signers file naming the development key.
pub fn check_official(tree: &Path, development_key: &[u8]) -> Result<(), String> {
    let development = upgrade::public_key(development_key)?;
    let keys = tree.join(PUBLIC_KEY);
    let keys = keys.parent().expect("a folder");
    if keys.exists() {
        return Err(format!("an official image carries {}", keys.display()));
    }
    let file = tree.join(IMAGE_SIGNERS);
    let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let signers = upgrade::Signers::parse(&bytes).map_err(|e| format!("{} {e}", file.display()))?;
    if signers.root() == development || signers.keys().contains(&development) {
        return Err(format!("{} names the development key", file.display()));
    }
    Ok(())
}

/// What the file is for: its platform ([`upgrade::X86_64`], [`upgrade::RPI5`]), its profile
/// ([`upgrade::SHIPPED`], [`upgrade::DEBUG`]) and its version.
pub struct About<'a> {
    pub platform: &'static str,
    pub profile: &'static str,
    pub version: &'a str,
}

/// One payload as read from the image: `len` bytes `at` bytes into it.
struct Piece {
    name: &'static str,
    target: Target,
    at: u64,
    len: u64,
    partition: Option<Partition>,
}

/// Writes the upgrade file `to` of the image `raw`, whose partitions are `partitions` and whose
/// root hash mkosi wrote in `roothash`, signed with `key`, carrying the signers file `signers`
/// (empty for none), and checks it. On the first platform the kernel image is read out of the EFI
/// system partition into a file beside it while it is written.
pub fn write(
    raw: &Path,
    partitions: &[Partition],
    roothash: &str,
    about: &About,
    key: &[u8],
    signers: &[u8],
    to: &Path,
) -> Result<(), String> {
    let failed = |e: io::Error| format!("{}: {e}", raw.display());
    let mut image = File::open(raw).map_err(failed)?;
    let find = |kind: Kind| {
        partitions
            .iter()
            .rev()
            .find(|p| p.kind == kind)
            .cloned()
            .ok_or(format!("{} has no {kind} partition", raw.display()))
    };
    let (usr, verity) = (find(Kind::Usr)?, find(Kind::UsrVerity)?);
    let usrhash = format!("{}{}", usr.uuid.replace('-', ""), verity.uuid.replace('-', ""));
    if usrhash != roothash.trim() {
        return Err(format!(
            "slot A's partition UUIDs make the root hash {usrhash}, and mkosi's is {}",
            roothash.trim()
        ));
    }
    let label = format!("wrenway_{}", about.version);
    if usr.label != label || verity.label != label {
        return Err(format!("slot A is labelled {:?} and {:?}, not {label:?}", usr.label, verity.label));
    }

    let mut pieces = vec![
        Piece { name: "usr.erofs", target: Target::Usr, at: usr.start, len: usr.size, partition: Some(usr.clone()) },
        Piece {
            name: "usr.verity",
            target: Target::UsrVerity,
            at: verity.start,
            len: used(&mut image, verity.start, verity.size).map_err(failed)?,
            partition: Some(verity.clone()),
        },
    ];
    let esp = partitions.iter().filter(|p| p.kind == Kind::Esp);
    let uki_file = to.with_extension("efi.partial");
    match about.platform {
        upgrade::RPI5 => {
            let boot = esp
                .clone()
                .find(|p| p.label == crate::layout::CARD_LABELS[1])
                .ok_or(format!("{} has no boot A", raw.display()))?;
            let len = used(&mut image, boot.start, boot.size).map_err(failed)?;
            pieces.push(Piece { name: "boot.vfat", target: Target::Boot, at: boot.start, len, partition: None });
        }
        _ => {
            let esp = esp.clone().next().ok_or(format!("{} has no EFI system partition", raw.display()))?;
            let (name, bytes) = uki(raw, esp.start)?;
            fs::write(&uki_file, &bytes).map_err(|e| format!("{}: {e}", uki_file.display()))?;
            println!("xtask: image:   the kernel image: EFI/Linux/{name}, {} MiB", bytes.len() >> 20);
            pieces.push(Piece {
                name: "wrenway.efi",
                target: Target::Uki,
                at: 0,
                len: bytes.len() as u64,
                partition: None,
            });
        }
    }

    let source = |piece: &Piece| -> io::Result<File> {
        let mut file = if piece.target == Target::Uki { File::open(&uki_file)? } else { image.try_clone()? };
        file.seek(SeekFrom::Start(piece.at))?;
        Ok(file)
    };
    let mut payloads = Vec::new();
    for piece in &pieces {
        let mut hash = Sha256::default();
        let copied = copy_hashing(&mut source(piece).map_err(failed)?.take(piece.len), &mut hash).map_err(failed)?;
        if copied != piece.len {
            return Err(format!("{} ends inside {}", raw.display(), piece.name));
        }
        payloads.push(Payload {
            name: piece.name.into(),
            target: piece.target,
            size: piece.len,
            sha256: hash.finish(),
            uuid: piece.partition.as_ref().map(|p| p.uuid.clone()),
            label: piece.partition.as_ref().map(|p| p.label.clone()),
        });
    }
    let manifest = Manifest {
        format: upgrade::FORMAT,
        platform: about.platform.into(),
        profile: about.profile.into(),
        version: about.version.into(),
        usrhash,
        layout: LAYOUT,
        payloads,
    };
    let bytes = manifest.to_bytes();
    let signature = upgrade::sign(&bytes, key)?;

    let partial = to.with_extension("partial");
    let written = (|| -> io::Result<()> {
        let mut writer = upgrade::Writer::new(BufWriter::new(File::create(&partial)?));
        writer.member(upgrade::MANIFEST, bytes.len() as u64, &mut bytes.as_slice())?;
        writer.member(upgrade::SIGNATURE, signature.len() as u64, &mut signature.as_slice())?;
        writer.member(upgrade::SIGNERS, signers.len() as u64, &mut &signers[..])?;
        for piece in &pieces {
            writer.member(piece.name, piece.len, &mut source(piece)?)?;
        }
        writer.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()
    })();
    let _ = fs::remove_file(&uki_file);
    written.map_err(|e| format!("{}: {e}", partial.display()))?;
    check(&partial, &manifest, key)?;
    fs::rename(&partial, to).map_err(|e| format!("{}: {e}", to.display()))?;
    for payload in &manifest.payloads {
        println!("xtask: image:   {:<11} {:>5} MiB  {}", payload.name, payload.size >> 20, payload.sha256);
    }
    Ok(())
}

/// Opens the file written as a box does, with the key's public half, and reads every payload,
/// which must be the manifest's, by name, size and SHA-256, in its order, with nothing after them.
fn check(file: &Path, manifest: &Manifest, key: &[u8]) -> Result<(), String> {
    let failed = |e: io::Error| format!("{}: {e}", file.display());
    let trust = upgrade::Trust { signers: None, keys: vec![upgrade::public_key(key)?] };
    let mut opened = upgrade::open(io::BufReader::new(File::open(file).map_err(failed)?), &trust)
        .map_err(|refusal| format!("{} {}", file.display(), refusal.text()))?;
    if opened.manifest != *manifest {
        return Err(format!("{}: its manifest isn't the one written", file.display()));
    }
    for payload in &manifest.payloads {
        let member = opened.reader.next_member().map_err(failed)?.ok_or(format!("{} ends early", file.display()))?;
        let mut hash = Sha256::default();
        let size = copy_hashing(&mut opened.reader, &mut hash).map_err(failed)?;
        if member.name != payload.name
            || member.size != payload.size
            || size != payload.size
            || hash.finish() != payload.sha256
        {
            return Err(format!("{}: {} isn't as its manifest says", file.display(), payload.name));
        }
    }
    if opened.reader.next_member().map_err(failed)?.is_some() {
        return Err(format!("{}: something follows the payloads", file.display()));
    }
    Ok(())
}

/// Reads `from` to its end into `hash`, giving how many bytes it read.
fn copy_hashing(from: &mut impl Read, hash: &mut Sha256) -> io::Result<u64> {
    let mut buffer = vec![0u8; 1 << 20];
    let mut total = 0;
    loop {
        let n = from.read(&mut buffer)?;
        if n == 0 {
            return Ok(total);
        }
        hash.update(&buffer[..n]);
        total += n as u64;
    }
}

/// How much of the `len` bytes `at` bytes into `disk` is used: up to the end of the last
/// [`BLOCK`] that isn't all zeros. A verity hash device ends with its tree's top block, which is
/// never all zeros, and the box zeroes a boot partition whole before writing one.
fn used(disk: &mut (impl Read + Seek), at: u64, len: u64) -> io::Result<u64> {
    let chunk = 1 << 20;
    let mut buffer = vec![0u8; chunk as usize];
    let mut end = len;
    while end > 0 {
        let start = end.saturating_sub(chunk);
        let piece = &mut buffer[..(end - start) as usize];
        disk.seek(SeekFrom::Start(at + start))?;
        disk.read_exact(piece)?;
        if let Some(last) = piece.iter().rposition(|b| *b != 0) {
            return Ok(((start + last as u64 + 1).div_ceil(BLOCK) * BLOCK).min(len));
        }
        end = start;
    }
    Ok(0)
}

/// The one unified kernel image in the EFI system partition, `start` bytes into `raw`: its name
/// in `EFI/Linux/`, and its bytes.
fn uki(raw: &Path, start: u64) -> Result<(String, Vec<u8>), String> {
    let failed = |e: String| format!("{}'s EFI system partition: {e}", raw.display());
    let mut esp = Fat::open(File::open(raw).map_err(|e| failed(e.to_string()))?, start).map_err(failed)?;
    let images: Vec<String> = esp
        .list("EFI/Linux")
        .map_err(failed)?
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !e.dir && e.name.to_ascii_lowercase().ends_with(".efi"))
        .map(|e| e.name)
        .collect();
    let [name] = images.as_slice() else {
        return Err(failed(format!("EFI/Linux holds {} kernel images, not one", images.len())));
    };
    let bytes =
        esp.read(&format!("EFI/Linux/{name}")).map_err(failed)?.ok_or_else(|| failed(format!("{name} went")))?;
    Ok((name.clone(), bytes))
}

#[cfg(test)]
mod tests {
    use std::{io::Cursor, path::PathBuf};

    use super::*;

    #[test]
    fn what_is_used_ends_with_the_last_block_that_isnt_all_zeros() {
        let mut disk = vec![0u8; 4 << 20];
        let at = 1 << 20;
        disk[at + 5000] = 1;

        assert_eq!(used(&mut Cursor::new(&disk), at as u64, 2 << 20).unwrap(), 8192, "rounded up to its block");
        disk[at + (2 << 20) - 1] = 1;
        assert_eq!(used(&mut Cursor::new(&disk), at as u64, 2 << 20).unwrap(), 2 << 20, "the last byte counts");
        disk[at + (2 << 20) - 1] = 0;
        disk[at + (1 << 20) + 4096] = 7;
        assert_eq!(used(&mut Cursor::new(&disk), at as u64, 2 << 20).unwrap(), (1 << 20) + 8192, "across chunks");
        assert_eq!(used(&mut Cursor::new(&disk), 3 << 20, 1 << 20).unwrap(), 0, "all zeros");
    }

    #[test]
    fn the_zeros_after_a_partition_dont_count() {
        let mut disk = vec![0u8; 1 << 20];
        disk[100] = 1;
        disk[300_000] = 1;

        assert_eq!(used(&mut Cursor::new(&disk), 0, 200_000).unwrap(), 4096);
    }

    fn partition(number: u32, kind: Kind, label: &str, uuid: &str, start: u64, size: u64) -> Partition {
        Partition { number, kind, label: label.into(), uuid: uuid.into(), start, size }
    }

    /// A Raspberry Pi image of 1 MiB partitions, with `boot`, `verity` and `usr` in boot A, slot A's
    /// hashes and its `/usr`, written to a file under `dir`.
    fn pi_image(dir: &Path, boot: &[u8], verity: &[u8], usr: &[u8]) -> (PathBuf, Vec<Partition>) {
        const MIB: u64 = 1 << 20;
        let usr_uuid = "11111111-2222-4333-8444-555555555555";
        let verity_uuid = "66666666-7777-4888-9999-aaaaaaaaaaaa";
        let parts = vec![
            partition(1, Kind::Esp, "wrenway-select", "00000000-0000-4000-8000-000000000001", MIB, MIB),
            partition(2, Kind::Esp, "wrenway-boot-a", "00000000-0000-4000-8000-000000000002", 2 * MIB, MIB),
            partition(3, Kind::Esp, "wrenway-boot-b", "00000000-0000-4000-8000-000000000003", 3 * MIB, MIB),
            partition(4, Kind::UsrVerity, "wrenway_0.2.0", verity_uuid, 4 * MIB, MIB),
            partition(5, Kind::Usr, "wrenway_0.2.0", usr_uuid, 5 * MIB, usr.len() as u64),
        ];
        let mut disk = vec![0u8; 5 * MIB as usize + usr.len()];
        disk[2 << 20..(2 << 20) + boot.len()].copy_from_slice(boot);
        disk[4 << 20..(4 << 20) + verity.len()].copy_from_slice(verity);
        disk[5 << 20..].copy_from_slice(usr);
        let raw = dir.join("image.raw");
        fs::write(&raw, disk).unwrap();
        (raw, parts)
    }

    #[test]
    fn a_raspberry_pi_images_upgrade_file_holds_slot_a_and_boot_a_and_opens_with_the_key() {
        let dir = std::env::temp_dir().join(format!("xtask-upgrade-file-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let usr: Vec<u8> = (0..20_000u32).map(|i| (i % 253) as u8 + 1).collect();
        let (raw, parts) = pi_image(&dir, &[7u8; 5000], &[9u8; 4096 * 3], &usr);
        let roothash = "1111111122224333844455555555555566666666777748889999aaaaaaaaaaaa\n";
        let key = development_key(&repository()).unwrap();
        let signers = signers_file(&upgrade::new_key(), &upgrade::new_key());
        let about = About { platform: upgrade::RPI5, profile: upgrade::DEBUG, version: "0.2.0" };
        let to = dir.join(upgrade::file_name("0.2.0", upgrade::RPI5, upgrade::DEBUG));

        let written = write(&raw, &parts, roothash, &about, &key, &signers, &to);
        let wrong_hash = write(&raw, &parts, &"ab".repeat(32), &about, &key, b"", &dir.join("wrong.wwupdate"));

        let file = fs::read(&to);
        let _ = fs::remove_dir_all(&dir);
        written.unwrap();
        assert!(wrong_hash.unwrap_err().contains("mkosi's is abab"));
        let file = file.unwrap();
        let mut members = upgrade::Reader::new(file.as_slice());
        let names: Vec<String> = (0..3).map(|_| members.next_member().unwrap().unwrap().name).collect();
        assert_eq!(names, [upgrade::MANIFEST, upgrade::SIGNATURE, upgrade::SIGNERS]);
        let mut carried = Vec::new();
        members.read_to_end(&mut carried).unwrap();
        assert_eq!(carried, signers);
        let official = upgrade::Trust { signers: Some(upgrade::Signers::parse(&signers).unwrap()), keys: vec![] };
        assert_eq!(upgrade::open(file.as_slice(), &official).err(), Some(upgrade::Refusal::NotSigned));
        let development = upgrade::Trust { keys: vec![upgrade::public_key(&key).unwrap()], ..official };
        let mut opened = upgrade::open(file.as_slice(), &development).ok().unwrap();
        let m = &opened.manifest;
        assert_eq!(
            (m.platform.as_str(), m.profile.as_str(), m.version.as_str(), m.layout),
            ("rpi5", "debug", "0.2.0", 1)
        );
        assert_eq!(m.usrhash, roothash.trim());
        type Summary<'a> = (&'a str, Target, u64, Option<&'a str>, Option<&'a str>);
        let summary: Vec<Summary> = m
            .payloads
            .iter()
            .map(|p| (p.name.as_str(), p.target, p.size, p.uuid.as_deref(), p.label.as_deref()))
            .collect();
        assert_eq!(
            summary,
            [
                ("usr.erofs", Target::Usr, 20_000, Some("11111111-2222-4333-8444-555555555555"), Some("wrenway_0.2.0")),
                (
                    "usr.verity",
                    Target::UsrVerity,
                    4096 * 3,
                    Some("66666666-7777-4888-9999-aaaaaaaaaaaa"),
                    Some("wrenway_0.2.0")
                ),
                ("boot.vfat", Target::Boot, 8192, None, None),
            ]
        );
        let first = opened.reader.next_member().unwrap().unwrap();
        assert_eq!(first.name, "usr.erofs");
        let mut read = Vec::new();
        opened.reader.read_to_end(&mut read).unwrap();
        assert_eq!(read, usr);
    }

    fn repository() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
    }

    /// A signers file of `root`, naming `signer`.
    fn signers_file(root: &[u8], signer: &[u8]) -> Vec<u8> {
        let body = upgrade::signers::first(
            "2027-01-10",
            &upgrade::public_key(root).unwrap(),
            &upgrade::public_key(signer).unwrap(),
        );
        upgrade::signers::sign(&body, root).unwrap().into_bytes()
    }

    #[test]
    fn the_development_key_is_in_the_repository_and_no_release_key_is_it() {
        let key = development_key(&repository()).unwrap();
        assert_eq!(upgrade::public_key(&key).unwrap().len(), 64);
        if let Some(signers) = signers(&repository()).unwrap() {
            let signers = upgrade::Signers::parse(&signers).unwrap();
            let development = upgrade::public_key(&key).unwrap();
            assert!(signers.root() != development && !signers.keys().contains(&development));
        }
    }

    #[test]
    fn an_official_image_never_trusts_the_development_key() {
        let dir = tempdir("official");
        let key = development_key(&repository()).unwrap();
        let signers = signers_file(&upgrade::new_key(), &upgrade::new_key());

        install_trust(&dir.join("development"), Build::Development, Some(&signers), &key).unwrap();
        assert!(dir.join("development").join(PUBLIC_KEY).exists());
        assert!(check_official(&dir.join("development"), &key).unwrap_err().contains("upgrade-keys"));

        install_trust(&dir.join("official"), Build::Official, Some(&signers), &key).unwrap();
        assert!(!dir.join("official/usr/lib/wrenway/upgrade-keys").exists());
        assert_eq!(fs::read(dir.join("official").join(IMAGE_SIGNERS)).unwrap(), signers);

        assert!(install_trust(&dir.join("none"), Build::Official, None, &key).is_err(), "no signers file");
        let naming_it = signers_file(&upgrade::new_key(), &key);
        let refused = install_trust(&dir.join("naming"), Build::Official, Some(&naming_it), &key);
        assert!(refused.unwrap_err().contains("names the development key"));
        let _ = fs::remove_dir_all(&dir);
    }

    fn tempdir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}
