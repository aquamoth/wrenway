use serde::{Deserialize, Serialize};

/// What the speed test of the internet has for its id; a node's has the node's.
pub const INTERNET: &str = "internet";

/// The server the internet is measured against. The HAL's constant, as its contract says.
pub const SPEED_SERVER: &str = "speed.cloudflare.com";

/// A speed test (#417): from the router to the internet (`internet`), or to a switch or an access point,
/// by its id. It fills the line it measures, so it runs only when someone asks
/// (`POST /speed-tests/run`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SpeedTest {
    /// `internet`, or the id of the switch or access point.
    #[schema(example = "internet")]
    pub id: String,
    pub status: SpeedTestStatus,
}

/// Whether it can be measured, how the test goes, and what the last one measured. Only the appliance
/// writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SpeedTestStatus {
    /// The server the internet is measured against, over plain HTTP. It learns the household's public IP
    /// address, when a test ran and how fast the line is. Null for a switch or an access point: that
    /// test never leaves the home.
    #[schema(example = "speed.cloudflare.com")]
    pub server: Option<String>,
    /// The speed of the port it goes through, in Mbit/s: the WAN's, or the slowest known on the cables
    /// from the router to the switch or access point. Null where none tells, and over Wi-Fi.
    #[schema(example = 1000)]
    pub port_mbps: Option<u32>,
    /// Why it can't be measured now; null when it can.
    pub cannot: Option<SpeedTestCannot>,
    /// The test under way, or waiting for its turn; null while none is.
    pub run: Option<SpeedRun>,
    /// What the last whole test measured. It is kept across restarts.
    pub last: Option<SpeedResult>,
    /// Why the last test failed, for people; null once one starts, and after one that didn't.
    #[schema(example = "The test server didn't answer.")]
    pub failure: Option<String>,
}

/// Why something can't be measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeedTestCannot {
    /// Its model can't take part: it runs nothing to measure against, or forwards faster than its
    /// processor can send. Its port's speed is all there is to tell.
    Model,
    /// It isn't adopted, so the router can't have it take part.
    NotAdopted,
    /// It is offline.
    Offline,
    /// The WAN has no lease.
    NoInternet,
}

/// A test under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SpeedRun {
    pub phase: SpeedTestPhase,
    /// How fast it goes now, in bits per second, while it measures the download or the upload.
    pub bps: Option<u64>,
    /// The delay it measured already, in microseconds.
    pub delay_us: Option<u32>,
    /// The download it measured already, in bits per second.
    pub download_bps: Option<u64>,
}

/// What a test under way is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpeedTestPhase {
    /// Another is measured first.
    Waiting,
    /// It gets ready: the first test of a switch or an access point installs what it needs there.
    Starting,
    Delay,
    Download,
    Upload,
}

impl SpeedRun {
    /// One in `phase`, with nothing measured yet.
    pub fn at(phase: SpeedTestPhase) -> Self {
        SpeedRun { phase, bps: None, delay_us: None, download_bps: None }
    }
}

/// What a test measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct SpeedResult {
    pub measured_at: jiff::Timestamp,
    /// Toward the household, in bits per second: from the internet to the router, or from the router to
    /// the switch or access point. What TCP carried, without its headers: about 940 Mbit/s on a whole
    /// gigabit port.
    #[schema(example = 938_000_000)]
    pub download_bps: u64,
    /// The other way, in bits per second.
    #[schema(example = 941_000_000)]
    pub upload_bps: u64,
    /// The time a round trip to the test server took, in microseconds; null for a switch or an access
    /// point.
    #[schema(example = 9_200)]
    pub delay_us: Option<u32>,
    /// The speed of the port then (`port_mbps`).
    pub port_mbps: Option<u32>,
    /// Whether a switch or an access point got less than half of its port's speed in either direction.
    /// Never for the internet, whose line may be slower than the port.
    pub slow: bool,
}
