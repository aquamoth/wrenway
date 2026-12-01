//! The image's partition table, read from its GPT, and the check that it is laid out as ADR 0001
//! says: the EFI partition, slot A's `/usr` and its verity hashes, an empty slot B of the same
//! size, and `/var` last, where it can grow.

use std::fmt;

/// What a partition is, by its GPT type (the Discoverable Partitions Specification's, x86-64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Esp,
    Usr,
    UsrVerity,
    Var,
    Other,
}

impl Kind {
    const TYPES: [(&'static str, Kind); 4] = [
        ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", Kind::Esp),
        ("8484680c-9521-48c6-9c11-b0720656f69e", Kind::Usr),
        ("77ff5f63-e7b6-4633-acf4-1565b864c0e6", Kind::UsrVerity),
        ("4d21b016-b534-45c2-a9fb-5c16e091fd2d", Kind::Var),
    ];

    fn of(type_uuid: &str) -> Kind {
        Self::TYPES.iter().find(|(uuid, _)| *uuid == type_uuid).map_or(Kind::Other, |(_, kind)| *kind)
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
    pub kind: Kind,
    pub label: String,
    pub uuid: String,
    pub size: u64,
}

const SECTOR: usize = 512;

/// The partitions of a disk image, in the order of the table, from its first bytes: the protective
/// MBR, the GPT header and the partition entries (the first 34 sectors cover them all).
pub fn read(disk: &[u8]) -> Result<Vec<Partition>, String> {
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
            kind: Kind::of(&guid(&entry[..16])),
            label,
            uuid: guid(&entry[16..32]),
            size: (last + 1 - first) * SECTOR as u64,
        });
    }
    Ok(partitions)
}

/// Whether the partitions are laid out as ADR 0001 says, with what is wrong if they aren't.
pub fn check(partitions: &[Partition]) -> Result<(), String> {
    let kinds: Vec<Kind> = partitions.iter().map(|p| p.kind).collect();
    let expected = [Kind::Esp, Kind::Usr, Kind::UsrVerity, Kind::Usr, Kind::UsrVerity, Kind::Var];
    if kinds != expected {
        let list = |kinds: &[Kind]| kinds.iter().map(Kind::to_string).collect::<Vec<_>>().join(", ");
        return Err(format!("the partitions are {}, not {}", list(&kinds), list(&expected)));
    }
    let (a, a_verity, b, b_verity) = (&partitions[1], &partitions[2], &partitions[3], &partitions[4]);
    if a.label == EMPTY || a_verity.label != a.label {
        return Err(format!(
            "slot A is labelled {:?} and its hashes {:?}: both should name the image",
            a.label, a_verity.label
        ));
    }
    if b.label != EMPTY || b_verity.label != EMPTY {
        return Err(format!("slot B is labelled {:?} and its hashes {:?}, not {EMPTY:?}", b.label, b_verity.label));
    }
    if a.size != b.size || a_verity.size != b_verity.size {
        return Err(format!(
            "slot B ({} and {} bytes) isn't the size of slot A ({} and {} bytes)",
            b.size, b_verity.size, a.size, a_verity.size
        ));
    }
    Ok(())
}

/// The label of a slot that holds nothing (systemd-sysupdate's).
const EMPTY: &str = "_empty";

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

    fn adr_layout() -> Vec<(&'static str, &'static str, u64)> {
        vec![
            (ESP, "ESP", 512 * MIB),
            (USR, "wrenway_0.1.0", 2048 * MIB),
            (USR_VERITY, "wrenway_0.1.0", 64 * MIB),
            (USR, "_empty", 2048 * MIB),
            (USR_VERITY, "_empty", 64 * MIB),
            (VAR, "wrenway-var", 512 * MIB),
        ]
    }

    #[test]
    fn the_table_reads_each_partitions_kind_label_uuid_and_size_in_order() {
        let partitions = read(&disk(&adr_layout())).unwrap();

        assert_eq!(partitions.len(), 6);
        assert_eq!(partitions[0].kind, Kind::Esp);
        assert_eq!(
            partitions[1],
            Partition {
                kind: Kind::Usr,
                label: "wrenway_0.1.0".into(),
                uuid: "00000000-0000-4000-8000-000000000001".into(),
                size: 2048 * MIB,
            }
        );
        assert_eq!(partitions[4].label, "_empty");
        assert_eq!(partitions[5].kind, Kind::Var);
    }

    #[test]
    fn a_disk_without_a_gpt_is_refused() {
        assert_eq!(read(&vec![0u8; 34 * SECTOR]).unwrap_err(), "the image has no GPT");
    }

    #[test]
    fn adr_0001s_layout_passes() {
        assert_eq!(check(&read(&disk(&adr_layout())).unwrap()), Ok(()));
    }

    #[test]
    fn a_missing_slot_b_fails() {
        let mut layout = adr_layout();
        layout.drain(3..5);

        let error = check(&read(&disk(&layout)).unwrap()).unwrap_err();

        assert_eq!(
            error,
            "the partitions are esp, usr, usr-verity, var, not esp, usr, usr-verity, usr, usr-verity, var"
        );
    }

    #[test]
    fn a_slot_b_that_holds_something_fails() {
        let mut layout = adr_layout();
        layout[3].1 = "wrenway_0.0.9";

        assert!(check(&read(&disk(&layout)).unwrap()).unwrap_err().starts_with("slot B is labelled"));
    }

    #[test]
    fn a_slot_b_smaller_than_slot_a_fails() {
        let mut layout = adr_layout();
        layout[3].2 = 1024 * MIB;

        assert!(check(&read(&disk(&layout)).unwrap()).unwrap_err().starts_with("slot B ("));
    }
}
