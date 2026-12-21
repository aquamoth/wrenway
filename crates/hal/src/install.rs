//! Installing onto the box's disk, from the install stick: the disks an install may use, and how far
//! an install has come. See "Install on this box" in `docs/design/hal.md`.

use serde::{Deserialize, Serialize};

/// The smallest disk an install may use: 8 GB, as printed on disks. The layout itself (ADR 0001: an
/// EFI system partition, slots A and B, `/var`) needs about 5.2 GiB; the rest is room for `/var`.
pub const SMALLEST_DISK_BYTES: u64 = 8_000_000_000;

/// A disk of the box, as the HAL lists it for an install: the facts it is named by, and those that
/// say whether an install may use it ([`Disk::can_take_an_install`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Disk {
    // Which disk it is, for as long as the HAL runs, as `Install` takes it: the kernel's name for it,
    // such as `nvme0n1`.
    pub id: String,
    // Its model, as the disk reports it; empty when it reports none.
    #[serde(default)]
    pub model: String,
    // Its size, in bytes.
    pub size_bytes: u64,
    // Its serial number; empty when it reports none.
    #[serde(default)]
    pub serial: String,
    // How it is attached; `other` when the OS can't tell, or names a way this contract doesn't.
    #[serde(default)]
    pub transport: Transport,
    // Where it is on the board: the path of buses to it, such as `pci-0000:01:00.0-nvme-1`. Two
    // disks sort by it in the order of their places on the board.
    #[serde(default)]
    pub bus_position: String,
    // Its device's path, such as `/dev/nvme0n1`.
    #[serde(default)]
    pub device_path: String,
    // Whether it says it is removable, as a card in a reader is.
    #[serde(default)]
    pub removable: bool,
    // Whether it holds partitions now, which an install erases.
    #[serde(default)]
    pub has_partitions: bool,
    // The disk has the installed Wrenway layout. Rechecked before any upgrade writes.
    #[serde(default)]
    pub upgradeable: bool,
    // Whether the box runs from it: its `/usr`, or the EFI system partition it booted from, is on
    // it. The install stick, while the box runs live.
    #[serde(default)]
    pub boot: bool,
}

/// How a disk is attached to the box.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum Transport {
    // NVMe, on PCI Express.
    Nvme,
    // SATA, or older ATA.
    Sata,
    // SCSI or SAS.
    Scsi,
    // USB: never offered for an install.
    Usb,
    // An SD card or eMMC.
    Mmc,
    // A virtual machine's disk.
    Virtio,
    // Any other way, or one the OS can't tell.
    #[default]
    #[serde(other)]
    Other,
}

impl Disk {
    /// Whether an install may use it: never the disk the box runs from, nor a USB disk or one that
    /// says it is removable, nor one smaller than [`SMALLEST_DISK_BYTES`]. The core offers only
    /// these, and a HAL installs onto no other.
    pub fn can_take_an_install(&self) -> bool {
        !self.boot && !self.removable && self.transport != Transport::Usb && self.size_bytes >= SMALLEST_DISK_BYTES
    }
}

/// How far an install has come, in order. Once the media are out, the box restarts from its disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum InstallPhase {
    // The disk is being erased and laid out afresh.
    Erasing,
    // The system is being copied onto it.
    Copying,
    // The carried setup is put on it, and it is registered in the firmware's boot menu.
    Finishing,
    // The disk is ready: the box restarts from it once the install media (the stick) are out.
    RemoveMedia,
}

/// One step of an install's progress, as `Install` streams it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct InstallProgress {
    // The phase the install has reached.
    pub phase: InstallPhase,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk() -> Disk {
        Disk {
            id: "nvme0n1".into(),
            model: "Example NVMe".into(),
            size_bytes: 500_107_862_016,
            serial: "EX123".into(),
            transport: Transport::Nvme,
            bus_position: "pci-0000:01:00.0-nvme-1".into(),
            device_path: "/dev/nvme0n1".into(),
            removable: false,
            upgradeable: false,
            has_partitions: false,
            boot: false,
        }
    }

    #[test]
    fn an_internal_disk_big_enough_takes_an_install() {
        assert!(disk().can_take_an_install());
        assert!(Disk { size_bytes: SMALLEST_DISK_BYTES, ..disk() }.can_take_an_install());
        assert!(Disk { has_partitions: true, ..disk() }.can_take_an_install(), "it is erased whole");
    }

    #[test]
    fn the_disk_the_box_runs_from_a_usb_or_removable_disk_and_a_small_one_never_do() {
        assert!(!Disk { boot: true, ..disk() }.can_take_an_install());
        assert!(!Disk { transport: Transport::Usb, ..disk() }.can_take_an_install());
        assert!(!Disk { removable: true, ..disk() }.can_take_an_install());
        assert!(!Disk { size_bytes: SMALLEST_DISK_BYTES - 1, ..disk() }.can_take_an_install());
    }

    #[test]
    fn a_transport_reads_in_snake_case_and_one_this_contract_doesnt_name_as_other() {
        assert_eq!(serde_json::to_value(Transport::Nvme).unwrap(), "nvme");
        assert_eq!(serde_json::from_value::<Transport>(serde_json::json!("usb")).unwrap(), Transport::Usb);
        assert_eq!(serde_json::from_value::<Transport>(serde_json::json!("fc")).unwrap(), Transport::Other);
    }

    #[test]
    fn the_phases_read_in_snake_case_on_the_wire() {
        let progress = InstallProgress { phase: InstallPhase::RemoveMedia };
        assert_eq!(serde_json::to_value(progress).unwrap(), serde_json::json!({ "phase": "remove_media" }));
    }
}
