//! The box's system version and its upgrades: what each slot holds, the upgrade files on the USB
//! sticks plugged in, and how far an upgrade has come. See `docs/design/upgrades.md`.

use serde::{Deserialize, Serialize};

/// What the box runs and what it could run, as [`crate::Hal::firmware`] reads it now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Firmware {
    // Whether the box takes upgrade files: it is installed, with two slots. False on a box that runs
    // live, on a card laid out before slots had boot partitions of their own, and on a HAL that has
    // no upgrades.
    #[serde(default)]
    pub upgradeable: bool,
    // The version the box runs (`0.2.0`), from its image; empty when it can't tell.
    #[serde(default)]
    pub version: String,
    // What this box is called in the names of its upgrade files, after the version: `rpi5` in
    // `wrenway-0.2.0-rpi5.img.zst`, `x86-64-debug`. Empty on a box that takes none.
    #[serde(default)]
    pub takes: String,
    // Whether the running version is on trial: the box falls back to the other slot's when it
    // restarts before the trial keeps it.
    #[serde(default)]
    pub trial: bool,
    // What the other slot holds, when it holds a version. None while it is empty or half written.
    #[serde(default)]
    pub other: Option<OtherSlot>,
    // The upgrade files on the USB sticks plugged in now, each taken or with why not.
    #[serde(default)]
    pub files: Vec<UpgradeFile>,
    // The versions the box fell back from, or the owner went back from: automatic upgrades skip
    // them until a newer one exists.
    #[serde(default)]
    pub withheld: Vec<String>,
}

/// The other slot: its version and what it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct OtherSlot {
    // Its version (`0.1.0`).
    pub version: String,
    // What it is.
    pub state: OtherState,
}

/// What the other slot's version is to the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum OtherState {
    // The version the box ran before: the owner may go back to it.
    Previous,
    // A version that didn't pass its trial: the box fell back from it.
    Failed,
    // A version the owner went back from.
    Left,
}

/// An upgrade file on a USB stick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct UpgradeFile {
    // Which file it is, as `Upgrade` takes it, for as long as the stick is in.
    pub id: String,
    // Its name on the stick (`wrenway-0.2.0-rpi5.img.zst`).
    pub name: String,
    // The version it holds, as its manifest says; empty when it can't be read.
    #[serde(default)]
    pub version: String,
    // Why the box doesn't take it; None when it does.
    #[serde(default)]
    pub refused: Option<FileRefusal>,
}

/// Why the box doesn't take an upgrade file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum FileRefusal {
    // Not an upgrade file, or a broken one.
    Unreadable,
    // Not signed by a key the box carries.
    NotSigned,
    // For another platform.
    AnotherPlatform,
    // Of the other profile (debug or shipped).
    AnotherProfile,
    // Needs another disk layout: a card written again.
    AnotherLayout,
    // Older than the running version.
    Older,
    // The very build the box runs.
    Running,
}

/// How far an upgrade has come, as `Upgrade` streams it: the share of the new version written, in
/// percent. At 100 the box restarts into it on trial, and the stream ends with the HAL.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct UpgradeProgress {
    // 0 to 100.
    pub percent: u32,
}
