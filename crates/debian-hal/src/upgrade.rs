//! The USB upgrade of an installed x86-64 box: the stick the box runs live from is written into the
//! installed disk's inactive slot, with one trial boot (`wrenway-install` runs it for a request
//! without a snapshot to carry; docs/development/image.md, "USB upgrades on x86-64").
//!
//! The installed disk has six partitions: the ESP, two `/usr` + verity pairs (slot A, then B) and
//! `/var`. A slot's verity root hash is its two partitions' UUIDs, as systemd-repart names them, and
//! each kernel image in the ESP's `EFI/Linux/` names the hash of the slot it boots. The factory
//! image's entry is named after its kernel's version (generation zero); an upgrade's is
//! `wrenway-<generation>-<hash>+1.efi`, with one try, and systemd-boot counts it down to `+0-1` if
//! the trial fails. `wrenway-trial` blesses a healthy one, which drops the counter.
//!
//! The order is what keeps the box bootable at every step: the inactive slot's entry goes first,
//! then its partitions are written and read back, then its partition UUIDs, and only then is the new
//! entry published, copied under a name that can't boot and renamed once it reads back whole.
//!
//! What is decided from what the tools list is pure, and tested here; [`stage`] does the rest.

/// The partition types, as `partx` lists them.
pub const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
pub const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
pub const VERITY: &str = "77ff5f63-e7b6-4633-acf4-1565b864c0e6";
pub const VAR: &str = "4d21b016-b534-45c2-a9fb-5c16e091fd2d";

/// The boot entries' directory in the ESP, as mtools names it.
const LINUX: &str = "::/EFI/Linux/";
/// A new entry while it is copied: without `.efi`, systemd-boot doesn't list it.
const PENDING: &str = "::/EFI/Linux/wrenway.pending";

const MIB: u64 = 1024 * 1024;

/// One partition, as `partx -gr -o NR,START,SECTORS,UUID,TYPE,NAME` lists it, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    pub number: u32,
    pub start: u64,
    pub size: u64,
    pub guid: String,
    pub kind: String,
    pub name: String,
}

/// The partitions `partx` listed, checked to be in order, apart, of the types `expected`, and with
/// distinct UUIDs.
pub fn layout(listing: &str, expected: &[&str], what: &str) -> Result<Vec<Partition>, String> {
    let mut parts = Vec::new();
    // The primary GPT ends at sector 34.
    let mut end = 34 * 512;
    for line in listing.lines().filter(|l| !l.trim().is_empty()) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [nr, start, sectors, guid, kind, name] = fields[..] else {
            return Err(format!("unexpected partition listing of {what}: {line:?}"));
        };
        let parse = |s: &str| s.parse::<u64>().map_err(|_| format!("unexpected partition listing of {what}: {line:?}"));
        let part = Partition {
            number: parse(nr)? as u32,
            start: parse(start)? * 512,
            size: parse(sectors)? * 512,
            guid: guid.to_ascii_lowercase(),
            kind: kind.to_ascii_lowercase(),
            name: name.to_string(),
        };
        if part.number as usize != parts.len() + 1 || part.start < end || part.size == 0 {
            return Err(format!("unexpected partition order on {what}"));
        }
        end = part.start + part.size;
        parts.push(part);
    }
    if parts.iter().map(|p| p.kind.as_str()).ne(expected.iter().copied()) {
        return Err(format!("unexpected disk layout on {what}"));
    }
    let mut guids: Vec<&str> = parts.iter().map(|p| p.guid.as_str()).collect();
    guids.sort_unstable();
    guids.dedup();
    if guids.len() != parts.len() {
        return Err(format!("duplicate partition UUID on {what}"));
    }
    Ok(parts)
}

/// A slot's verity root hash: its `/usr` and verity partitions' UUIDs, without dashes.
pub fn root_hash(usr: &Partition, verity: &Partition) -> String {
    format!("{}{}", usr.guid.replace('-', ""), verity.guid.replace('-', ""))
}

/// The installed disk's layout, checked: the ESP of 512 MiB, two slots of 2 GiB + 64 MiB, `/var`.
pub fn installed(listing: &str) -> Result<Vec<Partition>, String> {
    let parts = layout(listing, &[ESP, USR, VERITY, USR, VERITY, VAR], "the installed disk")?;
    if parts[5].name != "wrenway-var" || parts[0].size != 512 * MIB {
        return Err("the disk doesn't hold a Wrenway installation".into());
    }
    if parts[1..5].iter().map(|p| p.size).ne([2048 * MIB, 64 * MIB, 2048 * MIB, 64 * MIB]) {
        return Err("the installation's slots aren't of the expected sizes".into());
    }
    Ok(parts)
}

/// The embedded command line of a unified kernel image: its `.cmdline` PE section, split.
pub fn kernel_command_line(image: &[u8]) -> Result<Vec<String>, String> {
    let invalid = || "the kernel image isn't a valid EFI executable".to_string();
    let read = |offset: usize, size: usize| -> Result<u64, String> {
        let bytes = image.get(offset..offset + size).ok_or_else(invalid)?;
        Ok(bytes.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
    };
    let pe = read(60, 4)? as usize;
    if read(pe, 4)? != 0x4550 {
        return Err(invalid());
    }
    let sections = read(pe + 6, 2)? as usize;
    let table = pe + 24 + read(pe + 20, 2)? as usize;
    for i in 0..sections {
        let section = table + 40 * i;
        if image.get(section..section + 8) == Some(b".cmdline".as_slice()) {
            let size = read(section + 8, 4)? as usize;
            if size == 0 || size > 65536 {
                return Err("the kernel image's command line is invalid".into());
            }
            let offset = read(section + 20, 4)? as usize;
            let line = image.get(offset..offset + size).ok_or_else(invalid)?;
            let line = String::from_utf8_lossy(line);
            return Ok(line.trim_end_matches('\0').split_whitespace().map(str::to_string).collect());
        }
    }
    Err("the kernel image has no command line".into())
}

/// A boot entry's name, `wrenway-<version>-<hash>[+0-1].efi`: its generation (zero for the factory
/// image, whose version is its kernel's), the slot's hash, and whether its trial was spent.
fn entry(name: &str) -> Option<(u64, &str, bool)> {
    let rest = name.strip_prefix("wrenway-")?.strip_suffix(".efi")?;
    let (rest, spent) = match rest.strip_suffix("+0-1") {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    let (version, hash) = rest.rsplit_once('-')?;
    if version.is_empty() || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let generation = if version.bytes().all(|b| b.is_ascii_digit()) { version.parse().ok()? } else { 0 };
    Some((generation, hash, spent))
}

/// What the boot entries say about the two slots.
#[derive(Debug, PartialEq, Eq)]
pub struct Slots {
    /// The new entry's generation.
    pub generation: u64,
    /// The hash of the slot the box runs, the last accepted one.
    pub active: String,
    /// The entry of the running slot.
    pub active_entry: String,
    /// The slot that is written: 0 for A, 1 for B.
    pub target: usize,
    /// The inactive slot's entry, if it has one: it goes before the slot is written.
    pub previous: Option<String>,
}

/// Which slot is the running one and which is written, from the ESP's entries (their file names)
/// and the slots' hashes. The running one is the newest accepted entry: the highest generation
/// without a counter. A pending trial (`+1`), an entry of neither slot, or two of one, is refused.
pub fn slots(entries: &[&str], hashes: [&str; 2]) -> Result<Slots, String> {
    let mut good = Vec::new();
    let mut seen: Vec<(&str, &str)> = Vec::new();
    for name in entries {
        if *name == "wrenway.pending" {
            // An interrupted copy: it can't boot, and the next one overwrites it.
            continue;
        }
        let (generation, hash, spent) =
            entry(name).ok_or_else(|| format!("unrecognised boot entry, or a trial still pending: {name}"))?;
        if !hashes.contains(&hash) || seen.iter().any(|(h, _)| *h == hash) {
            return Err("the boot entries and the disk's slots disagree".into());
        }
        seen.push((hash, name));
        if !spent {
            good.push((generation, hash, *name));
        }
    }
    good.sort_unstable();
    if good.is_empty() || good.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err("no single working image to keep".into());
    }
    let (generation, active, active_entry) = *good.last().expect("not empty");
    let target = usize::from(hashes[0] == active);
    let previous = seen.iter().find(|(h, _)| *h == hashes[target]).map(|(_, n)| n.to_string());
    Ok(Slots {
        generation: (generation + 1).max(1_000_000),
        active: active.to_string(),
        active_entry: active_entry.to_string(),
        target,
        previous,
    })
}

/// The checks before anything is written: the stick's pair fits the target slot, shares no UUID
/// with the rest of the disk, is the one the box booted, and its kernel image has trial boots and
/// the running one's profile (debug or shipped).
pub fn check(
    pair: &[Partition],
    disk: &[Partition],
    target: &[Partition],
    booted: &[String],
    new_kernel: &[String],
    active_kernel: &[String],
) -> Result<String, String> {
    if pair.iter().zip(target).any(|(p, q)| p.size > q.size) {
        return Err("the new image is too large for the slot".into());
    }
    if disk.iter().filter(|p| !target.contains(p)).any(|p| pair.iter().any(|q| q.guid == p.guid)) {
        return Err("the stick's image is already installed".into());
    }
    let hash = root_hash(&pair[0], &pair[1]);
    let usrhash = format!("usrhash={hash}");
    if !booted.contains(&usrhash) {
        return Err("the box didn't boot from this stick".into());
    }
    if !new_kernel.iter().any(|o| o == "wrenway.ab=1") || !new_kernel.contains(&usrhash) {
        return Err("the stick's image has no trial boots".into());
    }
    let debug = |options: &[String]| options.iter().any(|o| o == "systemd.getty_auto=1");
    if debug(new_kernel) != debug(active_kernel) {
        return Err("the stick and the installation are of different profiles (debug and shipped)".into());
    }
    Ok(hash)
}

/// The new entry's name: one try.
pub fn trial(generation: u64, hash: &str) -> String {
    format!("{LINUX}wrenway-{generation}-{hash}+1.efi")
}

/// Writes the stick `image` (the disk the box booted) into the installed `disk`'s inactive slot, with
/// one trial boot.
#[cfg(target_os = "linux")]
pub async fn stage(image: &str, disk: &str) -> Result<String, String> {
    use std::{
        fs::OpenOptions,
        os::unix::fs::{FileTypeExt, OpenOptionsExt},
    };

    use crate::tools::run;

    let block = |path: &str| std::fs::metadata(path).is_ok_and(|m| m.file_type().is_block_device());
    if !block(image) || !block(disk) || std::fs::canonicalize(image).ok() == std::fs::canonicalize(disk).ok() {
        return Err("the stick and the installed disk must be two disks".into());
    }
    if run("blockdev", &["--getss", disk]).await?.trim() != "512" {
        return Err("the installed disk doesn't have 512-byte sectors".into());
    }
    // Linux refuses O_EXCL while a partition of the disk is mounted or otherwise in use.
    let mut dst = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_EXCL)
        .open(disk)
        .map_err(|e| format!("{disk} is in use or can't be opened: {e}"))?;
    let tmp = tempdir()?;
    let result = staged(image, disk, &mut dst, &tmp).await;
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

#[cfg(target_os = "linux")]
async fn staged(image: &str, disk: &str, dst: &mut std::fs::File, tmp: &std::path::Path) -> Result<String, String> {
    use crate::tools::run;

    let stick = layout(&partitions(image).await?, &[ESP, USR, VERITY], "the stick")?;
    let parts = installed(&partitions(disk).await?)?;
    let hashes = [root_hash(&parts[1], &parts[2]), root_hash(&parts[3], &parts[4])];
    let fat = format!("{disk}@@{}", parts[0].start);

    let listed = run("mdir", &["-b", "-i", &fat, LINUX]).await?;
    let names: Vec<&str> =
        listed.lines().filter_map(|l| l.trim().rsplit('/').next()).filter(|n| !n.is_empty()).collect();
    let slots = slots(&names, [&hashes[0], &hashes[1]])?;
    let target = &parts[1 + 2 * slots.target..3 + 2 * slots.target];

    let read = |name: &str| std::fs::read(tmp.join(name)).map_err(|e| format!("{name}: {e}"));
    let active = tmp.join("active.efi");
    run("mcopy", &["-i", &fat, &format!("{LINUX}{}", slots.active_entry), path(&active)?]).await?;
    let active_kernel = kernel_command_line(&read("active.efi")?)?;
    if !active_kernel.contains(&format!("usrhash={}", slots.active)) {
        return Err("the running slot's entry boots another slot".into());
    }
    let media = format!("{image}@@{}", stick[0].start);
    let stick_entries = run("mdir", &["-b", "-i", &media, LINUX]).await?;
    let [stick_entry] = stick_entries.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>()[..] else {
        return Err("the stick doesn't have exactly one boot entry".into());
    };
    let kernel = tmp.join("new.efi");
    run("mcopy", &["-i", &media, stick_entry, path(&kernel)?]).await?;
    let new_kernel = kernel_command_line(&read("new.efi")?)?;
    let booted: Vec<String> = std::fs::read_to_string("/proc/cmdline")
        .map_err(|e| format!("/proc/cmdline: {e}"))?
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let hash = check(&stick[1..3], &parts, target, &booted, &new_kernel, &active_kernel)?;

    // The slot's entry goes before its partitions are touched: no entry may name a half-written slot.
    if let Some(previous) = &slots.previous {
        run("mdel", &["-i", &fat, &format!("{LINUX}{previous}")]).await?;
        dst.sync_all().map_err(|e| format!("{disk}: {e}"))?;
    }
    let mut src = std::fs::File::open(image).map_err(|e| format!("{image}: {e}"))?;
    let mut gpt = Vec::new();
    for (from, to) in stick[1..3].iter().zip(target) {
        copy_partition(&mut src, dst, from, to)?;
        gpt.extend([
            format!("-u{}:{}", to.number, from.guid),
            format!("-c{}:{}", to.number, from.name),
            format!("-A{}:set:60", to.number),
        ]);
    }
    gpt.push(disk.to_string());
    run("sgdisk", &gpt).await?;
    let updated = installed(&partitions(disk).await?)?;
    for (old, new) in parts.iter().zip(&updated) {
        match target.iter().position(|t| t == old) {
            Some(i) => {
                if (old.start, old.size, &stick[1 + i].guid) != (new.start, new.size, &new.guid) {
                    return Err("the slot's partition table didn't update as written".into());
                }
            }
            None if old != new => return Err("a partition outside the slot changed".into()),
            None => {}
        }
    }
    dst.sync_all().map_err(|e| format!("{disk}: {e}"))?;

    // Published last: copied under a name that can't boot, read back, then renamed.
    run("mcopy", &["-o", "-i", &fat, path(&kernel)?, PENDING]).await?;
    dst.sync_all().map_err(|e| format!("{disk}: {e}"))?;
    let check = tmp.join("check.efi");
    run("mcopy", &["-i", &fat, PENDING, path(&check)?]).await?;
    if read("check.efi")? != read("new.efi")? {
        return Err("the new kernel image didn't read back as written".into());
    }
    let trial = trial(slots.generation, &hash);
    run("mren", &["-i", &fat, PENDING, &trial]).await?;
    dst.sync_all().map_err(|e| format!("{disk}: {e}"))?;
    tracing::info!("staged one trial boot: {trial}");
    Ok(trial)
}

/// Copies one partition of the stick onto one of the disk, synced, then reads it back and compares
/// the two by their SHA-256.
/// What `partx` lists of a disk's partitions.
#[cfg(target_os = "linux")]
async fn partitions(path: &str) -> Result<String, String> {
    crate::tools::run("partx", &["-gr", "-o", "NR,START,SECTORS,UUID,TYPE,NAME", path]).await
}

#[cfg(target_os = "linux")]
fn copy_partition(
    src: &mut std::fs::File,
    dst: &mut std::fs::File,
    from: &Partition,
    to: &Partition,
) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};

    use ring::digest::{Context, SHA256};

    let failed = |e: std::io::Error| format!("copying partition {} onto {}: {e}", from.number, to.number);
    src.seek(SeekFrom::Start(from.start)).map_err(failed)?;
    dst.seek(SeekFrom::Start(to.start)).map_err(failed)?;
    let mut buffer = vec![0; MIB as usize];
    let mut written = Context::new(&SHA256);
    let mut left = from.size;
    while left > 0 {
        let chunk = &mut buffer[..left.min(MIB) as usize];
        src.read_exact(chunk).map_err(failed)?;
        dst.write_all(chunk).map_err(failed)?;
        written.update(chunk);
        left -= chunk.len() as u64;
    }
    dst.sync_all().map_err(failed)?;
    dst.seek(SeekFrom::Start(to.start)).map_err(failed)?;
    let mut back = Context::new(&SHA256);
    let mut left = from.size;
    while left > 0 {
        let chunk = &mut buffer[..left.min(MIB) as usize];
        dst.read_exact(chunk).map_err(failed)?;
        back.update(chunk);
        left -= chunk.len() as u64;
    }
    if written.finish().as_ref() != back.finish().as_ref() {
        return Err(format!("partition {} didn't read back as written", to.number));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn tempdir() -> Result<std::path::PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("wrenway-upgrade-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

#[cfg(target_os = "linux")]
fn path(path: &std::path::Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| format!("{} isn't UTF-8", path.display()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const A: &str = "db68c4d742d79ce4c41f67b7681343fa184ea977864463150089185a2c8af859";
    const B: &str = "a78c0b85ec9ab1e39484eb23d8910292f46ae5c8e078de6281ee8e642a6b8dc8";

    pub(crate) fn listing() -> String {
        [
            format!("1 2048 1048576 af0bec96-a4ca-4d2d-b475-cb0e33387205 {ESP} esp"),
            format!("2 1050624 4194304 db68c4d7-42d7-9ce4-c41f-67b7681343fa {USR} wrenway_0.1.0"),
            format!("3 5244928 131072 184ea977-8644-6315-0089-185a2c8af859 {VERITY} wrenway_0.1.0"),
            format!("4 5376000 4194304 11111111-2222-3333-4444-555555555555 {USR} _empty"),
            format!("5 9570304 131072 66666666-7777-8888-9999-aaaaaaaaaaaa {VERITY} _empty"),
            format!("6 9701376 33554432 0f0f0f0f-1111-2222-3333-444444444444 {VAR} wrenway-var"),
        ]
        .join("\n")
    }

    #[test]
    fn an_installed_disk_is_read_with_its_slots_hashes() {
        let parts = installed(&listing()).unwrap();
        assert_eq!(parts[1].start, 1050624 * 512);
        assert_eq!(root_hash(&parts[1], &parts[2]), A);
    }

    #[test]
    fn a_disk_of_another_layout_is_refused() {
        let swapped = listing().replace(" wrenway-var", " other");
        assert!(installed(&swapped).is_err());
        let small = listing().replace("1 2048 1048576", "1 2048 1048000");
        assert!(installed(&small).is_err());
        let overlapping = listing().replace("4 5376000", "4 5300000");
        assert!(installed(&overlapping).is_err());
        assert!(layout(&listing(), &[ESP, USR, VERITY], "a stick").is_err());
    }

    #[test]
    fn a_factory_install_writes_slot_b_and_keeps_a() {
        let factory = format!("wrenway-6.12.122+deb13-amd64-{A}.efi");
        let slots = slots(&[&factory], [A, B]).unwrap();
        assert_eq!(
            slots,
            Slots { generation: 1_000_000, active: A.into(), active_entry: factory, target: 1, previous: None }
        );
    }

    #[test]
    fn after_an_accepted_upgrade_the_next_one_writes_slot_a_again() {
        let factory = format!("wrenway-6.12.122+deb13-amd64-{A}.efi");
        let upgraded = format!("wrenway-1000000-{B}.efi");
        let slots = slots(&[&factory, &upgraded], [A, B]).unwrap();
        assert_eq!((slots.active.as_str(), slots.target, slots.generation), (B, 0, 1_000_001));
        assert_eq!(slots.previous, Some(factory));
    }

    #[test]
    fn a_failed_trial_is_replaced_and_the_running_slot_kept() {
        let factory = format!("wrenway-6.12.122+deb13-amd64-{A}.efi");
        let spent = format!("wrenway-1000000-{B}+0-1.efi");
        let slots = slots(&[&factory, &spent, "wrenway.pending"], [A, B]).unwrap();
        assert_eq!((slots.active.as_str(), slots.target), (A, 1));
        assert_eq!(slots.previous, Some(spent));
    }

    #[test]
    fn a_pending_trial_or_a_stray_entry_is_refused() {
        let factory = format!("wrenway-6.12.122+deb13-amd64-{A}.efi");
        assert!(slots(&[&factory, &format!("wrenway-1000000-{B}+1.efi")], [A, B]).is_err());
        assert!(slots(&[&factory, "other.efi"], [A, B]).is_err());
        assert!(slots(&[&factory, &format!("wrenway-1000000-{A}.efi")], [A, B]).is_err());
        assert!(slots(&[&format!("wrenway-1000000-{B}+0-1.efi")], [A, B]).is_err());
    }

    fn pe(cmdline: &str) -> Vec<u8> {
        let mut image = vec![0u8; 0x400];
        image[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(&0x4550u32.to_le_bytes());
        image[0x86..0x88].copy_from_slice(&2u16.to_le_bytes());
        image[0x94..0x96].copy_from_slice(&0xf0u16.to_le_bytes());
        let table = 0x80 + 24 + 0xf0;
        image[table..table + 8].copy_from_slice(b".linux\0\0");
        let section = table + 40;
        image[section..section + 8].copy_from_slice(b".cmdline");
        image[section + 8..section + 12].copy_from_slice(&(cmdline.len() as u32 + 1).to_le_bytes());
        image[section + 20..section + 24].copy_from_slice(&0x300u32.to_le_bytes());
        image[0x300..0x300 + cmdline.len()].copy_from_slice(cmdline.as_bytes());
        image
    }

    #[test]
    fn the_kernel_images_command_line_is_read_from_its_section() {
        let line = kernel_command_line(&pe(&format!("usrhash={B} wrenway.ab=1 quiet"))).unwrap();
        assert_eq!(line, [format!("usrhash={B}"), "wrenway.ab=1".into(), "quiet".into()]);
        assert!(kernel_command_line(b"MZ not a pe").is_err());
    }

    #[test]
    fn the_stick_must_be_the_booted_image_with_trial_boots_and_the_same_profile() {
        let parts = installed(&listing()).unwrap();
        let mut pair = parts[3..5].to_vec();
        pair[0].guid = "a78c0b85-ec9a-b1e3-9484-eb23d8910292".into();
        pair[1].guid = "f46ae5c8-e078-de62-81ee-8e642a6b8dc8".into();
        pair[0].size -= MIB;
        let target = &parts[3..5];
        let booted = vec![format!("usrhash={B}")];
        let new = vec![format!("usrhash={B}"), "wrenway.ab=1".into()];
        let active = vec![format!("usrhash={A}")];
        assert_eq!(check(&pair, &parts, target, &booted, &new, &active).unwrap(), B);
        assert!(check(&pair, &parts, target, &[format!("usrhash={A}")], &new, &active).is_err());
        assert!(check(&pair, &parts, target, &booted, &[format!("usrhash={B}")], &active).is_err());
        let debug: Vec<String> = [active.clone(), vec!["systemd.getty_auto=1".into()]].concat();
        assert!(check(&pair, &parts, target, &booted, &new, &debug).is_err());
        let installed_already = &parts[1..3];
        let same = installed_already.to_vec();
        assert!(
            check(
                &same,
                &parts,
                target,
                &[format!("usrhash={A}")],
                &[format!("usrhash={A}"), "wrenway.ab=1".into()],
                &active
            )
            .is_err()
        );
        let mut large = pair.clone();
        large[0].size += 2 * MIB;
        assert!(check(&large, &parts, target, &booted, &new, &active).is_err());
    }

    #[test]
    fn the_trial_entry_has_one_try() {
        assert_eq!(trial(1_000_001, B), format!("::/EFI/Linux/wrenway-1000001-{B}+1.efi"));
    }
}
