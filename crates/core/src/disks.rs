//! Naming the disks an install may use, as people tell them apart (see "Install on this box" in
//! `docs/design/first-boot.md`): by the model and the size printed on each.
//!
//! - **A name** is the model and the size, in decimal GB or TB as disks are sold: "Example NVMe 500
//!   GB". A disk that reports no model is named by how it is attached: "NVMe disk 500 GB".
//! - **Two identical disks** (the same name) get "first slot", "second slot", … in the order of their
//!   places on the board ([`wrenway_hal::Disk::bus_position`]). No other disk gets a slot.
//! - **The technical line** (the device's path, the bus position and the serial) is kept apart, for a
//!   tooltip or a long press.
//! - **Only a disk that can take an install is named** ([`wrenway_hal::Disk::can_take_an_install`]):
//!   never the disk the box runs from (the install stick), a USB or removable disk, nor one too small.

use std::cmp::Ordering;

use wrenway_hal::{Disk, Transport};

use crate::resources::InstallDisk;

/// The disks an install may use, each named, in the order of their places on the board.
pub fn offered(disks: &[Disk]) -> Vec<InstallDisk> {
    let mut offered: Vec<&Disk> = disks.iter().filter(|disk| disk.can_take_an_install()).collect();
    offered.sort_by(|a, b| board_order(&a.bus_position, &b.bus_position).then_with(|| a.id.cmp(&b.id)));
    let names: Vec<String> = offered.iter().map(|disk| plain_name(disk)).collect();
    offered
        .iter()
        .enumerate()
        .map(|(i, disk)| {
            let twins = names.iter().filter(|name| **name == names[i]).count();
            let name = if twins > 1 {
                let place = names[..i].iter().filter(|name| **name == names[i]).count();
                format!("{}, {} slot", names[i], ordinal(place))
            } else {
                names[i].clone()
            };
            InstallDisk { upgradeable: disk.upgradeable, id: disk.id.clone(), name, technical: technical(disk) }
        })
        .collect()
}

/// The model and the size, or how it is attached and the size when it reports no model.
fn plain_name(disk: &Disk) -> String {
    let model = disk.model.trim();
    let what = if model.is_empty() { attached(disk.transport) } else { model };
    format!("{what} {}", size(disk.size_bytes))
}

/// What a disk with no model is called, by how it is attached.
fn attached(transport: Transport) -> &'static str {
    match transport {
        Transport::Nvme => "NVMe disk",
        Transport::Sata => "SATA disk",
        Transport::Mmc => "eMMC disk",
        Transport::Virtio => "Virtual disk",
        Transport::Scsi => "SCSI disk",
        Transport::Usb | Transport::Other => "Disk",
    }
}

/// A size as disks are sold: decimal gigabytes, rounded, or terabytes from 1000 GB, to a tenth.
fn size(bytes: u64) -> String {
    let gb = bytes as f64 / 1e9;
    if gb.round() < 1000.0 {
        return format!("{} GB", gb.round() as u64);
    }
    let tb = (bytes as f64 / 1e11).round() / 10.0;
    if tb.fract() == 0.0 { format!("{} TB", tb as u64) } else { format!("{tb:.1} TB") }
}

/// The technical line: the device's path, the bus position and the serial, those it has.
fn technical(disk: &Disk) -> String {
    let serial = (!disk.serial.trim().is_empty()).then(|| format!("serial {}", disk.serial.trim()));
    [Some(disk.device_path.clone()), Some(disk.bus_position.clone()), serial]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

fn ordinal(place: usize) -> &'static str {
    ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth"].get(place).copied().unwrap_or("next")
}

/// Bus positions in the order of the places on the board: as text, but with each run of digits
/// compared as a number, so `ata-2` comes before `ata-10`.
fn board_order(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.as_bytes(), b.as_bytes());
    loop {
        match (a.first(), b.first()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x_len, y_len) = (digits(a), digits(b));
                let (x, y) = (trim_zeros(&a[..x_len]), trim_zeros(&b[..y_len]));
                let order = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (&a[x_len..], &b[y_len..]);
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(y);
                }
                (a, b) = (&a[1..], &b[1..]);
            }
        }
    }
}

fn digits(s: &[u8]) -> usize {
    s.iter().take_while(|c| c.is_ascii_digit()).count()
}

fn trim_zeros(s: &[u8]) -> &[u8] {
    let zeros = s.iter().take_while(|c| **c == b'0').count();
    &s[zeros.min(s.len().saturating_sub(1))..]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk(id: &str, model: &str, size_bytes: u64, bus_position: &str) -> Disk {
        Disk {
            id: id.into(),
            model: model.into(),
            size_bytes,
            serial: format!("SN-{id}"),
            transport: Transport::Nvme,
            bus_position: bus_position.into(),
            device_path: format!("/dev/{id}"),
            removable: false,
            upgradeable: false,
            has_partitions: false,
            boot: false,
        }
    }

    fn names(disks: &[Disk]) -> Vec<String> {
        offered(disks).into_iter().map(|d| d.name).collect()
    }

    /// The install stick the box runs from, on USB.
    fn stick() -> Disk {
        Disk {
            transport: Transport::Usb,
            boot: true,
            removable: true,
            ..disk("sda", "Example Stick", 1_000_000_000, "pci-0000:00:14.0-usb-0:1:1.0-scsi-0:0:0:0")
        }
    }

    #[test]
    fn one_disk_is_named_by_its_model_and_its_size_as_printed_on_it_with_the_technical_line_apart() {
        let offered = offered(&[disk("nvme0n1", "Example NVMe", 500_107_862_016, "pci-0000:01:00.0-nvme-1")]);

        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].id, "nvme0n1");
        assert_eq!(offered[0].name, "Example NVMe 500 GB");
        assert_eq!(offered[0].technical, "/dev/nvme0n1 · pci-0000:01:00.0-nvme-1 · serial SN-nvme0n1");
    }

    #[test]
    fn sizes_read_as_disks_are_sold() {
        let named = |bytes| names(&[disk("vda", "Example", bytes, "")]);
        assert_eq!(named(256_060_514_304), ["Example 256 GB"]);
        assert_eq!(named(34_359_738_368), ["Example 34 GB"], "the lab's 32 GiB disk");
        assert_eq!(named(1_000_204_886_016), ["Example 1 TB"]);
        assert_eq!(named(2_000_398_934_016), ["Example 2 TB"]);
        assert_eq!(named(1_500_301_910_016), ["Example 1.5 TB"]);
        assert_eq!(named(999_653_638_144), ["Example 1 TB"], "999.7 GB reads as the terabyte it was sold as");
    }

    #[test]
    fn several_disks_are_listed_the_same_way_in_the_order_of_their_places_on_the_board() {
        let disks = [
            disk("sdb", "Example SATA", 1_000_204_886_016, "pci-0000:00:17.0-ata-2"),
            disk("nvme0n1", "Example NVMe", 500_107_862_016, "pci-0000:01:00.0-nvme-1"),
        ];

        assert_eq!(names(&disks), ["Example SATA 1 TB", "Example NVMe 500 GB"]);
    }

    #[test]
    fn two_identical_disks_are_told_apart_by_their_slot_on_the_board_and_no_other_disk_gets_one() {
        let disks = [
            disk("sdc", "Example SATA", 500_107_862_016, "pci-0000:00:17.0-ata-10"),
            disk("nvme0n1", "Example NVMe", 500_107_862_016, "pci-0000:01:00.0-nvme-1"),
            disk("sdb", "Example SATA", 500_107_862_016, "pci-0000:00:17.0-ata-2"),
        ];

        assert_eq!(
            names(&disks),
            ["Example SATA 500 GB, first slot", "Example SATA 500 GB, second slot", "Example NVMe 500 GB"],
            "ata-2 is before ata-10 on the board"
        );
    }

    #[test]
    fn the_same_model_in_another_size_is_no_twin() {
        let disks = [
            disk("sda", "Example SATA", 500_107_862_016, "pci-0000:00:17.0-ata-1"),
            disk("sdb", "Example SATA", 1_000_204_886_016, "pci-0000:00:17.0-ata-2"),
        ];

        assert_eq!(names(&disks), ["Example SATA 500 GB", "Example SATA 1 TB"]);
    }

    #[test]
    fn a_disk_with_no_model_is_named_by_how_it_is_attached() {
        let nvme = disk("nvme0n1", "  ", 500_107_862_016, "");
        let virtio = Disk { transport: Transport::Virtio, ..disk("vda", "", 34_359_738_368, "pci-0000:00:04.0") };
        let unknown =
            Disk { transport: Transport::Other, serial: String::new(), ..disk("sdx", "", 64_000_000_000, "") };

        assert_eq!(names(&[nvme, virtio.clone()]), ["NVMe disk 500 GB", "Virtual disk 34 GB"]);
        assert_eq!(offered(&[unknown])[0].name, "Disk 64 GB");
        assert_eq!(offered(&[unknown_with_nothing()])[0].technical, "/dev/sdy", "only the parts it has");
    }

    fn unknown_with_nothing() -> Disk {
        Disk { serial: String::new(), ..disk("sdy", "", 64_000_000_000, "") }
    }

    #[test]
    fn the_stick_the_box_runs_from_is_never_offered() {
        let internal = disk("nvme0n1", "Example NVMe", 500_107_862_016, "pci-0000:01:00.0-nvme-1");

        assert_eq!(names(&[stick(), internal]), ["Example NVMe 500 GB"]);
        assert_eq!(
            names(&[Disk { transport: Transport::Nvme, removable: false, ..stick() }]),
            Vec::<String>::new(),
            "booted from, whatever the bus"
        );
    }

    #[test]
    fn a_usb_disk_or_a_removable_one_is_never_offered_however_big() {
        let usb = Disk { transport: Transport::Usb, ..disk("sdb", "Example Portable", 2_000_398_934_016, "") };
        let card = Disk { transport: Transport::Mmc, removable: true, ..disk("mmcblk1", "SD64G", 64_000_000_000, "") };

        assert_eq!(names(&[usb, card]), Vec::<String>::new());
    }

    #[test]
    fn a_disk_too_small_for_the_layout_is_never_offered() {
        let small = disk("mmcblk0", "Example eMMC", 7_818_182_656, "platform-emmc");
        let enough = disk("nvme0n1", "Example NVMe", 8_000_000_000, "pci-0000:01:00.0-nvme-1");

        assert_eq!(names(&[small, enough]), ["Example NVMe 8 GB"]);
    }

    #[test]
    fn no_disk_that_can_take_an_install_names_none() {
        assert_eq!(names(&[stick()]), Vec::<String>::new());
        assert_eq!(names(&[]), Vec::<String>::new());
    }
}
