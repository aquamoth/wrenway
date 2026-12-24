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

use std::path::Path;

use serde::{Deserialize, Serialize};
use wrenway_hal::{OtherSlot, OtherState, UpgradeFile};

use crate::upgrade::{self, Partition};

/// The upgrade record, on `/var`, outside both slots' state.
pub const RECORD: &str = "/var/lib/wrenway-upgrade/record.json";
/// Left by the trial (`wrenway-trial`) while the version on trial is healthy and no device has used
/// the internet yet, as at night: a restart then falls back, through no fault of the version.
pub const QUIET: &str = "/var/lib/wrenway-upgrade/quiet";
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
    /// The version that fell back while the network was quiet ([`QUIET`]): its next fall back
    /// withholds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet: Option<String>,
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
    ///
    /// `quiet` says that the trial was healthy, and only waited for a device to use the internet
    /// ([`QUIET`]): that says nothing against the version. The first time, its slot holds nothing, and
    /// the version may be tried again.
    pub fn reconciled(mut self, booted: Booted, quiet: bool) -> Record {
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
        if quiet && trial.kind == Kind::Upgrade && self.quiet.as_ref() != Some(&trial.version) {
            self.quiet = Some(trial.version);
            self.writing = Some(trial.slot);
            return self;
        }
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
        self.quiet = None;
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
    /// What the box is called in the names of its upgrade files.
    #[serde(default)]
    pub takes: String,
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

/// The path of the file the core fetched to the box's own disk, when `file` names one: an absolute
/// path, which no [`file_id`] is.
pub fn fetched(file: &str) -> Option<&Path> {
    Some(Path::new(file)).filter(|path| path.is_absolute())
}

/// What the HAL asks the upgrade program to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "action")]
pub enum Request {
    /// Write the file `file` (a [`file_id`], or one the core fetched, [`fetched`]) into the other slot,
    /// and restart into it on trial.
    Upgrade { file: String },
    /// Go back to the previous version.
    Back,
}

/// What the program says as its unit's status text: how much is written, or that it failed.
pub fn writing_status(percent: u32) -> String {
    format!("writing {percent}")
}

/// The program's status once it is done and about to restart the box: what the HAL waits for, so
/// that the core can answer before the box goes down.
pub const RESTARTING: &str = "restarting";

/// Why the program stopped when the owner cancelled (`failed: cancelled`).
pub const CANCELLED: &str = "cancelled";

/// The share written, from the unit's status text; `Err` with why when it says it failed.
pub fn seen_status(status: &str) -> Option<Result<u32, String>> {
    if let Some(why) = status.strip_prefix("failed: ") {
        return Some(Err(why.to_owned()));
    }
    status.strip_prefix("writing ")?.parse().ok().map(Ok)
}

/// What the HAL reports: the slots and the files the program left, without the files on a device
/// that is gone (`present` says which are there).
pub fn view(slots: Option<Slots>, files: Option<Files>, present: impl Fn(&str) -> bool) -> wrenway_hal::Firmware {
    let slots = slots.unwrap_or_default();
    let files = if slots.upgradeable { files.unwrap_or_default().files } else { vec![] };
    wrenway_hal::Firmware {
        upgradeable: slots.upgradeable,
        takes: slots.takes,
        version: slots.version,
        trial: slots.trial,
        other: slots.other,
        files: files.into_iter().filter(|f| present(&f.device)).map(|f| f.file).collect(),
        withheld: slots.withheld,
    }
}

/// Why the HAL won't start an upgrade of `file` on a box in `firmware`'s state, as the contract's
/// error (`code: why`).
pub fn refuse_upgrade(firmware: &wrenway_hal::Firmware, file: &str) -> Option<String> {
    if !firmware.upgradeable {
        return Some("not_upgradeable: this box takes no upgrades".into());
    }
    if firmware.trial {
        return Some("on_trial: a version is on trial".into());
    }
    // One the core fetched: the program checks it before it writes anything.
    if fetched(file).is_some() {
        return None;
    }
    match firmware.files.iter().find(|f| f.id == file) {
        None => Some(format!("no_such_file: no upgrade file {file:?}")),
        Some(f) if f.refused.is_some() => Some(format!("refused: the box doesn't take {}", f.name)),
        Some(_) => None,
    }
}

/// Why the HAL won't go back on a box in `firmware`'s state.
pub fn refuse_going_back(firmware: &wrenway_hal::Firmware) -> Option<String> {
    let previous = matches!(&firmware.other, Some(OtherSlot { state: wrenway_hal::OtherState::Previous, .. }));
    (!firmware.upgradeable || !(firmware.trial || previous))
        .then(|| "no_previous: there is no previous version".to_string())
}

/// Why the HAL won't cancel the upgrade unit's run, from its `ActiveState` and status text: only
/// while it is writing, before the slot is whole. The program stops at its next mebibyte.
pub fn refuse_cancel(active_state: &str, status_text: &str) -> Option<String> {
    match seen_unit(active_state, status_text) {
        Seen::Writing(percent) if active_state == "active" && percent < 100 => None,
        _ => Some("not_writing: no upgrade is being written".into()),
    }
}

/// What the upgrade unit's run shows, from its `ActiveState` and status text once it has started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    Nothing,
    Writing(u32),
    /// It ended well: the box is restarting.
    Done,
    Failed(String),
}

pub fn seen_unit(active_state: &str, status_text: &str) -> Seen {
    match (active_state, seen_status(status_text)) {
        (_, Some(Err(why))) => Seen::Failed(why),
        (_, _) if status_text == RESTARTING => Seen::Done,
        ("failed", _) => Seen::Failed(format!("it stopped at {:?}", status_text)),
        ("inactive", _) => Seen::Done,
        (_, Some(Ok(percent))) => Seen::Writing(percent),
        _ => Seen::Nothing,
    }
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
    use upgrade::{ESP, USR_ARM64 as USR, VAR, VERITY_ARM64 as VERITY};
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
        Layout::Installed => {
            SlotPartitions { boot: None, usr: parts[1 + 2 * i].clone(), verity: parts[2 + 2 * i].clone() }
        }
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
    for entry in dir.as_chunks::<32>().0 {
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

/// Why a file is refused, as the contract says it.
pub fn file_refusal(refusal: &wrenway_upgrade_file::Refusal) -> wrenway_hal::FileRefusal {
    use wrenway_hal::FileRefusal as F;
    use wrenway_upgrade_file::Refusal as R;
    match refusal {
        R::Unreadable => F::Unreadable,
        R::NotSigned => F::NotSigned,
        R::AnotherPlatform => F::AnotherPlatform,
        R::AnotherProfile => F::AnotherProfile,
        R::AnotherLayout => F::AnotherLayout,
        R::Older => F::Older,
        R::Running => F::Running,
    }
}

/// The platform this program was built for, as upgrade files name it.
pub fn platform() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => wrenway_upgrade_file::RPI5,
        _ => wrenway_upgrade_file::X86_64,
    }
}

/// The profile the kernel's command line shows: the debug profile's starts a getty.
pub fn profile(cmdline: &str) -> &'static str {
    if cmdline.split_whitespace().any(|o| o == "systemd.getty_auto=1") {
        wrenway_upgrade_file::DEBUG
    } else {
        wrenway_upgrade_file::SHIPPED
    }
}

/// The partition UUID of `/usr`, from the verity root hash it is named by: its first half.
pub fn usr_partuuid(usrhash: &str) -> Option<String> {
    let h = usrhash.get(..32)?;
    h.bytes()
        .all(|b| b.is_ascii_hexdigit())
        .then(|| format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]).to_ascii_lowercase())
}

/// A partition's device: `sda` 5 is `sda5`, `mmcblk0` 5 is `mmcblk0p5`.
pub fn partition_device(disk: &str, number: u32) -> String {
    if disk.ends_with(|c: char| c.is_ascii_digit()) { format!("{disk}p{number}") } else { format!("{disk}{number}") }
}

/// One payload of a staging plan: where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// Written onto partition `number`, from its start.
    Partition { number: u32, size: u64 },
    /// Published in the EFI system partition as the slot's boot entry.
    Entry,
}

/// Checks the payloads a manifest lists against the slot they go into, before anything is written:
/// the ones the layout needs (`/usr`, its hashes and the boot part), each once and fitting its
/// partition, `/usr`'s and its hashes' partition UUIDs making up the verity root hash the manifest
/// names, and sharing no UUID with a partition outside the slot. Gives each payload's destination,
/// in the manifest's order, which is the image's: the program holds the boot part back until the
/// rest is written, so the box stays bootable.
pub fn plan(
    manifest: &wrenway_upgrade_file::Manifest,
    layout: Layout,
    parts: &[Partition],
    slot: &SlotPartitions,
) -> Result<Vec<Destination>, String> {
    use wrenway_upgrade_file::Target;
    let last = match layout {
        Layout::Installed => Target::Uki,
        Layout::Card => Target::Boot,
    };
    let mut targets: Vec<Target> = manifest.payloads.iter().map(|p| p.target).collect();
    targets.sort_by_key(|t| [Target::Usr, Target::UsrVerity, last].iter().position(|x| x == t));
    if targets != [Target::Usr, Target::UsrVerity, last] {
        return Err("the file's payloads aren't the ones this box takes".into());
    }
    let payload = |target: Target| manifest.payload(target).expect("each target once");
    let uuid = |target: Target| -> Result<String, String> {
        let p = payload(target);
        let uuid = p.uuid.as_deref().unwrap_or_default().to_ascii_lowercase();
        let ok = uuid.len() == 36 && uuid.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit());
        let label = p.label.as_deref().unwrap_or_default();
        if !ok || label.is_empty() || label.len() > 36 || !label.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("the file doesn't name its partitions".into());
        }
        Ok(uuid)
    };
    let (usr, verity) = (uuid(Target::Usr)?, uuid(Target::UsrVerity)?);
    if format!("{}{}", usr.replace('-', ""), verity.replace('-', "")) != manifest.usrhash.to_ascii_lowercase() {
        return Err("the file's partitions don't make up its root hash".into());
    }
    let in_slot = |p: &Partition| p == &slot.usr || p == &slot.verity;
    if parts.iter().filter(|p| !in_slot(p)).any(|p| p.guid == usr || p.guid == verity) {
        return Err("the file's image is already on the disk".into());
    }
    let fits = |target: Target, part: &Partition| {
        let size = payload(target).size;
        if size > part.size || size == 0 {
            Err("the new image is too large for the slot".to_string())
        } else {
            Ok(Destination::Partition { number: part.number, size: part.size })
        }
    };
    let boot = match (&slot.boot, layout) {
        (Some(boot), Layout::Card) => fits(last, boot)?,
        (None, Layout::Installed) => Destination::Entry,
        _ => return Err("the slot has no boot partition".into()),
    };
    let (usr, verity) = (fits(Target::Usr, &slot.usr)?, fits(Target::UsrVerity, &slot.verity)?);
    Ok(manifest
        .payloads
        .iter()
        .map(|p| match p.target {
            Target::Usr => usr.clone(),
            Target::UsrVerity => verity.clone(),
            _ => boot.clone(),
        })
        .collect())
}

/// A boot entry's name for slot `hash`, generation `generation`, with one try.
pub fn trial_entry(generation: u64, hash: &str) -> String {
    format!("wrenway-{generation}-{hash}+1.efi")
}

#[cfg(test)]
pub(crate) mod tests {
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

        let on_trial = record.clone().reconciled(AB, false);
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
        let kept = on_trial_in_b().reconciled(Booted { slot: Slot::B, trial: false }, false);
        assert_eq!(kept.trial, None);
        assert_eq!(kept.failed, None);
    }

    #[test]
    fn booting_the_other_slot_means_the_trial_fell_back_and_its_version_is_withheld() {
        let fell_back = on_trial_in_b().reconciled(Booted { slot: Slot::A, trial: false }, false);
        assert_eq!(fell_back.trial, None);
        assert_eq!(fell_back.failed, Some(Slot::B));
        assert_eq!(fell_back.withheld, ["0.2.0"]);
        assert_eq!(
            fell_back.other(Booted { slot: Slot::A, trial: false }, Some("0.2.0")),
            Some(OtherSlot { version: "0.2.0".into(), state: OtherState::Failed })
        );
        // Once only, however many boots follow.
        assert_eq!(fell_back.clone().reconciled(Booted { slot: Slot::A, trial: false }, false), fell_back);
    }

    #[test]
    fn a_trial_that_only_waited_for_a_device_is_tried_once_more() {
        let a = Booted { slot: Slot::A, trial: false };
        let fell_back = on_trial_in_b().reconciled(a, true);
        assert_eq!((fell_back.failed, &fell_back.withheld[..]), (None, &[][..]));
        assert_eq!(fell_back.other(a, Some("0.2.0")), None, "nothing to go back to, and nothing failed");
        assert_eq!(fell_back.clone().reconciled(a, false), fell_back);

        let mut again = fell_back.clone();
        again.writing(Slot::B);
        again.written(Slot::B, "0.2.0");
        assert_eq!(again.clone().reconciled(a, true).withheld, ["0.2.0"], "the second time it is withheld");
        assert_eq!(again.clone().reconciled(a, false).withheld, ["0.2.0"]);

        let mut another = fell_back;
        another.writing(Slot::B);
        another.written(Slot::B, "0.3.0");
        assert_eq!(another.reconciled(a, true).withheld, [""; 0], "another version has a try of its own");

        again.kept();
        assert_eq!(again, Record::default(), "kept, and nothing is left of it");
    }

    #[test]
    fn going_back_keeps_the_old_configuration_withholds_the_newer_version_and_leaves_it() {
        let mut record = Record::default();
        record.going_back(Slot::A, "0.1.0", "0.2.0");
        assert!(!record.copies_state(), "the old slot starts from its own configuration");
        assert_eq!(record.withheld, ["0.2.0"]);
        let mut kept = record.reconciled(Booted { slot: Slot::A, trial: true }, false);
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
        let fell_back = record.reconciled(Booted { slot: Slot::B, trial: false }, false);
        assert_eq!(fell_back.failed, Some(Slot::A));
        assert_eq!(fell_back.withheld, ["0.2.0"], "the owner's choice to leave it stands");
    }

    #[test]
    fn writing_a_slot_forgets_what_it_held() {
        let mut record = on_trial_in_b().reconciled(Booted { slot: Slot::A, trial: false }, false);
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

    pub(super) fn card() -> String {
        use upgrade::{ESP, USR_ARM64 as USR, VAR, VERITY_ARM64 as VERITY};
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
        assert_eq!(
            (slot_of_usr(layout, 2), slot_of_usr(layout, 4), slot_of_usr(layout, 5)),
            (Some(Slot::A), Some(Slot::B), None)
        );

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
        assert_eq!(
            version_of_os_release("ID=debian\nIMAGE_ID=wrenway\nIMAGE_VERSION=0.2.0\n").as_deref(),
            Some("0.2.0")
        );
        assert_eq!(version_of_os_release("ID=debian\n"), None);
        assert_eq!(usrhash_of("root=tmpfs usrhash=abcd quiet").as_deref(), Some("abcd"));
        assert_eq!(device_tree_number(&[0, 0, 0, 1]), Some(1));
        assert_eq!(device_tree_number(&[0, 0]), None);
    }

    #[test]
    fn file_ids_name_one_file_on_one_device() {
        assert_eq!(
            parse_file_id(&file_id("sdb1", "wrenway-0.2.0-rpi5.img.zst")),
            Some(("sdb1", "wrenway-0.2.0-rpi5.img.zst"))
        );
        assert_eq!(parse_file_id("sdb1/../etc"), None);
        assert_eq!(parse_file_id("sdb1/a/b"), None);
        assert_eq!(parse_file_id("../sdb1/x"), None);
        assert_eq!(parse_file_id("sdb1/.hidden"), None);
    }

    #[test]
    fn an_upgrade_is_cancelled_only_while_it_writes() {
        assert_eq!(refuse_cancel("active", &writing_status(40)), None);
        assert!(refuse_cancel("active", &writing_status(100)).is_some(), "written: too late");
        assert!(refuse_cancel("active", RESTARTING).is_some());
        assert!(refuse_cancel("inactive", &writing_status(40)).is_some(), "it ended");
        assert!(refuse_cancel("failed", &format!("failed: {CANCELLED}")).is_some());
        assert_eq!(seen_unit("failed", &format!("failed: {CANCELLED}")), Seen::Failed(CANCELLED.into()));
    }

    #[test]
    fn the_status_text_says_how_much_is_written_or_why_it_failed() {
        assert_eq!(seen_status(&writing_status(40)), Some(Ok(40)));
        assert_eq!(seen_status("failed: the slot didn't read back"), Some(Err("the slot didn't read back".into())));
        assert_eq!(seen_status(""), None);
    }

    #[test]
    fn requests_read_as_the_hal_writes_them() {
        let upgrade = Request::Upgrade { file: "sdb1/x.img.zst".into() };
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
mod staging {
    use wrenway_upgrade_file::{Manifest, Payload, Target};

    use super::*;

    const USR: &str = "a78c0b85-ec9a-b1e3-9484-eb23d8910292";
    const VERITY: &str = "f46ae5c8-e078-de62-81ee-8e642a6b8dc8";

    fn manifest(last: Target) -> Manifest {
        let payload = |target, offset: u64, size, uuid: Option<&str>| Payload {
            target,
            offset: offset << 20,
            size,
            sha256: "00".repeat(32),
            uuid: uuid.map(Into::into),
            label: uuid.map(|_| "wrenway_0.2.0".into()),
        };
        Manifest {
            format: 3,
            platform: "rpi5".into(),
            profile: "debug".into(),
            version: "0.2.0".into(),
            usrhash: format!("{}{}", USR.replace('-', ""), VERITY.replace('-', "")),
            layout: 1,
            // In the Raspberry Pi image's order.
            payloads: vec![
                payload(last, 9, 1 << 20, None),
                payload(Target::UsrVerity, 521, 1 << 16, Some(VERITY)),
                payload(Target::Usr, 585, 1 << 20, Some(USR)),
            ],
        }
    }

    fn card() -> (Vec<Partition>, SlotPartitions) {
        let (_, parts) = layout(&tests::card()).unwrap();
        let slot = slot_partitions(Layout::Card, &parts, Slot::B);
        (parts, slot)
    }

    #[test]
    fn a_cards_file_goes_in_the_images_order_each_payload_to_its_partition() {
        let (parts, slot) = card();
        let plan = plan(&manifest(Target::Boot), Layout::Card, &parts, &slot).unwrap();
        let numbers: Vec<u32> = plan
            .iter()
            .map(|d| match d {
                Destination::Partition { number, .. } => *number,
                Destination::Entry => 0,
            })
            .collect();
        assert_eq!(numbers, [3, 6, 7]);
    }

    #[test]
    fn a_file_with_other_payloads_is_refused() {
        let (parts, slot) = card();
        assert!(plan(&manifest(Target::Uki), Layout::Card, &parts, &slot).is_err());
        let mut twice = manifest(Target::Boot);
        twice.payloads[0].target = Target::Usr;
        assert!(plan(&twice, Layout::Card, &parts, &slot).is_err());
        let mut missing = manifest(Target::Boot);
        missing.payloads.remove(0);
        assert!(plan(&missing, Layout::Card, &parts, &slot).is_err());
    }

    #[test]
    fn the_partitions_must_make_up_the_root_hash_and_be_new_to_the_disk() {
        let (parts, slot) = card();
        let mut other = manifest(Target::Boot);
        other.usrhash = "ab".repeat(32);
        assert!(plan(&other, Layout::Card, &parts, &slot).is_err());
        let mut running = manifest(Target::Boot);
        running.payloads[2].uuid = Some(parts[4].guid.clone());
        running.usrhash = format!("{}{}", parts[4].guid.replace('-', ""), VERITY.replace('-', ""));
        assert!(plan(&running, Layout::Card, &parts, &slot).is_err());
        let mut unlabelled = manifest(Target::Boot);
        unlabelled.payloads[1].label = None;
        assert!(plan(&unlabelled, Layout::Card, &parts, &slot).is_err());
    }

    #[test]
    fn a_payload_too_big_for_its_partition_is_refused() {
        let (parts, slot) = card();
        let mut big = manifest(Target::Boot);
        big.payloads[0].size = slot.boot.as_ref().unwrap().size + 1;
        assert!(plan(&big, Layout::Card, &parts, &slot).is_err());
    }

    #[test]
    fn an_installed_disk_publishes_a_boot_entry() {
        let (parts, _) = (upgrade::installed(&crate::upgrade::tests::listing()).unwrap(), ());
        let slot = slot_partitions(Layout::Installed, &parts, Slot::B);
        let plan = plan(&manifest(Target::Uki), Layout::Installed, &parts, &slot).unwrap();
        assert_eq!(plan[0], Destination::Entry);
        assert!(super::plan(&manifest(Target::Boot), Layout::Installed, &parts, &slot).is_err());
    }

    #[test]
    fn small_helpers() {
        assert_eq!(usr_partuuid(&format!("{}{}", USR.replace('-', ""), VERITY.replace('-', ""))).unwrap(), USR);
        assert_eq!(partition_device("sda", 5), "sda5");
        assert_eq!(partition_device("mmcblk0", 5), "mmcblk0p5");
        assert_eq!(partition_device("nvme0n1", 2), "nvme0n1p2");
        assert_eq!(profile("quiet systemd.getty_auto=0 systemd.getty_auto=1"), "debug");
        assert_eq!(profile("quiet systemd.getty_auto=0"), "shipped");
        assert_eq!(trial_entry(1_000_001, "ab"), "wrenway-1000001-ab+1.efi");
    }
}

#[cfg(test)]
mod reporting {
    use wrenway_hal::{FileRefusal, Firmware, OtherState, UpgradeFile};

    use super::*;

    fn found(device: &str, name: &str, refused: Option<FileRefusal>) -> Found {
        Found {
            device: device.into(),
            file: UpgradeFile { id: file_id(device, name), name: name.into(), version: "0.2.0".into(), refused },
        }
    }

    #[test]
    fn files_on_a_stick_pulled_out_are_dropped_and_a_box_without_slots_lists_none() {
        let slots = Slots { upgradeable: true, version: "0.1.0".into(), ..Default::default() };
        let files = Files { files: vec![found("sdb1", "a.img.zst", None), found("sdc1", "b.img.zst", None)] };
        let view = view(Some(slots), Some(files.clone()), |d| d == "sdb1");
        assert_eq!(view.files.len(), 1);
        assert_eq!(view.files[0].id, "sdb1/a.img.zst");
        assert_eq!(super::view(None, Some(files), |_| true), Firmware::default());
    }

    #[test]
    fn an_upgrade_needs_a_taken_file_and_no_trial() {
        let mut firmware = Firmware {
            upgradeable: true,
            files: vec![
                found("sdb1", "a.img.zst", None).file,
                found("sdb1", "b.img.zst", Some(FileRefusal::Older)).file,
            ],
            ..Default::default()
        };
        assert_eq!(refuse_upgrade(&firmware, "sdb1/a.img.zst"), None);
        assert!(refuse_upgrade(&firmware, "sdb1/b.img.zst").unwrap().starts_with("refused:"));
        assert!(refuse_upgrade(&firmware, "sdb1/c.img.zst").unwrap().starts_with("no_such_file:"));
        firmware.trial = true;
        assert!(refuse_upgrade(&firmware, "sdb1/a.img.zst").unwrap().starts_with("on_trial:"));
        firmware.upgradeable = false;
        assert!(refuse_upgrade(&firmware, "sdb1/a.img.zst").unwrap().starts_with("not_upgradeable:"));
    }

    #[test]
    fn going_back_needs_a_previous_version_or_a_trial() {
        let mut firmware = Firmware { upgradeable: true, ..Default::default() };
        assert!(refuse_going_back(&firmware).is_some());
        firmware.other = Some(OtherSlot { version: "0.1.0".into(), state: OtherState::Failed });
        assert!(refuse_going_back(&firmware).is_some());
        firmware.other = Some(OtherSlot { version: "0.1.0".into(), state: OtherState::Previous });
        assert_eq!(refuse_going_back(&firmware), None);
        firmware.other = None;
        firmware.trial = true;
        assert_eq!(refuse_going_back(&firmware), None);
    }

    #[test]
    fn the_units_status_says_how_far_it_got() {
        assert_eq!(seen_unit("activating", "writing 40"), Seen::Writing(40));
        assert_eq!(seen_unit("active", ""), Seen::Nothing);
        assert_eq!(seen_unit("failed", "failed: the file isn't there"), Seen::Failed("the file isn't there".into()));
        assert!(matches!(seen_unit("failed", "writing 3"), Seen::Failed(_)));
        assert_eq!(seen_unit("inactive", "writing 100"), Seen::Done);
        assert_eq!(seen_unit("active", RESTARTING), Seen::Done);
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
        let read =
            std::process::Command::new("mtype").args(["-i", fs.to_str().unwrap(), "::/autoboot.txt"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&read.stdout), selector(3, 2));
    }
}
