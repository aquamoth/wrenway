//! The speed tests (#417): from the router to the internet, and from the router to a switch or an
//! access point at home. A test fills the line it measures, so the core starts one only when the
//! owner asks, one at a time, and stops it by dropping its stream.

use serde::{Deserialize, Serialize};

/// A test's phases, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum SpeedPhase {
    // How long the far end takes to answer, before the line is filled.
    Delay,
    // Toward the household: from the internet to the router, or from the router to the node.
    Download,
    // Away from it: from the router to the internet, or from the node to the router.
    Upload,
}

/// How far a speed test has come, as it streams it at least once a second: how fast the phase runs
/// now, and as the phase ends (`done`), what it measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct SpeedProgress {
    pub phase: SpeedPhase,
    // Whether the phase is over, and what it measured is here. Each phase is, once.
    pub done: bool,
    // Bits a second of what is carried in the TCP connections, without their headers: over the last
    // second or so while the phase runs, and over what it measured once it is done. 0 for the delay.
    #[serde(default)]
    pub bits_per_second: u64,
    // The delay in microseconds, once the delay is done: a round trip to the server.
    #[serde(default)]
    pub delay_us: Option<u32>,
}

impl SpeedProgress {
    /// `phase` runs, at `bits_per_second` now.
    pub fn running(phase: SpeedPhase, bits_per_second: u64) -> Self {
        SpeedProgress { phase, done: false, bits_per_second, delay_us: None }
    }

    /// `phase` measured `bits_per_second`.
    pub fn measured(phase: SpeedPhase, bits_per_second: u64) -> Self {
        SpeedProgress { phase, done: true, bits_per_second, delay_us: None }
    }

    /// The delay measured: a round trip of `delay_us` microseconds.
    pub fn delay(delay_us: u32) -> Self {
        SpeedProgress { phase: SpeedPhase::Delay, done: true, bits_per_second: 0, delay_us: Some(delay_us) }
    }
}
