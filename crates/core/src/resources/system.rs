use serde::Serialize;

/// The appliance itself. There is one and nobody sets anything on it, so it has neither an id nor a
/// `spec`: only its `status`, at its own path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct System {
    pub status: SystemStatus,
}

/// What the appliance knows about itself. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SystemStatus {
    /// The installed firmware's version, such as `0.1.0`. Until there are firmware images, the
    /// core's own. Nothing says yet whether an update exists: that needs signed release metadata,
    /// which comes later.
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
    /// An existing installation that can be upgraded without erasing its setup.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[schema(required = false)]
    pub upgradeable: bool,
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
    /// The appliance as it runs now: live from the install stick, or not, the disks it may be
    /// installed onto, and why its card couldn't take its layout.
    pub fn now(live: bool, disks: Vec<InstallDisk>, card: Option<CardProblem>) -> Self {
        Self { status: SystemStatus { version: env!("CARGO_PKG_VERSION").to_owned(), live, disks, card } }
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
    /// ports and nothing else (no other device, no switch talking, no router upstream); or, on a
    /// router with one port that started with nothing in it, on the setup Wi-Fi it brought back.
    /// While it is, signing in on it moves it into Home whatever its access group, and it may factory
    /// reset the router without the admin password. Always `false` before the admin password exists,
    /// and for a request from no device the appliance can tell.
    pub open: bool,
    /// Whether the device the recovery is open to is on the router's own Wi-Fi, not on a cable, so a
    /// page says what to do on that device. `false` while the recovery isn't open to it.
    pub on_wifi: bool,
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
