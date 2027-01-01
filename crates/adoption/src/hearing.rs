//! What an adopted access point and a device on its Wi-Fi hear of each other, for the heatmaps
//! (#421): the driver asks the device which of the household's radios it hears, and tells what the
//! access point itself hears of the device.

use serde::{Deserialize, Serialize};

use crate::Failure;

/// A Wi-Fi band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Band {
    #[serde(rename = "2.4")]
    Two,
    #[serde(rename = "5")]
    Five,
    #[serde(rename = "6")]
    Six,
}

impl Band {
    /// The band of a channel's frequency in MHz, `None` for one that is no Wi-Fi band's.
    pub fn of_mhz(mhz: u64) -> Option<Band> {
        match mhz {
            2400..=2500 => Some(Band::Two),
            4900..=5900 => Some(Band::Five),
            5901..=7200 => Some(Band::Six),
            _ => None,
        }
    }
}

/// A radio serving the household Wi-Fi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Radio {
    /// The address its beacons carry (its BSSID), lowercase.
    pub bssid: String,
    pub band: Band,
}

/// A radio as a device told it hears it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    /// Which radio, lowercase: any with the household's Wi-Fi name.
    pub bssid: String,
    pub signal_dbm: i32,
    /// When the device heard it, in microseconds of a clock that starts anywhere, and keeps running
    /// from one answer to the next: a device answers with what it heard last, which may be a while
    /// ago. `None` when it didn't tell.
    pub heard_at_us: Option<u64>,
    /// How long before the question was done the answer came.
    pub answered_ago_ms: u64,
}

/// What an access point and a device on its Wi-Fi heard of each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Heard {
    /// The radio the device is on, lowercase.
    pub on: String,
    /// How the access point hears the device, one value for each time it looked.
    pub signal_dbm: Vec<i32>,
    /// Whether anything came from the device meanwhile. An access point goes on listing one that left it
    /// for another, for minutes.
    pub active: bool,
    /// What the device told, none when it didn't answer or refused.
    pub told: Vec<Told>,
    /// Whether it was sent off the Wi-Fi just now, to scan: it told nothing then, and is back in some
    /// seconds.
    pub sent_off: bool,
}

/// An access point signed in to, asked again and again ([`crate::Driver::hearing`]).
#[async_trait::async_trait]
pub trait Hearing: Send {
    /// Its own radios that serve the household Wi-Fi.
    fn radios(&self) -> &[Radio];

    /// Asks the device at `hardware_address` what it hears, which takes a second or two: `None`
    /// when it isn't on this access point. With `scan` it is sent off the Wi-Fi instead
    /// ([`Heard::sent_off`]), since it scans to join again.
    async fn hears(&mut self, hardware_address: &str, scan: bool) -> Result<Option<Heard>, Failure>;
}
