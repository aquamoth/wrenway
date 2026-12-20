//! The box's two slots and its upgrades, as the upgrade program (`wrenway-upgrade`, `src/bin/`) and
//! the HAL agree on them, and their decisions (pure). See `docs/design/upgrades.md`.
//!
//! - **The disk's layout** ([`Layout`]): the first platform's installed disk (ADR 0001), or a
//!   Raspberry Pi's card, whose slots each have a boot partition of their own, picked by
//!   `autoboot.txt` on a selector partition. A slot is found by its partitions' positions.
//! - **The upgrade record** ([`Record`], at [`RECORD`]): what both slots share about upgrades, on
//!   `/var` outside either slot's state, since a fallback brings back the old slot's whole store:
//!   the trial under way, the slot being written, the slot the box fell back from or the owner went
//!   back from, and the versions withheld. [`Record::reconciled`] brings it up to date at each boot
//!   from how the box booted ([`Booted`]).
//! - **The selector** ([`selector`]): `autoboot.txt`, which names the boot partition the Pi's
//!   firmware starts, and the one it tries once; a commit swaps them, in place ([`fat_file`]).
//!
//! The HAL reads what the program leaves in [`SLOTS`] and [`FILES`]; it writes the program's request
//! ([`Request`], at [`REQUEST`]) and starts its unit ([`UNIT`]) through PID 1, as it starts the
//! install's.

use serde::{Deserialize, Serialize};
use wrenway_hal::{OtherSlot, OtherState, UpgradeFile};

use crate::upgrade::{self, Partition};

/// The upgrade record, on `/var`, outside both slots' state.
pub const RECORD: &str = "/var/lib/wrenway-upgrade/record.json";
/// What the upgrade program leaves for the HAL.
pub const RUN: &str = "/run/wrenway-upgrade";
/// The slots as the program last read them ([`Slots`]).
pub const SLOTS: &str = "/run/wrenway-upgrade/slots.json";
/// The upgrade files on the USB sticks, as the program last scanned them.
pub const FILES: &str = "/run/wrenway-upgrade/files.json";
/// The HAL's request to the program.
pub const REQUEST: &str = "/run/wrenway-hal/upgrade.json";
/// The unit that writes an upgrade, or goes back, as the HAL asks.
pub const UNIT: &str = "wrenway-upgrade.service";
/// The unit that scans the USB sticks for upgrade files.
pub const SCAN_UNIT: &str = "wrenway-upgrade-scan.service";
/// The public keys the box takes upgrade files from, one per file, as hex.
pub const KEYS: &str = "/usr/lib/wrenway/upgrade-keys";
/// The image's `autoboot.txt`, as the selector holds it when the box was flashed.
pub const SELECTOR_TEMPLATE: &str = "/usr/lib/wrenway/selector/autoboot.txt";

/// One of the two slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub fn other(self) -> Slot {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }

    fn index(self) -> usize {
        match self {
            Slot::A => 0,
            Slot::B => 1,
        }
    }
}

/// Why a slot is on trial: an upgrade written into it, or going back to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Upgrade,
    Back,
}

/// The trial under way: the slot the box restarts into, why, and the version it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trial {
    pub slot: Slot,
    pub kind: Kind,
    pub version: String,
}

/// The upgrade record ([`RECORD`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The trial under way, from the moment the box is told to restart into it until it is kept or
    /// fell back.
    #[serde(default)]
    pub trial: Option<Trial>,
    /// The slot being written: half written, it holds nothing, until its trial is recorded.
    #[serde(default)]
    pub writing: Option<Slot>,
    /// The slot whose version didn't pass its trial.
    #[serde(default)]
    pub failed: Option<Slot>,
    /// The slot whose version the owner went back from.
    #[serde(default)]
    pub left: Option<Slot>,
    /// The versions the box fell back from or the owner went back from.
    #[serde(default)]
    pub withheld: Vec<String>,
}

/// How the box booted: from which slot, and whether on trial (the boot loader's one try).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Booted {
    pub slot: Slot,
    pub trial: bool,
}

impl Record {
    /// The record brought up to date at a boot: a trial whose slot booted, not on trial, was kept
    /// (its commit came before the record caught up); a trial whose slot didn't boot fell back, so
    /// that slot failed and an upgrade's version is withheld. A trial whose slot booted on trial is
    /// still under way.
    pub fn reconciled(mut self, booted: Booted) -> Record {
        let Some(trial) = self.trial.clone() else {
            return self;
        };
        if trial.slot == booted.slot {
            if !booted.trial {
                self.kept();
            }
            return self;
        }
        self.trial = None;
        self.failed = Some(trial.slot);
        if self.left == Some(booted.slot) {
            self.left = None;
        }
        if trial.kind == Kind::Upgrade {
            self.withhold(&trial.version);
        }
        self
    }

    /// The trial passed: its slot is the box's from now on. Going back leaves the other slot's
    /// version left; an upgrade leaves it previous.
    pub fn kept(&mut self) {
        let Some(trial) = self.trial.take() else {
            return;
        };
        self.failed = None;
        self.left = match trial.kind {
            Kind::Upgrade => None,
            Kind::Back => Some(trial.slot.other()),
        };
    }

    /// Writing `slot` begins: whatever it held is gone.
    pub fn writing(&mut self, slot: Slot) {
        self.writing = Some(slot);
        self.trial = None;
        if self.failed == Some(slot) {
            self.failed = None;
        }
        if self.left == Some(slot) {
            self.left = None;
        }
    }

    /// `slot` is written whole with `version`: the box restarts into it on trial.
    pub fn written(&mut self, slot: Slot, version: &str) {
        self.writing = None;
        self.trial = Some(Trial { slot, kind: Kind::Upgrade, version: version.to_owned() });
    }

    /// Going back to `slot`, which holds `version`, from `leaving`, which is withheld at once.
    pub fn going_back(&mut self, slot: Slot, version: &str, leaving: &str) {
        self.trial = Some(Trial { slot, kind: Kind::Back, version: version.to_owned() });
        self.withhold(leaving);
    }

    fn withhold(&mut self, version: &str) {
        if !version.is_empty() && !self.withheld.iter().any(|v| v == version) {
            self.withheld.push(version.to_owned());
        }
    }

    /// Whether the slot about to be tried keeps its own configuration: going back to it does; an
    /// upgrade's gets the running slot's, copied before its core starts.
    pub fn copies_state(&self) -> bool {
        !matches!(&self.trial, Some(Trial { kind: Kind::Back, .. }))
    }

    /// What the other slot is to the box, holding `version` (None while it is empty).
    pub fn other(&self, booted: Booted, version: Option<&str>) -> Option<OtherSlot> {
        let other = booted.slot.other();
        let version = version?;
        if self.writing == Some(other) {
            return None;
        }
        let state = if self.failed == Some(other) {
            OtherState::Failed
        } else if self.left == Some(other) {
            OtherState::Left
        } else {
            OtherState::Previous
        };
        Some(OtherSlot { version: version.to_owned(), state })
    }
}

/// What the program leaves for the HAL about the slots ([`SLOTS`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slots {
    pub upgradeable: bool,
    pub version: String,
    pub trial: bool,
    pub other: Option<OtherSlot>,
    pub withheld: Vec<String>,
}

/// What the program leaves for the HAL about the files on the USB sticks ([`FILES`]): each with the
/// device it is on, so the HAL drops it once that device is gone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Files {
    pub files: Vec<Found>,
}

/// One upgrade file found, on `device` (a kernel name, `sdb1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub device: String,
    pub file: UpgradeFile,
}

/// A file's id, as the core names it to `Upgrade`: the device and its name there.
pub fn file_id(device: &str, name: &str) -> String {
    format!("{device}/{name}")
}

/// The device and the name of the file `id` names, refused unless it is one plain name on one
/// kernel device name.
pub fn parse_file_id(id: &str) -> Option<(&str, &str)> {
    let (device, name) = id.split_once('/')?;
    let plain = |s: &str| !s.is_empty() && !s.starts_with('.') && !s.contains(['/', '\0', '\\']);
    (plain(device) && plain(name) && device.bytes().all(|b| b.is_ascii_alphanumeric())).then_some((device, name))
}

/// What the HAL asks the upgrade program to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum Request {
    /// Write the file `file` (a [`file_id`]) into the other slot, and restart into it on trial.
    Upgrade { file: String },
    /// Go back to the previous version.
    Back,
}

/// What the program says as its unit's status text: how much is written, or that it failed.
pub fn writing_status(percent: u32) -> String {
    format!("writing {percent}")
}

/// The share written, from the unit's status text; `Err` with why when it says it failed.
pub fn seen_status(status: &str) -> Option<Result<u32, String>> {
    if let Some(why) = status.strip_prefix("failed: ") {
        return Some(Err(why.to_owned()));
    }
    status.strip_prefix("writing ")?.parse().ok().map(Ok)
}

/// The disk's layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// The first platform's installed disk: the EFI system partition, slot A's `/usr` and verity
    /// hashes, slot B's, `/var` (ADR 0001).
    Installed,
    /// A Raspberry Pi's card: the selector, boot A, boot B, slot A's verity hashes and `/usr`, slot
    /// B's, `/var`.
    Card,
}

/// The labels of a card's own partitions.
pub const SELECTOR_LABEL: &str = "wrenway-select";
pub const BOOT_LABELS: [&str; 2] = ["wrenway-boot-a", "wrenway-boot-b"];

/// The layout of the disk `partx` listed, with its partitions, checked.
pub fn layout(listing: &str) -> Result<(Layout, Vec<Partition>), String> {
    if let Ok(parts) = upgrade::installed(listing) {
        return Ok((Layout::Installed, parts));
    }
    use upgrade::{ESP, USR, VAR, VERITY};
    let parts = upgrade::layout(listing, &[ESP, ESP, ESP, VERITY, USR, VERITY, USR, VAR], "the card")
        .map_err(|_| "the disk doesn't hold a Wrenway installation with two slots".to_string())?;
    let names: Vec<&str> = parts.iter().map(|p| p.name.as_str()).collect();
    if names[..3] != [SELECTOR_LABEL, BOOT_LABELS[0], BOOT_LABELS[1]] || names[7] != "wrenway-var" {
        return Err("the card isn't laid out with a boot partition per slot".into());
    }
    Ok((Layout::Card, parts))
}

/// A slot's partitions: its boot partition (a card's), `/usr` and its verity hashes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotPartitions {
    pub boot: Option<Partition>,
    pub usr: Partition,
    pub verity: Partition,
}

/// `slot`'s partitions on a disk of `layout`, `parts` as [`layout`] gave them.
pub fn slot_partitions(layout: Layout, parts: &[Partition], slot: Slot) -> SlotPartitions {
    let i = slot.index();
    match layout {
        Layout::Installed => SlotPartitions { boot: None, usr: parts[1 + 2 * i].clone(), verity: parts[2 + 2 * i].clone() },
        Layout::Card => SlotPartitions {
            boot: Some(parts[1 + i].clone()),
            verity: parts[3 + 2 * i].clone(),
            usr: parts[4 + 2 * i].clone(),
        },
    }
}

/// The slot whose `/usr` is partition `number` on a disk of `layout`.
pub fn slot_of_usr(layout: Layout, number: u32) -> Option<Slot> {
    match (layout, number) {
        (Layout::Installed, 2) | (Layout::Card, 5) => Some(Slot::A),
        (Layout::Installed, 4) | (Layout::Card, 7) => Some(Slot::B),
        _ => None,
    }
}

/// The version a slot's `/usr` partition's label names (`wrenway_0.2.0`); None for an empty slot.
pub fn version_of_label(label: &str) -> Option<String> {
    let version = label.strip_prefix("wrenway_")?;
    (!version.is_empty()).then(|| version.to_owned())
}

/// The version `/usr/lib/os-release` names (`IMAGE_VERSION=`).
pub fn version_of_os_release(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("IMAGE_VERSION="))
        .map(|v| v.trim().trim_matches('"').to_owned())
        .filter(|v| !v.is_empty())
}

/// The verity root hash the kernel's command line names (`usrhash=`).
pub fn usrhash_of(cmdline: &str) -> Option<String> {
    cmdline.split_whitespace().find_map(|o| o.strip_prefix("usrhash=")).map(str::to_owned)
}

/// A device tree property that is one 32-bit big-endian number, as the Pi's firmware writes
/// `chosen/bootloader/tryboot` and `partition`.
pub fn device_tree_number(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(..4)?.try_into().ok()?))
}

/// `autoboot.txt` with `default` the boot partition the firmware starts, and the other one tried
/// once on request. A card's boot partitions are 2 and 3, so every selector is as long as every
/// other, and a commit rewrites it in place.
pub fn selector(default: u32, tried: u32) -> String {
    format!("[all]\ntryboot_a_b=1\nboot_partition={default}\n[tryboot]\nboot_partition={tried}\n")
}

/// The boot partitions `autoboot.txt` names: the default, and the one tried once.
pub fn parse_selector(text: &str) -> Option<(u32, u32)> {
    let mut section = "";
    let (mut default, mut tried) = (None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line;
        } else if let Some(n) = line.strip_prefix("boot_partition=") {
            let n = n.trim().parse().ok()?;
            match section {
                "[all]" => default = Some(n),
                "[tryboot]" => tried = Some(n),
                _ => {}
            }
        }
    }
    Some((default?, tried?))
}

/// The boot partition of `slot` on a card: 2 for A, 3 for B.
pub fn boot_partition(slot: Slot) -> u32 {
    2 + slot.index() as u32
}

/// Where the file `name` (8.3, as the directory holds it: `AUTOBOOTTXT`) sits in a FAT file
/// system whose start is `fs`, in its root directory: its first byte's offset, and its size. Only
/// a file within one cluster, in a root directory read whole from `fs`, is found.
pub fn fat_file(fs: &[u8], name: &[u8; 11]) -> Option<(u64, u32)> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(fs.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(fs.get(at..at + 4)?.try_into().ok()?));
    let bytes_per_sector = u64::from(u16_at(11)?);
    let sectors_per_cluster = u64::from(*fs.get(13)?);
    let reserved = u64::from(u16_at(14)?);
    let fats = u64::from(*fs.get(16)?);
    let root_entries = u64::from(u16_at(17)?);
    let fat_size = match u16_at(22)? {
        0 => u64::from(u32_at(36)?),
        n => u64::from(n),
    };
    if bytes_per_sector == 0 || sectors_per_cluster == 0 {
        return None;
    }
    let cluster_bytes = bytes_per_sector * sectors_per_cluster;
    let root_start = (reserved + fats * fat_size) * bytes_per_sector;
    let root_bytes = (root_entries * 32).div_ceil(bytes_per_sector) * bytes_per_sector;
    let data_start = root_start + root_bytes;
    let cluster_at = |cluster: u64| data_start + (cluster - 2) * cluster_bytes;
    // FAT32 keeps its root directory in clusters: its first is read.
    let (dir_start, dir_bytes) =
        if root_entries == 0 { (cluster_at(u64::from(u32_at(44)?)), cluster_bytes) } else { (root_start, root_bytes) };
    let dir = fs.get(usize::try_from(dir_start).ok()?..usize::try_from(dir_start + dir_bytes).ok()?)?;
    for entry in dir.chunks_exact(32) {
        match entry[0] {
            0 => return None,
            0xe5 => continue,
            _ => {}
        }
        if entry[11] == 0x0f || entry[11] & 0x18 != 0 || &entry[..11] != name {
            continue;
        }
        let cluster = u64::from(u16::from_le_bytes([entry[26], entry[27]]))
            | u64::from(u16::from_le_bytes([entry[20], entry[21]])) << 16;
        let size = u32::from_le_bytes(entry[28..32].try_into().ok()?);
        if cluster < 2 || u64::from(size) > cluster_bytes {
            return None;
        }
        return Some((cluster_at(cluster), size));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const AB: Booted = Booted { slot: Slot::B, trial: true };

    fn on_trial_in_b() -> Record {
        let mut record = Record::default();
        record.writing(Slot::B);
        record.written(Slot::B, "0.2.0");
        record
    }

    #[test]
    fn an_upgrade_is_written_then_tried_then_kept_and_the_old_version_is_previous() {
        let mut record = Record::default();
        record.writing(Slot::B);
        assert_eq!(record.other(Booted { slot: Slot::A, trial: false }, Some("0.0.9")), None, "half written");
        record.written(Slot::B, "0.2.0");
        assert!(record.copies_state());

        let on_trial = record.clone().reconciled(AB);
        assert_eq!(on_trial, record, "still under way");
        assert_eq!(
            on_trial.other(AB, Some("0.1.0")),
            Some(OtherSlot { version: "0.1.0".into(), state: OtherState::Previous })
        );

        let mut kept = on_trial;
        kept.kept();
        assert_eq!(kept, Record::default());
    }

    #[test]
    fn a_commit_the_record_didnt_catch_up_with_is_kept_at_the_next_boot() {
        let kept = on_trial_in_b().reconciled(Booted { slot: Slot::B, trial: false });
        assert_eq!(kept.trial, None);
        assert_eq!(kept.failed, None);
    }

    #[test]
    fn booting_the_other_slot_means_the_trial_fell_back_and_its_version_is_withheld() {
        let fell_back = on_trial_in_b().reconciled(Booted { slot: Slot::A, trial: false });
        assert_eq!(fell_back.trial, None);
        assert_eq!(fell_back.failed, Some(Slot::B));
        assert_eq!(fell_back.withheld, ["0.2.0"]);
        assert_eq!(
            fell_back.other(Booted { slot: Slot::A, trial: false }, Some("0.2.0")),
            Some(OtherSlot { version: "0.2.0".into(), state: OtherState::Failed })
        );
        // Once only, however many boots follow.
        assert_eq!(fell_back.clone().reconciled(Booted { slot: Slot::A, trial: false }), fell_back);
    }

    #[test]
    fn going_back_keeps_the_old_configuration_withholds_the_newer_version_and_leaves_it() {
        let mut record = Record::default();
        record.going_back(Slot::A, "0.1.0", "0.2.0");
        assert!(!record.copies_state(), "the old slot starts from its own configuration");
        assert_eq!(record.withheld, ["0.2.0"]);
        let mut kept = record.reconciled(Booted { slot: Slot::A, trial: true });
        kept.kept();
        assert_eq!(kept.left, Some(Slot::B));
        assert_eq!(
            kept.other(Booted { slot: Slot::A, trial: false }, Some("0.2.0")).map(|o| o.state),
            Some(OtherState::Left)
        );
    }

    #[test]
    fn going_back_that_fails_its_trial_leaves_the_box_on_the_newer_version_and_the_old_one_failed() {
        let mut record = Record::default();
        record.going_back(Slot::A, "0.1.0", "0.2.0");
        let fell_back = record.reconciled(Booted { slot: Slot::B, trial: false });
        assert_eq!(fell_back.failed, Some(Slot::A));
        assert_eq!(fell_back.withheld, ["0.2.0"], "the owner's choice to leave it stands");
    }

    #[test]
    fn writing_a_slot_forgets_what_it_held() {
        let mut record = on_trial_in_b().reconciled(Booted { slot: Slot::A, trial: false });
        record.writing(Slot::B);
        assert_eq!(record.failed, None);
        assert_eq!(record.withheld, ["0.2.0"], "the version stays withheld");
    }

    #[test]
    fn the_record_reads_back_as_written_and_an_empty_one_reads() {
        let record = on_trial_in_b();
        let json = serde_json::to_string(&record).unwrap();
        assert_eq!(serde_json::from_str::<Record>(&json).unwrap(), record);
        assert_eq!(serde_json::from_str::<Record>("{}").unwrap(), Record::default());
        assert!(json.contains("\"kind\":\"upgrade\""), "wrenway-copy-state reads the kind: {json}");
    }

    fn installed() -> String {
        use upgrade::{ESP, USR, VAR, VERITY};
        [
            format!("1 2048 1048576 af0bec96-a4ca-4d2d-b475-cb0e33387205 {ESP} esp"),
            format!("2 1050624 4194304 db68c4d7-42d7-9ce4-c41f-67b7681343fa {USR} wrenway_0.1.0"),
            format!("3 5244928 131072 184ea977-8644-6315-0089-185a2c8af859 {VERITY} wrenway_0.1.0"),
            format!("4 5376000 4194304 11111111-2222-3333-4444-555555555555 {USR} _empty"),
            format!("5 9570304 131072 66666666-7777-8888-9999-aaaaaaaaaaaa {VERITY} _empty"),
            format!("6 9701376 1048576 77777777-8888-9999-aaaa-bbbbbbbbbbbb {VAR} wrenway-var"),
        ]
        .join("\n")
    }

    fn card() -> String {
        use upgrade::{ESP, USR, VAR, VERITY};
        [
            format!("1 2048 16384 10000000-0000-0000-0000-000000000001 {ESP} wrenway-select"),
            format!("2 18432 524288 10000000-0000-0000-0000-000000000002 {ESP} wrenway-boot-a"),
            format!("3 542720 524288 10000000-0000-0000-0000-000000000003 {ESP} wrenway-boot-b"),
            format!("4 1067008 131072 184ea977-8644-6315-0089-185a2c8af859 {VERITY} wrenway_0.1.0"),
            format!("5 1198080 4194304 db68c4d7-42d7-9ce4-c41f-67b7681343fa {USR} wrenway_0.1.0"),
            format!("6 5392384 131072 66666666-7777-8888-9999-aaaaaaaaaaaa {VERITY} _empty"),
            format!("7 5523456 4194304 11111111-2222-3333-4444-555555555555 {USR} _empty"),
            format!("8 9717760 1048576 77777777-8888-9999-aaaa-bbbbbbbbbbbb {VAR} wrenway-var"),
        ]
        .join("\n")
    }

    #[test]
    fn a_slot_is_its_partitions_by_position_on_either_layout() {
        let (layout, parts) = super::layout(&installed()).unwrap();
        assert_eq!(layout, Layout::Installed);
        let b = slot_partitions(layout, &parts, Slot::B);
        assert_eq!((b.boot, b.usr.number, b.verity.number), (None, 4, 5));
        assert_eq!((slot_of_usr(layout, 2), slot_of_usr(layout, 4), slot_of_usr(layout, 5)), (Some(Slot::A), Some(Slot::B), None));

        let (layout, parts) = super::layout(&card()).unwrap();
        assert_eq!(layout, Layout::Card);
        let a = slot_partitions(layout, &parts, Slot::A);
        let b = slot_partitions(layout, &parts, Slot::B);
        assert_eq!((a.boot.map(|p| p.number), a.verity.number, a.usr.number), (Some(2), 4, 5));
        assert_eq!((b.boot.map(|p| p.number), b.verity.number, b.usr.number), (Some(3), 6, 7));
        assert_eq!((slot_of_usr(layout, 5), slot_of_usr(layout, 7)), (Some(Slot::A), Some(Slot::B)));
        assert_eq!((boot_partition(Slot::A), boot_partition(Slot::B)), (2, 3));
        assert_eq!(version_of_label(&a.usr.name).as_deref(), Some("0.1.0"));
        assert_eq!(version_of_label(&b.usr.name), None);
    }

    #[test]
    fn a_card_from_before_a_boot_partition_per_slot_is_no_layout_for_upgrades() {
        use upgrade::{ESP, USR, VAR, VERITY};
        let old = [
            format!("1 2048 524288 10000000-0000-0000-0000-000000000002 {ESP} esp"),
            format!("2 526336 4194304 db68c4d7-42d7-9ce4-c41f-67b7681343fa {USR} wrenway_0.1.0"),
            format!("3 4720640 131072 184ea977-8644-6315-0089-185a2c8af859 {VERITY} wrenway_0.1.0"),
            format!("4 4851712 4194304 11111111-2222-3333-4444-555555555555 {USR} _empty"),
            format!("5 9046016 131072 66666666-7777-8888-9999-aaaaaaaaaaaa {VERITY} _empty"),
            format!("6 9177088 1048576 77777777-8888-9999-aaaa-bbbbbbbbbbbb {VAR} wrenway-var"),
        ]
        .join("\n");
        assert!(super::layout(&old).is_err());
    }

    #[test]
    fn the_selector_swaps_its_two_numbers_and_keeps_its_length() {
        let flashed = selector(2, 3);
        assert_eq!(flashed, "[all]\ntryboot_a_b=1\nboot_partition=2\n[tryboot]\nboot_partition=3\n");
        assert_eq!(selector(3, 2).len(), flashed.len());
        assert_eq!(parse_selector(&flashed), Some((2, 3)));
        assert_eq!(parse_selector(&selector(3, 2)), Some((3, 2)));
        assert_eq!(parse_selector("[all]\nboot_partition=2\n"), None);
        let image = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../image/raspberry-pi/mkosi.extra/usr/lib/wrenway/selector/autoboot.txt"
        ));
        if let Ok(image) = image {
            assert_eq!(image, flashed, "the image's selector is the one a commit rewrites");
        }
    }

    #[test]
    fn running_facts_come_from_os_release_the_command_line_and_the_device_tree() {
        assert_eq!(version_of_os_release("ID=debian\nIMAGE_ID=wrenway\nIMAGE_VERSION=0.2.0\n").as_deref(), Some("0.2.0"));
        assert_eq!(version_of_os_release("ID=debian\n"), None);
        assert_eq!(usrhash_of("root=tmpfs usrhash=abcd quiet").as_deref(), Some("abcd"));
        assert_eq!(device_tree_number(&[0, 0, 0, 1]), Some(1));
        assert_eq!(device_tree_number(&[0, 0]), None);
    }

    #[test]
    fn file_ids_name_one_file_on_one_device() {
        assert_eq!(parse_file_id(&file_id("sdb1", "wrenway-0.2.0-rpi5.wwupdate")), Some(("sdb1", "wrenway-0.2.0-rpi5.wwupdate")));
        assert_eq!(parse_file_id("sdb1/../etc"), None);
        assert_eq!(parse_file_id("sdb1/a/b"), None);
        assert_eq!(parse_file_id("../sdb1/x"), None);
        assert_eq!(parse_file_id("sdb1/.hidden"), None);
    }

    #[test]
    fn the_status_text_says_how_much_is_written_or_why_it_failed() {
        assert_eq!(seen_status(&writing_status(40)), Some(Ok(40)));
        assert_eq!(seen_status("failed: the slot didn't read back"), Some(Err("the slot didn't read back".into())));
        assert_eq!(seen_status(""), None);
    }

    #[test]
    fn requests_read_as_the_hal_writes_them() {
        let upgrade = Request::Upgrade { file: "sdb1/x.wwupdate".into() };
        assert_eq!(serde_json::from_str::<Request>(&serde_json::to_string(&upgrade).unwrap()).unwrap(), upgrade);
        assert_eq!(serde_json::from_str::<Request>(r#"{"action":"back"}"#).unwrap(), Request::Back);
    }

    #[test]
    fn a_file_in_a_fat_root_directory_is_found_by_its_short_name() {
        // A FAT16 file system as mkfs.vfat makes one: 512-byte sectors, 4 per cluster, one reserved
        // sector, two FATs of 8 sectors, 512 root entries (32 sectors), the data after them.
        let mut fs = vec![0u8; 512 * 200];
        fs[11..13].copy_from_slice(&512u16.to_le_bytes());
        fs[13] = 4;
        fs[14..16].copy_from_slice(&1u16.to_le_bytes());
        fs[16] = 2;
        fs[17..19].copy_from_slice(&512u16.to_le_bytes());
        fs[22..24].copy_from_slice(&8u16.to_le_bytes());
        let root = (1 + 2 * 8) * 512;
        // A long name's entry first, then the short one, at cluster 3, 95 bytes.
        fs[root] = 0x41;
        fs[root + 11] = 0x0f;
        let entry = root + 32;
        fs[entry..entry + 11].copy_from_slice(b"AUTOBOOTTXT");
        fs[entry + 11] = 0x20;
        fs[entry + 26..entry + 28].copy_from_slice(&3u16.to_le_bytes());
        fs[entry + 28..entry + 32].copy_from_slice(&95u32.to_le_bytes());
        let data = root + 32 * 512;
        assert_eq!(fat_file(&fs, b"AUTOBOOTTXT"), Some(((data + 4 * 512) as u64, 95)));
        assert_eq!(fat_file(&fs, b"CONFIG  TXT"), None);
    }
}

#[cfg(test)]
mod on_a_real_fat {
    use super::*;

    /// A selector partition as repart makes one (mtools stands in for it): the file is where
    /// [`fat_file`] says, and rewriting it there leaves a file mtools reads as the new selector.
    #[test]
    fn the_selector_is_found_and_rewritten_in_place_in_a_fat_mtools_made() {
        let dir = tempfile::tempdir().unwrap();
        let fs = dir.path().join("select.vfat");
        let template = dir.path().join("autoboot.txt");
        std::fs::write(&template, selector(2, 3)).unwrap();
        let run = |program: &str, args: &[&str]| std::process::Command::new(program).args(args).status();
        let made = run("truncate", &["-s", "8M", fs.to_str().unwrap()])
            .and_then(|_| run("mformat", &["-i", fs.to_str().unwrap(), "::"]))
            .and_then(|_| run("mcopy", &["-i", fs.to_str().unwrap(), template.to_str().unwrap(), "::/autoboot.txt"]));
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("skipped: no mtools");
            return;
        }
        let mut bytes = std::fs::read(&fs).unwrap();
        let (at, size) = fat_file(&bytes, b"AUTOBOOTTXT").expect("found");
        assert_eq!(&bytes[at as usize..at as usize + size as usize], selector(2, 3).as_bytes());
        bytes[at as usize..at as usize + size as usize].copy_from_slice(selector(3, 2).as_bytes());
        std::fs::write(&fs, &bytes).unwrap();
        let read = std::process::Command::new("mtype").args(["-i", fs.to_str().unwrap(), "::/autoboot.txt"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&read.stdout), selector(3, 2));
    }
}
