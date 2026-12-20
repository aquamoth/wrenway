//! The box's disks, for an install: what `lsblk --json` lists, read into the contract's [`Disk`]s
//! (pure). An edge runs `lsblk` and reads the rest ([`LSBLK`], [`bus_position`], [`loader_partition`]).
//!
//! - **Which disks:** every whole disk that is writable: not a partition, not a loop device or
//!   `zram`, not read-only. The disk the box runs from is listed even so: a live box makes its stick
//!   read-only.
//! - **The disk the box runs from** (`boot`): the one holding the file system mounted on `/usr`
//!   (behind its verity device, found through sysfs, [`usr_disk`]: `lsblk` lists no device-mapper
//!   device the image's udev doesn't know), and the one holding the EFI system partition the firmware booted
//!   from (`LoaderDevicePartUUID`). On the install stick, both are the stick.
//! - **When no disk holds `/usr`**, as in a container, it lists none: it never guesses which disk it
//!   runs from, as systemd's own installer refuses to.
//!
//! Whether an install may use a disk is the contract's one rule ([`Disk::can_take_an_install`]).

use std::path::Path;

use serde::Deserialize;
use wrenway_hal::{Disk, Transport};

/// `lsblk`'s arguments: every block device as a tree, sizes in bytes, the columns read here.
pub const LSBLK: [&str; 5] = [
    "--json",
    "--bytes",
    "--tree",
    "-o",
    "NAME,PATH,TYPE,SIZE,MODEL,SERIAL,TRAN,RM,RO,MAJ:MIN,PARTUUID,PARTTYPE,PARTLABEL,MOUNTPOINTS",
];

/// What `lsblk --json` prints.
#[derive(Debug, Deserialize)]
pub struct Listing {
    pub blockdevices: Vec<Device>,
}

/// One block device in the listing, with the devices on it (its partitions, and what is mapped
/// over them).
#[derive(Debug, Clone, Deserialize)]
pub struct Device {
    pub name: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default, deserialize_with = "number")]
    pub size: u64,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub tran: Option<String>,
    #[serde(default, deserialize_with = "flag")]
    pub rm: bool,
    #[serde(default, deserialize_with = "flag")]
    pub ro: bool,
    #[serde(rename = "maj:min", default)]
    pub maj_min: Option<String>,
    #[serde(default)]
    pub partuuid: Option<String>,
    #[serde(default)]
    pub parttype: Option<String>,
    #[serde(default)]
    pub partlabel: Option<String>,
    #[serde(default)]
    pub mountpoints: Vec<Option<String>>,
    #[serde(default)]
    pub children: Vec<Device>,
}

/// The partition type of an EFI system partition.
pub const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";

impl Device {
    // Match the installer’s six partitions, including the two x86 /usr + verity
    // pairs. The installer checks the actual GPT and kernel entries again.
    fn installed(&self) -> bool {
        const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
        const VERITY: &str = "77ff5f63-e7b6-4633-acf4-1565b864c0e6";
        const VAR: &str = "4d21b016-b534-45c2-a9fb-5c16e091fd2d";
        let parts = &self.children;
        parts.len() == 6
            && parts[5].partlabel.as_deref() == Some("wrenway-var")
            && parts.iter().zip([ESP_TYPE, USR, VERITY, USR, VERITY, VAR]).all(|(p, kind)| {
                p.parttype.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(kind))
                    && p.mountpoints.iter().all(Option::is_none)
                    && p.children.is_empty()
            })
    }

    fn holds_partition(&self, partuuid: &str) -> bool {
        self.children.iter().any(|p| p.partuuid.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(partuuid)))
    }

    /// Its EFI system partition's device path.
    pub fn esp(&self) -> Option<String> {
        self.children
            .iter()
            .find(|p| p.parttype.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(ESP_TYPE)))
            .and_then(|p| p.path.clone().or_else(|| Some(format!("/dev/{}", p.name))))
    }
}

/// The whole, writable disks in `listing`, as the contract lists them, or none when no disk holds
/// `/usr`: `usr` names the disk that does ([`usr_disk`]), which is listed even when read-only. `loader` is the partition UUID of the EFI system partition the firmware booted from
/// (`LoaderDevicePartUUID`), if known; `bus_position` gives a disk's place on the board by its
/// `maj:min`.
pub fn listed(
    listing: &Listing,
    usr: Option<&str>,
    loader: Option<&str>,
    bus_position: impl Fn(&str) -> Option<String>,
) -> Vec<Disk> {
    let Some(usr) = usr else { return vec![] };
    let holds_usr = |d: &Device| d.name == usr;
    let disks: Vec<&Device> = listing
        .blockdevices
        .iter()
        .filter(|d| d.kind.as_deref() == Some("disk") && (!d.ro || holds_usr(d)) && !d.name.starts_with("zram"))
        .collect();
    disks
        .into_iter()
        .map(|d| {
            let boot = holds_usr(d) || loader.is_some_and(|uuid| d.holds_partition(uuid));
            Disk {
                id: d.name.clone(),
                model: d.model.clone().unwrap_or_default().trim().to_owned(),
                size_bytes: d.size,
                serial: d.serial.clone().unwrap_or_default().trim().to_owned(),
                transport: transport(d.tran.as_deref()),
                bus_position: d.maj_min.as_deref().and_then(&bus_position).unwrap_or_default(),
                device_path: d.path.clone().unwrap_or_else(|| format!("/dev/{}", d.name)),
                removable: d.rm,
                has_partitions: !d.children.is_empty(),
                upgradeable: !boot && d.installed(),
                boot,
            }
        })
        .collect()
}

/// How a disk is attached, from `lsblk`'s `TRAN`: `nvme`, `sata` or `ata`, `scsi` or `sas`, `usb`, `mmc`,
/// `virtio`, or another.
pub fn transport(tran: Option<&str>) -> Transport {
    match tran.unwrap_or_default() {
        "nvme" => Transport::Nvme,
        "sata" | "ata" => Transport::Sata,
        "scsi" | "sas" => Transport::Scsi,
        "usb" => Transport::Usb,
        "mmc" => Transport::Mmc,
        "virtio" => Transport::Virtio,
        _ => Transport::Other,
    }
}

/// The disk `/usr` is on, by its kernel name, through sysfs (`sys`, normally `/sys`), as the image's
/// `wrenway-var-generator` finds it: the block device `/usr` is mounted from (`usr`, its major and
/// minor), the first device behind it (dm-verity has the data and the hashes, partitions of one
/// disk), and that partition's disk. `None` when `/usr` is on no disk, as in a container.
pub fn usr_disk(sys: &Path, usr: (u32, u32)) -> Option<String> {
    let mut device = sys.join(format!("dev/block/{}:{}", usr.0, usr.1)).canonicalize().ok()?;
    if let Some(slave) = std::fs::read_dir(device.join("slaves")).ok().and_then(|mut s| s.next()).and_then(Result::ok) {
        device = slave.path().canonicalize().ok()?;
    }
    if !device.join("partition").exists() {
        return None;
    }
    Some(device.parent()?.file_name()?.to_string_lossy().into_owned())
}

/// Reads a disk's place on the board from udev's record of it (`/run/udev/data/b<maj:min>`): its
/// `ID_PATH`, such as `pci-0000:01:00.0-nvme-1`.
pub fn bus_position(udev_record: &str) -> Option<String> {
    udev_record.lines().find_map(|line| line.strip_prefix("E:ID_PATH=")).map(str::to_owned)
}

/// Where udev keeps its record of the block device `maj:min`.
pub fn udev_record(maj_min: &str) -> String {
    format!("/run/udev/data/b{maj_min}")
}

/// systemd-boot's variable naming the EFI system partition it was started from, in efivarfs.
pub const LOADER_DEVICE_PART_UUID: &str =
    "/sys/firmware/efi/efivars/LoaderDevicePartUUID-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";

/// The partition UUID in the variable's contents: 4 bytes of attributes, then UTF-16LE text,
/// upper case, ending in a NUL.
pub fn loader_partition(variable: &[u8]) -> Option<String> {
    let text = variable.get(4..)?;
    let units: Vec<u16> =
        text.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|u| *u != 0).collect();
    let uuid = String::from_utf16(&units).ok()?.trim().to_ascii_lowercase();
    (!uuid.is_empty()).then_some(uuid)
}

fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    // lsblk 2.38 and later print true and false; older ones "0" and "1".
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Bool(b) => b,
        serde_json::Value::String(s) => s == "1",
        serde_json::Value::Number(n) => n.as_u64() == Some(1),
        _ => false,
    })
}

fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Number(n) => n.as_u64().unwrap_or(0),
        serde_json::Value::String(s) => s.parse().unwrap_or(0),
        _ => 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box running live from its stick (`sda`, on USB), as lsblk lists it: slot A's two partitions
    /// mapped into the verity device mounted on /usr, its ESP mounted read-only on /boot; an internal
    /// NVMe disk holding another system; a small eMMC; a read-only disk; and zram.
    const LIVE: &str = r#"{
       "blockdevices": [
          {"name": "sda", "path": "/dev/sda", "type": "disk", "size": 1000000000, "model": "Example Stick", "serial": "STICK1",
           "tran": "usb", "rm": true, "ro": true, "maj:min": "8:0", "partuuid": null, "parttype": null, "mountpoints": [null],
           "children": [
              {"name": "sda1", "path": "/dev/sda1", "type": "part", "size": 104857600, "model": null, "serial": null, "tran": null,
               "rm": true, "ro": false, "maj:min": "8:1", "partuuid": "11111111-2222-3333-4444-555555555555",
               "parttype": "c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "mountpoints": ["/boot"]},
              {"name": "sda2", "path": "/dev/sda2", "type": "part", "size": 233832448, "model": null, "serial": null, "tran": null,
               "rm": true, "ro": false, "maj:min": "8:2", "partuuid": "aaaaaaaa-0000-0000-0000-000000000001", "parttype": null,
               "mountpoints": [null],
               "children": [
                  {"name": "usr", "path": "/dev/mapper/usr", "type": "crypt", "size": 233832448, "model": null, "serial": null,
                   "tran": null, "rm": false, "ro": true, "maj:min": "253:0", "partuuid": null, "parttype": null,
                   "mountpoints": ["/usr"]}
               ]}
           ]},
          {"name": "nvme0n1", "path": "/dev/nvme0n1", "type": "disk", "size": 500107862016, "model": "Example NVMe 500GB  ",
           "serial": "  EXN123", "tran": "nvme", "rm": false, "ro": false, "maj:min": "259:0", "partuuid": null, "parttype": null,
           "mountpoints": [null],
           "children": [
              {"name": "nvme0n1p1", "path": "/dev/nvme0n1p1", "type": "part", "size": 500000000000, "rm": false, "ro": false,
               "maj:min": "259:1", "mountpoints": [null]}
           ]},
          {"name": "mmcblk0", "path": "/dev/mmcblk0", "type": "disk", "size": 7818182656, "model": null, "serial": "0x1234",
           "tran": "mmc", "rm": false, "ro": false, "maj:min": "179:0", "mountpoints": [null]},
          {"name": "sr0", "path": "/dev/sr0", "type": "rom", "size": 1073741312, "rm": true, "ro": true, "maj:min": "11:0", "mountpoints": [null]},
          {"name": "sdb", "path": "/dev/sdb", "type": "disk", "size": 64000000000, "rm": false, "ro": "1", "maj:min": "8:16", "mountpoints": [null]},
          {"name": "zram0", "path": "/dev/zram0", "type": "disk", "size": 4294967296, "rm": false, "ro": false, "maj:min": "252:0", "mountpoints": ["[SWAP]"]},
          {"name": "loop0", "path": "/dev/loop0", "type": "loop", "size": 4096, "rm": false, "ro": true, "maj:min": "7:0", "mountpoints": ["/x"]}
       ]
    }"#;

    fn listing(text: &str) -> Listing {
        serde_json::from_str(text).unwrap()
    }

    fn position(maj_min: &str) -> Option<String> {
        match maj_min {
            "259:0" => Some("pci-0000:01:00.0-nvme-1".into()),
            "8:0" => Some("pci-0000:00:14.0-usb-0:1:1.0-scsi-0:0:0:0".into()),
            _ => None,
        }
    }

    #[test]
    fn every_whole_writable_disk_is_listed_with_its_facts_and_the_stick_as_the_boot_disk() {
        let disks = listed(&listing(LIVE), Some("sda"), None, position);

        let ids: Vec<&str> = disks.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["sda", "nvme0n1", "mmcblk0"], "no CD, no read-only disk, no zram, no loop device");
        assert_eq!(
            disks[1],
            Disk {
                id: "nvme0n1".into(),
                model: "Example NVMe 500GB".into(),
                size_bytes: 500_107_862_016,
                serial: "EXN123".into(),
                transport: Transport::Nvme,
                bus_position: "pci-0000:01:00.0-nvme-1".into(),
                device_path: "/dev/nvme0n1".into(),
                removable: false,
                upgradeable: false,
                has_partitions: true,
                boot: false,
            }
        );
        assert!(disks[0].boot, "/usr is on the stick, which a live box made read-only");
        assert!(disks[0].removable && disks[0].transport == Transport::Usb);
        let offered: Vec<&str> = disks.iter().filter(|d| d.can_take_an_install()).map(|d| d.id.as_str()).collect();
        assert_eq!(offered, ["nvme0n1"], "not the stick, not the small eMMC");
    }

    #[test]
    fn the_disk_of_the_esp_the_firmware_booted_from_is_a_boot_disk_too() {
        let mut box_ = listing(LIVE);
        // The ESP it booted from is on the NVMe disk, though /usr is on the stick.
        box_.blockdevices[1].children[0].partuuid = Some("99999999-8888-7777-6666-555555555555".into());

        let disks = listed(&box_, Some("sda"), Some("99999999-8888-7777-6666-555555555555"), position);

        assert!(disks.iter().find(|d| d.id == "nvme0n1").unwrap().boot);
    }

    #[test]
    fn with_usr_on_no_disk_none_is_listed() {
        assert_eq!(listed(&listing(LIVE), None, None, position), vec![]);
    }

    #[cfg(unix)]
    #[test]
    fn the_usr_disk_is_found_through_sysfs_behind_dm_verity() {
        use std::os::unix::fs::symlink;
        let sys = tempfile::tempdir().unwrap();
        let at = |p: &str| sys.path().join(p);
        std::fs::create_dir_all(at("devices/pci0000:00/usb/block/sda/sda2")).unwrap();
        std::fs::write(at("devices/pci0000:00/usb/block/sda/sda2/partition"), "2").unwrap();
        std::fs::create_dir_all(at("devices/virtual/block/dm-0/slaves")).unwrap();
        symlink("../../../../pci0000:00/usb/block/sda/sda2", at("devices/virtual/block/dm-0/slaves/sda2")).unwrap();
        std::fs::create_dir_all(at("devices/pci0000:00/nvme/block/nvme0n1/nvme0n1p1")).unwrap();
        std::fs::write(at("devices/pci0000:00/nvme/block/nvme0n1/nvme0n1p1/partition"), "1").unwrap();
        std::fs::create_dir_all(at("dev/block")).unwrap();
        symlink("../../devices/virtual/block/dm-0", at("dev/block/254:0")).unwrap();
        symlink("../../devices/pci0000:00/nvme/block/nvme0n1/nvme0n1p1", at("dev/block/259:1")).unwrap();

        assert_eq!(usr_disk(sys.path(), (254, 0)).as_deref(), Some("sda"), "behind the verity device");
        assert_eq!(usr_disk(sys.path(), (259, 1)).as_deref(), Some("nvme0n1"), "straight on a partition");
        assert_eq!(usr_disk(sys.path(), (0, 42)), None, "an overlay, as in a container");
    }

    #[test]
    fn an_install_finds_the_esp_it_made() {
        let installed = listing(LIVE);

        assert_eq!(installed.blockdevices[0].esp().as_deref(), Some("/dev/sda1"));
        assert_eq!(installed.blockdevices[1].esp(), None);
    }

    #[test]
    fn the_transport_is_lsblks_with_older_names_folded_in() {
        assert_eq!(transport(Some("ata")), Transport::Sata);
        assert_eq!(transport(Some("sas")), Transport::Scsi);
        assert_eq!(transport(Some("usb")), Transport::Usb);
        assert_eq!(transport(Some("iscsi")), Transport::Other);
        assert_eq!(transport(None), Transport::Other, "lsblk can't tell");
    }

    #[test]
    fn the_bus_position_is_udevs_id_path() {
        let record = "S:disk/by-id/nvme-Example\nE:ID_MODEL=Example\nE:ID_PATH=pci-0000:01:00.0-nvme-1\nE:ID_PATH_TAG=pci-0000_01_00_0-nvme-1\n";

        assert_eq!(bus_position(record).as_deref(), Some("pci-0000:01:00.0-nvme-1"));
        assert_eq!(bus_position("E:ID_MODEL=x\n"), None);
        assert_eq!(udev_record("259:0"), "/run/udev/data/b259:0");
    }

    #[test]
    fn the_loader_partition_is_read_from_its_efi_variable() {
        let mut variable = vec![6, 0, 0, 0];
        for unit in "11111111-2222-3333-4444-55555555AAAA\0".encode_utf16() {
            variable.extend(unit.to_le_bytes());
        }

        assert_eq!(loader_partition(&variable).as_deref(), Some("11111111-2222-3333-4444-55555555aaaa"));
        assert_eq!(loader_partition(&[6, 0, 0, 0]), None);
    }
}
