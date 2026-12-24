//! A disk image's partition table, read from its GPT; the check that the image is laid out as the
//! install stick: the EFI system partition and slot A's `/usr` and its verity hashes, minimized,
//! on a 1 GB stick; the check that the Raspberry Pi image is laid out as its card as flashed (the
//! selector, boot A and boot B, which the board's firmware reads in place of the EFI system
//! partition, slot A's verity hashes and slot A's `/usr`, last) and that boot A holds what the
//! firmware loads; and whether a disk holds an install (the hands-on lab's box).

use std::fmt;

/// The architecture an image is for: its `/usr` partitions have a GPT type of their own on each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// The first platform's.
    X86_64,
    /// The Raspberry Pi's.
    Arm64,
}

/// What a partition is, by its GPT type (the Discoverable Partitions Specification's, for the
/// image's architecture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Esp,
    Usr,
    UsrVerity,
    Var,
    Other,
}

impl Kind {
    /// Each architecture's: the EFI system partition's and `/var`'s are the same on both.
    const X86_64: [(&'static str, Kind); 4] = [
        ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", Kind::Esp),
        ("8484680c-9521-48c6-9c11-b0720656f69e", Kind::Usr),
        ("77ff5f63-e7b6-4633-acf4-1565b864c0e6", Kind::UsrVerity),
        ("4d21b016-b534-45c2-a9fb-5c16e091fd2d", Kind::Var),
    ];
    const ARM64: [(&'static str, Kind); 4] = [
        ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", Kind::Esp),
        ("b0e01050-ee5f-4390-949a-9101b17104e9", Kind::Usr),
        ("6e11a4e7-fbca-4ded-b9e9-e1a512bb664e", Kind::UsrVerity),
        ("4d21b016-b534-45c2-a9fb-5c16e091fd2d", Kind::Var),
    ];

    fn of(arch: Arch, type_uuid: &str) -> Kind {
        let types = match arch {
            Arch::X86_64 => &Self::X86_64,
            Arch::Arm64 => &Self::ARM64,
        };
        types.iter().find(|(uuid, _)| *uuid == type_uuid).map_or(Kind::Other, |(_, kind)| *kind)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Kind::Esp => "esp",
            Kind::Usr => "usr",
            Kind::UsrVerity => "usr-verity",
            Kind::Var => "var",
            Kind::Other => "other",
        })
    }
}

/// One partition of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    /// Its number, from 1: its entry's place in the table.
    pub number: u32,
    pub kind: Kind,
    pub label: String,
    pub uuid: String,
    /// Where it starts on the disk, in bytes.
    pub start: u64,
    pub size: u64,
}

const SECTOR: usize = 512;

/// The partitions of a disk image for `arch`, in the order of the table, from its first bytes: the
/// protective MBR, the GPT header and the partition entries (the first 34 sectors cover them all).
pub fn read(disk: &[u8], arch: Arch) -> Result<Vec<Partition>, String> {
    let header = disk.get(SECTOR..2 * SECTOR).ok_or("the image is too short for a GPT header")?;
    if &header[..8] != b"EFI PART" {
        return Err("the image has no GPT".into());
    }
    let entries_at = u64_at(header, 72) as usize * SECTOR;
    let count = u32_at(header, 80) as usize;
    let entry_size = u32_at(header, 84) as usize;
    let mut partitions = Vec::new();
    for n in 0..count {
        let at = entries_at + n * entry_size;
        let entry = disk.get(at..at + entry_size).ok_or("the image ends inside its partition entries")?;
        if entry[..16].iter().all(|b| *b == 0) {
            continue;
        }
        let first = u64_at(entry, 32);
        let last = u64_at(entry, 40);
        let name: Vec<u16> = entry[56..128].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let label = String::from_utf16_lossy(&name).trim_end_matches('\0').to_string();
        partitions.push(Partition {
            number: n as u32 + 1,
            kind: Kind::of(arch, &guid(&entry[..16])),
            label,
            uuid: guid(&entry[16..32]),
            start: first * SECTOR as u64,
            size: (last + 1 - first) * SECTOR as u64,
        });
    }
    Ok(partitions)
}

/// Whether the image is laid out as the install stick, with what is wrong if it isn't: the EFI
/// system partition and slot A (`/usr` and its verity hashes, both named for the image), nothing
/// else, slot A no bigger than the box's slot it is copied into, and all of it, `size` bytes, on a
/// 1 GB stick.
pub fn check(partitions: &[Partition], size: u64) -> Result<(), String> {
    let kinds: Vec<Kind> = partitions.iter().map(|p| p.kind).collect();
    let expected = [Kind::Esp, Kind::Usr, Kind::UsrVerity];
    if kinds != expected {
        let list = |kinds: &[Kind]| kinds.iter().map(Kind::to_string).collect::<Vec<_>>().join(", ");
        return Err(format!("the partitions are {}, not {}", list(&kinds), list(&expected)));
    }
    let (a, a_verity) = (&partitions[1], &partitions[2]);
    if a.label == EMPTY || a.label.is_empty() || a_verity.label != a.label {
        return Err(format!(
            "slot A is labelled {:?} and its hashes {:?}: both should name the image",
            a.label, a_verity.label
        ));
    }
    if a.size > SLOT || a_verity.size > SLOT_VERITY {
        return Err(format!(
            "slot A ({} and {} bytes) is bigger than the box's slot ({SLOT} and {SLOT_VERITY} bytes)",
            a.size, a_verity.size
        ));
    }
    if size > STICK {
        return Err(format!("the image is {} MiB, more than a 1 GB stick holds ({} MiB)", size >> 20, STICK >> 20));
    }
    Ok(())
}

/// Whether the Raspberry Pi image is laid out as its card as flashed (`docs/design/upgrades.md`, "The
/// card's layout"), with what is wrong if it isn't: the selector, boot A and boot B, all three of
/// the EFI system partition's type and labelled as the box finds them, slot A's verity hashes at
/// the slot's full size, and slot A's `/usr`, last, so the first boot can grow it, no bigger than
/// the slot; slot A's halves both named for the image.
pub fn check_card(partitions: &[Partition]) -> Result<(), String> {
    let kinds: Vec<Kind> = partitions.iter().map(|p| p.kind).collect();
    let expected = [Kind::Esp, Kind::Esp, Kind::Esp, Kind::UsrVerity, Kind::Usr];
    if kinds != expected {
        let list = |kinds: &[Kind]| kinds.iter().map(Kind::to_string).collect::<Vec<_>>().join(", ");
        return Err(format!("the partitions are {}, not {}", list(&kinds), list(&expected)));
    }
    let labels: Vec<&str> = partitions[..3].iter().map(|p| p.label.as_str()).collect();
    if labels != CARD_LABELS {
        return Err(format!("the FAT partitions are labelled {labels:?}, not {CARD_LABELS:?}"));
    }
    let (a_verity, a) = (&partitions[3], &partitions[4]);
    if a.label == EMPTY || a.label.is_empty() || a_verity.label != a.label {
        return Err(format!(
            "slot A is labelled {:?} and its hashes {:?}: both should name the image",
            a.label, a_verity.label
        ));
    }
    if a_verity.size != SLOT_VERITY {
        return Err(format!("slot A's verity hashes are {} bytes, not the slot's {SLOT_VERITY}", a_verity.size));
    }
    if a.size > SLOT {
        return Err(format!("slot A's /usr ({} bytes) is bigger than the slot ({SLOT} bytes)", a.size));
    }
    Ok(())
}

/// The labels of the card's three FAT partitions, the selector's and the two boot partitions', as
/// the box finds them (`crates/debian-hal/src/firmware.rs`).
pub const CARD_LABELS: [&str; 3] = ["wrenway-select", "wrenway-boot-a", "wrenway-boot-b"];

/// Whether the Raspberry Pi image's boot partition holds what the Pi 5's firmware loads, with what is
/// missing or wrong if it doesn't: `files`, every file on it (`overlays/vc4-kms-v3d.dtbo`), and
/// `cmdline`, its `cmdline.txt`. The command line is one line, and carries the verity root hash of
/// slot A (`usrhash=`), from which the initrd finds `/usr` and its hashes by their partition UUIDs:
/// the hash's first half is the data's, its second the hashes'. It also turns the kernel's memory
/// controller on, without which nothing holds a plugin to its memory.
pub fn check_boot(partitions: &[Partition], files: &[String], cmdline: &str) -> Result<(), String> {
    let missing: Vec<&str> = BOOT_FILES.iter().copied().filter(|f| !files.iter().any(|have| have == f)).collect();
    if !missing.is_empty() {
        return Err(format!("the boot partition has no {}", missing.join(", ")));
    }
    let line = cmdline.strip_suffix('\n').unwrap_or(cmdline);
    if line.contains('\n') {
        return Err("cmdline.txt is more than one line: the firmware reads only the first".into());
    }
    let mut hashes = line.split(' ').filter_map(|word| word.strip_prefix("usrhash="));
    let (Some(hash), None) = (hashes.next(), hashes.next()) else {
        return Err("cmdline.txt doesn't carry one verity root hash (usrhash=)".into());
    };
    let uuid = |kind: Kind| partitions.iter().find(|p| p.kind == kind).map(|p| p.uuid.replace('-', ""));
    let hex = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex || uuid(Kind::Usr).as_deref() != Some(&hash[..32]) || uuid(Kind::UsrVerity).as_deref() != Some(&hash[32..])
    {
        return Err(format!("cmdline.txt's root hash {hash} isn't slot A's"));
    }
    if !line.split(' ').any(|word| word == "cgroup_enable=memory") {
        return Err("cmdline.txt doesn't turn the memory controller on (cgroup_enable=memory)".into());
    }
    Ok(())
}

/// What the Pi 5's firmware loads from the boot partition: its configuration, the command line, the
/// kernel and the initrd by the names `config.txt` gives them, and the board's device trees, for
/// both its chip revisions. It refuses a partition with no device tree for the board.
const BOOT_FILES: [&str; 6] =
    ["config.txt", "cmdline.txt", "kernel8.img", "initramfs8", "bcm2712-rpi-5-b.dtb", "bcm2712d0-rpi-5-b.dtb"];

/// Whether a disk holds an install, from its first bytes (as [`read`] takes them): it has a `/var`
/// partition, as the box's disk has once Wrenway is installed on it, and the stick never has.
pub fn holds_install(disk: &[u8]) -> bool {
    read(disk, Arch::X86_64).is_ok_and(|partitions| partitions.iter().any(|p| p.kind == Kind::Var))
}

/// The label of a slot that holds nothing (systemd-sysupdate's).
const EMPTY: &str = "_empty";

/// The box's slot A, which the installer copies the stick's into (ADR 0001): `/usr`, and its
/// verity hashes.
const SLOT: u64 = 2 << 30;
const SLOT_VERITY: u64 = 64 << 20;

/// What a 1 GB stick holds, in whole MiB: 1,000,000,000 bytes is 953.7 MiB.
const STICK: u64 = (1_000_000_000 >> 20) << 20;

/// A GUID as text, from its mixed-endian form on disk.
fn guid(b: &[u8]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    /// A disk's first 34 sectors with these partitions, back to back from sector 2048.
    fn disk(partitions: &[(&str, &str, u64)]) -> Vec<u8> {
        let mut disk = vec![0u8; 34 * SECTOR];
        let header = &mut disk[SECTOR..2 * SECTOR];
        header[..8].copy_from_slice(b"EFI PART");
        header[72..80].copy_from_slice(&2u64.to_le_bytes());
        header[80..84].copy_from_slice(&128u32.to_le_bytes());
        header[84..88].copy_from_slice(&128u32.to_le_bytes());
        let mut first = 2048u64;
        for (n, (type_uuid, label, size)) in partitions.iter().enumerate() {
            let entry = &mut disk[2 * SECTOR + n * 128..2 * SECTOR + (n + 1) * 128];
            entry[..16].copy_from_slice(&on_disk(type_uuid));
            entry[16..32].copy_from_slice(&on_disk(&format!("00000000-0000-4000-8000-0000000000{n:02x}")));
            let last = first + size / SECTOR as u64 - 1;
            entry[32..40].copy_from_slice(&first.to_le_bytes());
            entry[40..48].copy_from_slice(&last.to_le_bytes());
            for (i, unit) in label.encode_utf16().enumerate() {
                entry[56 + 2 * i..58 + 2 * i].copy_from_slice(&unit.to_le_bytes());
            }
            first = last + 1;
        }
        disk
    }

    fn on_disk(uuid: &str) -> [u8; 16] {
        let hex: Vec<u8> =
            (0..16).map(|i| u8::from_str_radix(&uuid.replace('-', "")[2 * i..2 * i + 2], 16).unwrap()).collect();
        let mut b = [0u8; 16];
        b.copy_from_slice(&hex);
        b[..4].reverse();
        b[4..6].reverse();
        b[6..8].reverse();
        b
    }

    const ESP: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
    const USR_VERITY: &str = "77ff5f63-e7b6-4633-acf4-1565b864c0e6";
    const VAR: &str = "4d21b016-b534-45c2-a9fb-5c16e091fd2d";
    const USR_ARM64: &str = "b0e01050-ee5f-4390-949a-9101b17104e9";
    const USR_VERITY_ARM64: &str = "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e";

    /// The install stick as built: the EFI system partition and slot A, minimized.
    fn stick() -> Vec<(&'static str, &'static str, u64)> {
        vec![(ESP, "ESP", 100 * MIB), (USR, "wrenway_0.1.0", 226 * MIB), (USR_VERITY, "wrenway_0.1.0", 2 * MIB)]
    }

    /// The image file of a stick with these partitions: theirs and a MiB of tables around them.
    fn image_size(partitions: &[(&str, &str, u64)]) -> u64 {
        partitions.iter().map(|p| p.2).sum::<u64>() + 2 * MIB
    }

    /// A box's disk as ADR 0001 lays it out, which the installer writes.
    fn installed() -> Vec<(&'static str, &'static str, u64)> {
        vec![
            (ESP, "ESP", 512 * MIB),
            (USR, "wrenway_0.1.0", 2048 * MIB),
            (USR_VERITY, "wrenway_0.1.0", 64 * MIB),
            (USR, "_empty", 2048 * MIB),
            (USR_VERITY, "_empty", 64 * MIB),
            (VAR, "wrenway-var", 16384 * MIB),
        ]
    }

    #[test]
    fn the_table_reads_each_partitions_kind_label_uuid_and_size_in_order() {
        let partitions = read(&disk(&installed()), Arch::X86_64).unwrap();

        assert_eq!(partitions.len(), 6);
        assert_eq!(partitions[0].kind, Kind::Esp);
        assert_eq!(
            partitions[1],
            Partition {
                number: 2,
                kind: Kind::Usr,
                label: "wrenway_0.1.0".into(),
                uuid: "00000000-0000-4000-8000-000000000001".into(),
                start: 2048 * 512 + 512 * MIB,
                size: 2048 * MIB,
            }
        );
        assert_eq!(partitions[4].label, "_empty");
        assert_eq!(partitions[5].kind, Kind::Var);
    }

    #[test]
    fn a_disk_without_a_gpt_is_refused() {
        assert_eq!(read(&vec![0u8; 34 * SECTOR], Arch::X86_64).unwrap_err(), "the image has no GPT");
    }

    #[test]
    fn the_stick_as_built_passes() {
        assert_eq!(check(&read(&disk(&stick()), Arch::X86_64).unwrap(), image_size(&stick())), Ok(()));
    }

    #[test]
    fn a_stick_with_a_slot_b_or_a_var_fails() {
        let mut with_var = stick();
        with_var.push((VAR, "wrenway-var", 512 * MIB));

        let error = check(&read(&disk(&with_var), Arch::X86_64).unwrap(), image_size(&with_var)).unwrap_err();
        let full = check(&read(&disk(&installed()), Arch::X86_64).unwrap(), image_size(&installed())).unwrap_err();

        assert_eq!(error, "the partitions are esp, usr, usr-verity, var, not esp, usr, usr-verity");
        assert!(full.starts_with("the partitions are esp, usr, usr-verity, usr, usr-verity, var, not"), "{full}");
    }

    #[test]
    fn a_stick_that_no_longer_fits_a_1_gb_stick_fails() {
        let mut grown = stick();
        grown[1].2 = 900 * MIB;

        let error = check(&read(&disk(&grown), Arch::X86_64).unwrap(), image_size(&grown)).unwrap_err();

        assert_eq!(error, "the image is 1004 MiB, more than a 1 GB stick holds (953 MiB)");
    }

    #[test]
    fn a_stick_that_just_fits_a_1_gb_stick_passes() {
        let mut grown = stick();
        grown[1].2 = 849 * MIB;

        assert_eq!(check(&read(&disk(&grown), Arch::X86_64).unwrap(), image_size(&grown)), Ok(()));
    }

    #[test]
    fn a_slot_a_that_doesnt_name_the_image_fails() {
        let mut stick = stick();
        stick[2].1 = "wrenway_0.0.9";

        let error = check(&read(&disk(&stick), Arch::X86_64).unwrap(), image_size(&stick)).unwrap_err();

        assert!(error.starts_with("slot A is labelled"), "{error}");
    }

    #[test]
    fn a_slot_a_bigger_than_the_boxs_slot_fails() {
        let mut stick = stick();
        stick[2].2 = 65 * MIB;

        let error = check(&read(&disk(&stick), Arch::X86_64).unwrap(), image_size(&stick)).unwrap_err();

        assert!(error.starts_with("slot A ("), "{error}");
    }

    #[test]
    fn a_disk_holds_an_install_when_it_has_a_var_partition() {
        assert!(holds_install(&disk(&installed())));
        assert!(!holds_install(&disk(&stick())));
        assert!(!holds_install(&vec![0u8; 34 * SECTOR]), "an empty disk");
    }
    /// The Raspberry Pi image as built: the selector, boot A and B, and slot A, for arm64.
    fn card() -> Vec<(&'static str, &'static str, u64)> {
        vec![
            (ESP, "wrenway-select", 8 * MIB),
            (ESP, "wrenway-boot-a", 256 * MIB),
            (ESP, "wrenway-boot-b", 256 * MIB),
            (USR_VERITY_ARM64, "wrenway_0.1.0", 64 * MIB),
            (USR_ARM64, "wrenway_0.1.0", 240 * MIB),
        ]
    }

    /// Slot A's partition UUIDs on [`card`] (`/usr` the fifth, its hashes the fourth), as the
    /// test's table gives them, and the root hash they are the halves of.
    const CARD_HASH: &str = "0000000000004000800000000000000400000000000040008000000000000003";

    fn boot_files() -> Vec<String> {
        ["config.txt", "cmdline.txt", "kernel8.img", "initramfs8", "bcm2712-rpi-5-b.dtb", "bcm2712d0-rpi-5-b.dtb"]
            .into_iter()
            .chain(["overlays/overlay_map.dtb", "overlays/vc4-kms-v3d.dtbo"])
            .map(String::from)
            .collect()
    }

    #[test]
    fn the_raspberry_pi_image_reads_as_its_card_as_flashed_and_passes() {
        let partitions = read(&disk(&card()), Arch::Arm64).unwrap();

        let kinds: Vec<Kind> = partitions.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [Kind::Esp, Kind::Esp, Kind::Esp, Kind::UsrVerity, Kind::Usr]);
        assert_eq!(partitions.iter().map(|p| p.number).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert_eq!(check_card(&partitions), Ok(()));
    }

    #[test]
    fn slot_a_of_the_other_architecture_is_no_slot_a() {
        let x86_64 = check_card(&read(&disk(&card()), Arch::X86_64).unwrap()).unwrap_err();
        let arm64 = check(&read(&disk(&stick()), Arch::Arm64).unwrap(), image_size(&stick())).unwrap_err();

        assert_eq!(x86_64, "the partitions are esp, esp, esp, other, other, not esp, esp, esp, usr-verity, usr");
        assert_eq!(arm64, "the partitions are esp, other, other, not esp, usr, usr-verity");
    }

    #[test]
    fn a_card_with_one_boot_partition_or_its_usr_before_its_hashes_fails() {
        let old = vec![
            (ESP, "ESP", 256 * MIB),
            (USR_ARM64, "wrenway_0.1.0", 240 * MIB),
            (USR_VERITY_ARM64, "wrenway_0.1.0", 2 * MIB),
        ];
        let mut swapped = card();
        swapped.swap(3, 4);

        let old = check_card(&read(&disk(&old), Arch::Arm64).unwrap()).unwrap_err();
        let swapped = check_card(&read(&disk(&swapped), Arch::Arm64).unwrap()).unwrap_err();

        assert_eq!(old, "the partitions are esp, usr, usr-verity, not esp, esp, esp, usr-verity, usr");
        assert_eq!(swapped, "the partitions are esp, esp, esp, usr, usr-verity, not esp, esp, esp, usr-verity, usr");
    }

    #[test]
    fn a_card_whose_fat_partitions_the_box_cant_tell_apart_fails() {
        let mut card = card();
        card[2].1 = "ESP";

        let error = check_card(&read(&disk(&card), Arch::Arm64).unwrap()).unwrap_err();

        assert!(error.starts_with("the FAT partitions are labelled"), "{error}");
    }

    #[test]
    fn a_card_whose_hashes_arent_reserved_at_full_size_or_whose_usr_outgrew_the_slot_fails() {
        let mut small = card();
        small[3].2 = 2 * MIB;
        let mut big = card();
        big[4].2 = 2049 * MIB;

        let small = check_card(&read(&disk(&small), Arch::Arm64).unwrap()).unwrap_err();
        let big = check_card(&read(&disk(&big), Arch::Arm64).unwrap()).unwrap_err();

        assert!(small.starts_with("slot A's verity hashes are 2097152 bytes"), "{small}");
        assert!(big.starts_with("slot A's /usr (2148532224 bytes)"), "{big}");
    }

    #[test]
    fn a_boot_partition_with_the_files_and_slot_as_root_hash_passes() {
        let partitions = read(&disk(&card()), Arch::Arm64).unwrap();
        let cmdline = format!("usrhash={CARD_HASH} root=tmpfs console=serial0,115200 quiet cgroup_enable=memory\n");

        assert_eq!(check_boot(&partitions, &boot_files(), &cmdline), Ok(()));
    }

    #[test]
    fn a_command_line_that_leaves_the_memory_controller_off_fails() {
        let partitions = read(&disk(&card()), Arch::Arm64).unwrap();
        let cmdline = format!("usrhash={CARD_HASH} root=tmpfs\n");

        assert_eq!(
            check_boot(&partitions, &boot_files(), &cmdline),
            Err("cmdline.txt doesn't turn the memory controller on (cgroup_enable=memory)".into())
        );
    }

    #[test]
    fn a_boot_partition_without_a_device_tree_for_the_board_fails() {
        let partitions = read(&disk(&card()), Arch::Arm64).unwrap();
        let files: Vec<String> = boot_files().into_iter().filter(|f| f != "bcm2712d0-rpi-5-b.dtb").collect();
        let cmdline = format!("usrhash={}\n", CARD_HASH);

        assert_eq!(
            check_boot(&partitions, &files, &cmdline),
            Err("the boot partition has no bcm2712d0-rpi-5-b.dtb".into())
        );
    }

    #[test]
    fn a_command_line_without_slot_as_root_hash_fails() {
        let partitions = read(&disk(&card()), Arch::Arm64).unwrap();
        let other = format!("usrhash={}\n", "ab".repeat(32));

        let none = check_boot(&partitions, &boot_files(), "root=tmpfs quiet\n").unwrap_err();
        let wrong = check_boot(&partitions, &boot_files(), &other).unwrap_err();
        let two = check_boot(&partitions, &boot_files(), &format!("usrhash={0} usrhash={0}", CARD_HASH)).unwrap_err();

        assert_eq!(none, "cmdline.txt doesn't carry one verity root hash (usrhash=)");
        assert!(wrong.ends_with("isn't slot A's"), "{wrong}");
        assert_eq!(two, "cmdline.txt doesn't carry one verity root hash (usrhash=)");
    }

    #[test]
    fn a_command_line_of_two_lines_fails() {
        let partitions = read(&disk(&card()), Arch::Arm64).unwrap();
        let cmdline = format!("usrhash={}\nquiet\n", CARD_HASH);

        assert_eq!(
            check_boot(&partitions, &boot_files(), &cmdline),
            Err("cmdline.txt is more than one line: the firmware reads only the first".into())
        );
    }
}
