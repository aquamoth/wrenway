//! Port packet counters and burst-rise reckoning, shared by drivers that watch port counters
//! (e.g. to locate an uplink or devices behind a switch with no forwarding table) and the core's
//! locating engine.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// How many frames a burst brings to the port toward its address at least.
pub const BURST: u64 = 30;

/// How far under the burst every other port's extra rise must stay: under half of it.
pub const STANDS_OUT: u64 = 2;

/// What one switch's ports told when read: each port's carrier, and its received and sent packets.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    /// The ports whose carrier is up.
    pub carrier: BTreeSet<u32>,
    pub received: BTreeMap<u32, u64>,
    pub sent: BTreeMap<u32, u64>,
}

/// What a burst showed on one port of a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoodOut {
    /// This port alone rose by the burst.
    Port(u32),
    /// No port rose by the burst: it didn't cross the switch, or not out of a port watched.
    Nothing,
    /// Several did, or another came near: as when the switch hadn't learned the address yet and
    /// flooded the burst out of every port. Worth another burst.
    Unclear,
}

/// How much each port's count rose from `before` to `after`: by nothing where it went back.
pub fn rises(before: &BTreeMap<u32, u64>, after: &BTreeMap<u32, u64>) -> BTreeMap<u32, u64> {
    after
        .iter()
        .map(|(port, count)| (*port, count.saturating_sub(before.get(port).copied().unwrap_or(*count))))
        .collect()
}

/// The port that stood out under a burst, from how much each port's count rose in the window `with`
/// it and in a quiet one as long `without` it, but `left_out`: the one whose extra rise (with less
/// without) is [`BURST`] at least, while every other's stays under 1/[`STANDS_OUT`] of it.
pub fn stands_out(with: &BTreeMap<u32, u64>, without: &BTreeMap<u32, u64>, left_out: Option<u32>) -> StoodOut {
    let extra: Vec<(u32, u64)> = with
        .iter()
        .filter(|(port, _)| Some(**port) != left_out)
        .map(|(port, rise)| (*port, rise.saturating_sub(without.get(port).copied().unwrap_or_default())))
        .collect();
    let mut up = extra.iter().filter(|(_, rise)| *rise >= BURST).map(|(port, _)| *port);
    let (port, others) = match (up.next(), up.next()) {
        (None, _) => {
            return match extra.iter().any(|(_, rise)| rise * STANDS_OUT >= BURST) {
                true => StoodOut::Unclear,
                false => StoodOut::Nothing,
            };
        }
        (Some(port), others) => (port, others),
    };
    if others.is_some() || !extra.iter().all(|(other, rise)| *other == port || rise * STANDS_OUT < BURST) {
        return StoodOut::Unclear;
    }
    StoodOut::Port(port)
}
