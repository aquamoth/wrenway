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
    /// The channel its beacons are on.
    pub channel: u8,
}

/// What a device is asked to tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Question {
    /// What it hears on a channel now: it goes there to look.
    Channel(Band, u8),
    /// What it heard at its own last scan, whenever that was.
    LastScan,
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
    /// Whether the device answered anything, if only that it hears nothing or won't look.
    pub answered: bool,
    /// What the device told.
    pub told: Vec<Told>,
}

/// An access point signed in to, asked again and again ([`crate::Driver::hearing`]).
#[async_trait::async_trait]
pub trait Hearing: Send {
    /// Its own radios that serve the household Wi-Fi.
    fn radios(&self) -> &[Radio];

    /// Asks the device at `hardware_address` the `questions`, which takes a second each and a second more:
    /// `None` when it isn't on this access point.
    async fn hears(&mut self, hardware_address: &str, questions: &[Question]) -> Result<Option<Heard>, Failure>;
}
