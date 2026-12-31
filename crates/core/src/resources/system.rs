use serde::Serialize;

use super::{Job, Moment};
use crate::state::{FirmwareSpec, TimeZoneSpec};

/// The appliance itself. There is one and nobody sets anything on it, so it has neither an id nor a
/// `spec`: only its `status`, at its own path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct System {
    pub status: SystemStatus,
}

/// What the appliance knows about itself. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SystemStatus {
    /// The version the box runs, such as `0.1.0`: its image's, as the HAL tells it, and the core's
    /// own while the HAL tells none. Nothing says yet whether an update exists: that needs signed
    /// release metadata, which comes later; `GET /system/firmware` says what the USB sticks hold.
    #[schema(example = "0.1.0")]
    pub version: String,
    /// Whether the box runs live: from the install stick, its state in memory, so nothing is kept
    /// after power off. As the box decided at boot; `false` until the appliance has reached its
    /// hardware since it started.
    pub live: bool,
    /// The disks "Install on this box" may erase and install onto, while the box runs live: each
    /// named as people tell them apart. Never the install stick, a USB disk, or one too small. Empty
    /// when the box isn't live, or no disk can take an install.
    pub disks: Vec<InstallDisk>,
    /// Why the card the box runs from couldn't take its `/var` and its second slot at this boot,
    /// so nothing is kept after power off: on a box that runs from the card it was flashed to (a
    /// Raspberry Pi), which never runs live. `null` when it could, and on every other box.
    pub card: Option<CardProblem>,
    /// Whether the router takes plugins (`/plugins`): not while it runs live, nor on a small box, such
    /// as a home router's own hardware. `true` until the appliance has reached its hardware since it
    /// started.
    pub plugins: bool,
    /// Whether the box has a Wi-Fi card, but none that can serve a Wi-Fi: it only joins others', or it
    /// doesn't start. `false` on a box with none, and until the appliance has reached its hardware since
    /// it started.
    pub wifi_unusable: bool,
}

/// Why the card the box runs from couldn't take its `/var` and its second slot at this boot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CardProblem {
    /// The card is too small for them.
    TooSmall,
    /// Making them failed otherwise.
    Failed,
}

impl From<wrenway_hal::CardProblem> for CardProblem {
    fn from(problem: wrenway_hal::CardProblem) -> Self {
        match problem {
            wrenway_hal::CardProblem::TooSmall => CardProblem::TooSmall,
            wrenway_hal::CardProblem::Failed => CardProblem::Failed,
        }
    }
}

/// A disk an install may use, named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct InstallDisk {
    /// Which disk it is, as `POST /system/install` takes it, while the box runs.
    #[schema(example = "nvme0n1")]
    pub id: String,
    /// Its model and its size as printed on it, and "first slot", "second slot" for two that are
    /// alike, by their places on the board.
    #[schema(example = "Example NVMe 500 GB")]
    pub name: String,
    /// The device's path, its bus position and its serial, for a tooltip or a long press.
    #[schema(example = "/dev/nvme0n1 · pci-0000:01:00.0-nvme-1 · serial EX123")]
    pub technical: String,
}

impl System {
    /// The appliance as it runs now: the version it runs (the core's own when `version` is none),
    /// live from the install stick or not, the disks it may be installed onto, why its card couldn't
    /// take its layout, whether it takes plugins, and whether its Wi-Fi card can't serve a Wi-Fi.
    pub fn now(
        version: Option<String>,
        live: bool,
        disks: Vec<InstallDisk>,
        card: Option<CardProblem>,
        plugins: bool,
        wifi_unusable: bool,
    ) -> Self {
        let version = version.unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_owned());
        Self { status: SystemStatus { version, live, disks, card, plugins, wifi_unusable } }
    }
}

/// The box's system version and its upgrades (`docs/design/upgrades.md`): which releases it follows
/// and whether it updates itself, what each of its two slots holds, the newest release, and the
/// upgrade files on the USB sticks plugged in. There is one, so it has no id, at its own path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Firmware {
    pub spec: FirmwareSpec,
    pub status: FirmwareStatus,
}

/// What the box runs and could run, as its HAL tells it now. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct FirmwareStatus {
    /// Whether the box takes upgrade files: it is installed, with two slots. `false` on a box that
    /// runs live, and on one laid out before it could.
    pub upgradeable: bool,
    /// The version the box runs; empty when it can't tell.
    #[schema(example = "1.1.0")]
    pub version: String,
    /// Whether the running version is on trial: the box falls back to the other slot's version when
    /// it restarts before the trial keeps it.
    pub trial: bool,
    /// What the other slot holds: null while it holds no version.
    pub other: Option<OtherSlot>,
    /// What the router knows of the project's releases: null on a box that takes no upgrades.
    pub releases: Option<Releases>,
    /// The upgrade files on the USB sticks plugged in now, each taken or with why not.
    pub files: Vec<UpgradeFile>,
    /// The versions the box fell back from, or went back from: automatic updates skip them until a
    /// newer one exists.
    pub withheld: Vec<String>,
    /// The upgrade running now, as its job: null while none runs.
    pub upgrade: Option<Job>,
}

/// The time zone the appliance tells the time of day in: when schedules run, which day usage counts
/// for, and when the router updates itself. There is one, so it has no id, at its own path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct TimeZone {
    pub spec: TimeZoneSpec,
    pub status: TimeZoneStatus,
}

/// What the appliance knows of time zones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct TimeZoneStatus {
    /// Those there are to choose from, by their IANA names, in order.
    #[schema(example = json!(["Africa/Nairobi", "America/New_York", "UTC"]))]
    pub zones: Vec<String>,
}

/// What the router knows of the project's releases, since it started: `POST /system/firmware/check` has it
/// look again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Releases {
    /// The newest of those the router follows (`spec.ring`) that is for this router: null when there is
    /// none, or the router hasn't got the list yet.
    pub newest: Option<Release>,
    /// When the router last got the list, in its time zone: null when it hasn't since it started.
    #[schema(value_type = Option<String>, format = DateTime, example = "2030-01-07T03:00:00-05:00")]
    pub checked_at: Option<Moment>,
    /// Whether the list couldn't be fetched the last time: `newest` is as it was before.
    pub unreachable: bool,
}

/// A release of Wrenway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Release {
    /// Which it is, as `POST /system/firmware/upgrade` takes it, when it is `newer`.
    #[schema(example = "release:1.2.0")]
    pub id: String,
    #[schema(example = "1.2.0")]
    pub version: String,
    /// When it was published.
    pub published_at: jiff::Timestamp,
    /// What it is to the version running.
    pub compared: Compared,
}

/// What a release is to the version running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Compared {
    /// The router may be upgraded to it.
    Newer,
    /// It is the version running.
    Running,
    /// The router keeps what it runs until there is a newer one.
    Older,
}

/// The other slot: the version it holds and what it is to the box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct OtherSlot {
    #[schema(example = "1.1.0")]
    pub version: String,
    pub state: OtherState,
}

/// What the other slot's version is to the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OtherState {
    /// The version the box ran before: `POST /system/firmware/back` goes back to it.
    Previous,
    /// A version that didn't pass its trial: the box fell back from it.
    Failed,
    /// A version the owner went back from.
    Left,
}

/// An upgrade file on a USB stick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct UpgradeFile {
    /// Which file it is, as `POST /system/firmware/upgrade` takes it, for as long as its stick is in.
    #[schema(example = "1")]
    pub id: String,
    /// Its name on the stick.
    #[schema(example = "wrenway-1.2.0-rpi5.img.zst")]
    pub name: String,
    /// The version it holds; empty when it can't be read.
    #[schema(example = "1.2.0")]
    pub version: String,
    /// Why the box doesn't take it: null when it does.
    pub refused: Option<FileRefusal>,
}

/// Why the box doesn't take an upgrade file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FileRefusal {
    /// It isn't an upgrade file, or it is broken.
    Unreadable,
    /// It isn't signed by a key the box carries.
    NotSigned,
    /// It is for another platform: another router.
    AnotherPlatform,
    /// It is of the other build, debug or shipped.
    AnotherProfile,
    /// It needs the card or disk written again, in another layout.
    AnotherLayout,
    /// It is older than the version running.
    Older,
    /// It is the very build running.
    Running,
}

impl FirmwareStatus {
    /// What the HAL told, with what is known of the releases and the upgrade running now.
    pub fn of(firmware: wrenway_hal::Firmware, releases: Option<Releases>, upgrade: Option<Job>) -> Self {
        FirmwareStatus {
            upgradeable: firmware.upgradeable,
            version: firmware.version,
            trial: firmware.trial,
            other: firmware.other.map(|o| OtherSlot { version: o.version, state: o.state.into() }),
            files: firmware
                .files
                .into_iter()
                .map(|f| UpgradeFile { id: f.id, name: f.name, version: f.version, refused: f.refused.map(Into::into) })
                .collect(),
            withheld: firmware.withheld,
            releases,
            upgrade,
        }
    }
}

impl From<wrenway_hal::OtherState> for OtherState {
    fn from(state: wrenway_hal::OtherState) -> Self {
        match state {
            wrenway_hal::OtherState::Previous => OtherState::Previous,
            wrenway_hal::OtherState::Failed => OtherState::Failed,
            wrenway_hal::OtherState::Left => OtherState::Left,
        }
    }
}

impl From<wrenway_hal::FileRefusal> for FileRefusal {
    fn from(refusal: wrenway_hal::FileRefusal) -> Self {
        match refusal {
            wrenway_hal::FileRefusal::Unreadable => FileRefusal::Unreadable,
            wrenway_hal::FileRefusal::NotSigned => FileRefusal::NotSigned,
            wrenway_hal::FileRefusal::AnotherPlatform => FileRefusal::AnotherPlatform,
            wrenway_hal::FileRefusal::AnotherProfile => FileRefusal::AnotherProfile,
            wrenway_hal::FileRefusal::AnotherLayout => FileRefusal::AnotherLayout,
            wrenway_hal::FileRefusal::Older => FileRefusal::Older,
            wrenway_hal::FileRefusal::Running => FileRefusal::Running,
        }
    }
}

/// The recovery, as the device asking sees it: whether it may regain access with proof that someone
/// is at the box. There is one, nobody sets anything on it, and it answers before sign-in, so it has
/// only its `status`, at its own path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Recovery {
    pub status: RecoveryStatus,
}

/// Whether the recovery is open to the device asking. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct RecoveryStatus {
    /// Whether the device asking is alone with the router, soon after it started: the router booted
    /// less than 10 minutes ago, and for a minute at least it has heard this device on one of its
    /// ports and nothing else (no other device, no switch talking, no router upstream). Never one on
    /// the router's own Wi-Fi. While it is, signing in on it moves it into Home whatever its access group, and it may factory
    /// reset the router without the admin password. Always `false` before the admin password exists,
    /// and for a request from no device the appliance can tell.
    pub open: bool,
}

/// The router's old address, as the request asking sees it (#320): whether it came to the address the
/// appliance holds in another DHCP server's range once that server is silenced, and how long that
/// address lasts. There is one, nobody sets anything on it, and it answers before sign-in, so it has
/// only its `status`, at its own path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct OldAddress {
    pub status: OldAddressStatus,
}

/// Whether the request came to the router's old address. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct OldAddressStatus {
    /// Seconds until the appliance drops the address the request came to, when that is one it holds
    /// in another DHCP server's range (#318) and that server is silenced: the appliance serves its own
    /// range again, so the device asking gets an address there once it reconnects, and this one stops
    /// working when the appliance's own lease there would have ended. The appliance can't see the
    /// device's lease, so its own stands in. A request goes by the address it reached, whatever name
    /// it came by (`router.local` over mDNS reaches that address too). `null` for a request that
    /// reached any other address, and while that server still hands out addresses.
    #[schema(example = 342)]
    pub stops_in_seconds: Option<u64>,
}
