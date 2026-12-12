//! Locating a hardware address on the ports of a switch that has no forwarding table to read (#221):
//! an OpenWrt switch read over ubus, whose root session may not read its bridge's forwarding table
//! and which has no LLDP (#214). Its ports' packet counters can be read, so the router sends a burst
//! of traffic toward the address and watches them: the port whose sent-packet count rises by the
//! burst, more with it than in a quiet window as long without it, is the port the address is behind,
//! on every switch the burst crossed at once.
//!
//! - **The burst** ([`BURST`] frames at least): toward a switch at a factory address, calls to its
//!   ubus through the HAL's relay to it; toward anything with an address, [`POKES`] UDP datagrams
//!   from the core to its discard port ([`Udp`]).
//! - **Watched**: every switch read over its own channel on the same box port, its counters read
//!   before the burst, after it, and once more after a quiet window as long as the burst took. A
//!   switch's uplink is left out: the burst comes in there, and the reads' answers leave there.
//! - **One at a time**: the engine runs every burst, an uplink's too, under one lock, so two are
//!   never told apart because they never cross.
//! - **Kept** ([`Located`]) until something says it may have changed: a switch's ports' carrier, a
//!   switch that wasn't watched before, or the address heard anew (asking for an address, coming
//!   online, heard on another port of the box). Most readings make no burst at all.
//!
//! What is located goes into each switch's reading as what it learned
//! ([`crate::readings::ItemReading::learned`]), so the wiring places it as it places what a
//! switch's forwarding table tells.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use crate::{readings::Learned, state::InfrastructureId};

/// How many frames a burst brings to the port toward its address at least: as many as the uplink's
/// burst ([`crate::adoption::openwrt::read::BURST`]).
pub const BURST: u64 = 30;

/// How far under the burst every other port's extra rise must stay: under half of it.
pub const STANDS_OUT: u64 = 2;

/// How many UDP datagrams a burst toward an address sends: twice [`BURST`], so a few lost still
/// leave the burst.
pub const POKES: u64 = 2 * BURST;

/// The discard port (RFC 863), where the datagrams of a burst go: nothing answers them but, at
/// most, an ICMP error.
pub const DISCARD: u16 = 9;

/// What one switch's ports told when read: each port's carrier, and its received and sent packets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counters {
    /// The ports whose carrier is up.
    pub carrier: BTreeSet<u32>,
    pub received: BTreeMap<u32, u64>,
    pub sent: BTreeMap<u32, u64>,
}

/// What a burst showed on one port of a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// Where a burst toward one address went on a switch, from its counters `before` the burst, `after`
/// it, and after a quiet window as long (`quiet`), its uplink left out where it is known.
pub fn located(before: &Counters, after: &Counters, quiet: &Counters, uplink: Option<u32>) -> StoodOut {
    stands_out(&rises(&before.sent, &after.sent), &rises(&after.sent, &quiet.sent), uplink)
}

/// How a burst reaches the address it is toward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Toward {
    /// A switch at a factory address: calls to it through the HAL's relay to its hardware address.
    Relayed(Ipv4Addr),
    /// Anything with an address the router routes to: datagrams to it.
    Address(Ipv4Addr),
}

/// One address to locate, behind a port of the box where a switch is watched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Lowercase.
    pub hardware_address: String,
    pub toward: Toward,
}

/// What the router located, kept until something says it may have changed: live state, in memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Located {
    /// Each address located, by hardware address (lowercase): the port each watched switch has it
    /// behind; none where no switch did.
    pub at: BTreeMap<String, BTreeMap<InfrastructureId, u32>>,
    /// The ports with carrier of each switch watched when they were last located.
    pub carriers: BTreeMap<InfrastructureId, BTreeSet<u32>>,
    /// The addresses to locate again: heard anew since.
    pub stale: BTreeSet<String>,
}

impl Located {
    /// Which of `targets` to locate now, the switches watched having `carriers` now: every one when a
    /// switch's carrier changed or a switch is watched that wasn't, else those not located yet or
    /// heard anew since; and whether a carrier changed.
    pub fn due<'a>(
        &self,
        targets: &'a [Target],
        carriers: &BTreeMap<InfrastructureId, BTreeSet<u32>>,
    ) -> (Vec<&'a Target>, bool) {
        let changed = carriers.iter().any(|(id, now)| self.carriers.get(id) != Some(now));
        let due = targets
            .iter()
            .filter(|t| {
                changed || !self.at.contains_key(&t.hardware_address) || self.stale.contains(&t.hardware_address)
            })
            .collect();
        (due, changed)
    }

    /// Keeps where `hardware_address` is on each switch watched (`None` where a switch had it behind
    /// no port), and that it isn't stale any more. Where no switch had it behind a port, what was
    /// kept stays, unless `afresh`: a burst that crossed nothing, as toward a device that went quiet,
    /// says less than one that crossed a switch, unless a cable moved since.
    pub fn record(&mut self, hardware_address: &str, on: &BTreeMap<InfrastructureId, Option<u32>>, afresh: bool) {
        let address = hardware_address.to_ascii_lowercase();
        self.stale.remove(&address);
        let now: BTreeMap<InfrastructureId, u32> =
            on.iter().filter_map(|(id, port)| Some((id.clone(), (*port)?))).collect();
        if now.is_empty() && !afresh && self.at.get(&address).is_some_and(|before| !before.is_empty()) {
            return;
        }
        self.at.insert(address, now);
    }

    /// Keeps `carriers` as the switches' carriers everything was located under.
    pub fn settle(&mut self, carriers: BTreeMap<InfrastructureId, BTreeSet<u32>>) {
        self.carriers.extend(carriers);
    }

    /// Has `hardware_address` located again at the next round: it was heard anew.
    pub fn heard_anew(&mut self, hardware_address: &str) {
        self.stale.insert(hardware_address.to_ascii_lowercase());
    }

    /// Forgets every switch but `watched`: one no longer read locates nothing, and is watched afresh.
    pub fn keep_only(&mut self, watched: &BTreeSet<InfrastructureId>) {
        self.carriers.retain(|id, _| watched.contains(id));
        for on in self.at.values_mut() {
            on.retain(|id, _| watched.contains(id));
        }
    }

    /// What switch `id` has located, as a forwarding table would tell it, by hardware address.
    pub fn learned(&self, id: &InfrastructureId) -> Vec<Learned> {
        self.at
            .iter()
            .filter_map(|(address, on)| Some(Learned { hardware_address: address.clone(), port: *on.get(id)? }))
            .collect()
    }
}

/// Sends the datagrams of a burst: from the core, unprivileged, as any program may.
#[async_trait::async_trait]
pub trait Traffic: Send + Sync {
    /// Sends [`POKES`] datagrams toward the device at `address`, whose hardware address is
    /// `hardware_address`.
    async fn send(&self, address: Ipv4Addr, hardware_address: &str);
}

/// The core's own: UDP datagrams to the discard port, from a socket of its own.
pub struct Udp;

#[async_trait::async_trait]
impl Traffic for Udp {
    async fn send(&self, address: Ipv4Addr, _hardware_address: &str) {
        let Ok(socket) = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await else { return };
        for _ in 0..POKES {
            // Lost or refused, it crossed the switches all the same, or nothing more will.
            let _ = socket.send_to(&[0], (address, DISCARD)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(of: &[(u32, u64)]) -> BTreeMap<u32, u64> {
        of.iter().copied().collect()
    }

    fn id(n: &str) -> InfrastructureId {
        InfrastructureId(n.into())
    }

    #[test]
    fn the_port_toward_the_address_is_the_one_whose_sent_count_rose_by_the_burst_more_with_it_than_without() {
        let quiet = counts(&[(1, 10), (2, 0), (3, 2), (4, 3)]);
        assert_eq!(stands_out(&counts(&[(1, 10), (2, 60), (3, 2), (4, 3)]), &quiet, Some(4)), StoodOut::Port(2));
        assert_eq!(stands_out(&counts(&[(1, 10), (2, BURST), (3, 2), (4, 3)]), &quiet, Some(4)), StoodOut::Port(2));
        assert_eq!(stands_out(&counts(&[(1, 10), (2, 1), (3, 2), (4, 3)]), &quiet, Some(4)), StoodOut::Nothing);
        let half = BURST / STANDS_OUT;
        assert_eq!(stands_out(&counts(&[(1, 10), (2, half), (3, 2), (4, 3)]), &quiet, None), StoodOut::Unclear);
        assert_eq!(
            stands_out(&counts(&[(1, 10 + half), (2, 60), (3, 2), (4, 3)]), &quiet, None),
            StoodOut::Unclear,
            "another at half"
        );
        assert_eq!(
            stands_out(&counts(&[(1, 70), (2, 60), (3, 62), (4, 3)]), &quiet, Some(4)),
            StoodOut::Unclear,
            "flooded out of every port"
        );
    }

    #[test]
    fn the_uplink_is_left_out_where_it_is_known() {
        let quiet = counts(&[(1, 0), (2, 0), (4, 0)]);
        assert_eq!(stands_out(&counts(&[(1, 0), (2, 60), (4, 90)]), &quiet, Some(4)), StoodOut::Port(2));
        assert_eq!(stands_out(&counts(&[(1, 0), (2, 0), (4, 90)]), &quiet, Some(4)), StoodOut::Nothing, "itself");
    }

    #[test]
    fn a_port_busy_with_its_own_traffic_rises_as_much_without_the_burst() {
        let with = counts(&[(1, 5000), (2, 70), (3, 1)]);
        assert_eq!(stands_out(&with, &counts(&[(1, 4990), (2, 6), (3, 0)]), None), StoodOut::Port(2));
    }

    #[test]
    fn located_goes_by_what_each_port_sent() {
        let at = |sent: &[(u32, u64)], received: &[(u32, u64)]| Counters {
            carrier: BTreeSet::from([1, 2, 4]),
            sent: counts(sent),
            received: counts(received),
        };
        let before = at(&[(1, 0), (2, 0), (4, 0)], &[(1, 0), (2, 0), (4, 0)]);
        let after = at(&[(1, 1), (2, 60), (4, 2)], &[(1, 0), (2, 0), (4, 300)]);
        let quiet = at(&[(1, 2), (2, 61), (4, 4)], &[(1, 0), (2, 0), (4, 303)]);
        assert_eq!(located(&before, &after, &quiet, Some(4)), StoodOut::Port(2));
    }

    fn target(address: &str) -> Target {
        Target { hardware_address: address.into(), toward: Toward::Address(Ipv4Addr::new(192, 0, 2, 1)) }
    }

    #[test]
    fn what_was_located_is_kept_until_a_carrier_changes_a_switch_is_new_or_the_address_is_heard_anew() {
        let targets = [target("02:00:00:00:00:01"), target("02:00:00:00:00:02")];
        let carriers = BTreeMap::from([(id("1"), BTreeSet::from([1, 2, 4]))]);
        let mut located = Located::default();
        assert_eq!(located.due(&targets, &carriers).0.len(), 2, "nothing located yet");

        located.record("02:00:00:00:00:01", &BTreeMap::from([(id("1"), Some(1))]), true);
        located.record("02:00:00:00:00:02", &BTreeMap::from([(id("1"), None)]), true);
        located.settle(carriers.clone());
        assert!(located.due(&targets, &carriers).0.is_empty(), "kept, located nowhere too");
        assert_eq!(located.learned(&id("1")), [Learned { hardware_address: "02:00:00:00:00:01".into(), port: 1 }]);

        located.heard_anew("02:00:00:00:00:02");
        assert_eq!(located.due(&targets, &carriers), (vec![&targets[1]], false), "heard anew");
        located.record("02:00:00:00:00:02", &BTreeMap::from([(id("1"), Some(2))]), false);
        located.heard_anew("02:00:00:00:00:02");
        located.record("02:00:00:00:00:02", &BTreeMap::from([(id("1"), None)]), false);
        assert_eq!(located.learned(&id("1")).len(), 2, "a burst that crossed nothing keeps where it was");
        located.record("02:00:00:00:00:02", &BTreeMap::from([(id("1"), None)]), true);
        assert_eq!(located.learned(&id("1")).len(), 1, "unless a cable moved since");
        located.record("02:00:00:00:00:02", &BTreeMap::from([(id("1"), Some(2))]), false);
        assert!(located.due(&targets, &carriers).0.is_empty());

        let unplugged = BTreeMap::from([(id("1"), BTreeSet::from([2, 4]))]);
        assert_eq!(located.due(&targets, &unplugged).0.len(), 2, "a cable pulled");
        let another = BTreeMap::from([(id("1"), BTreeSet::from([1, 2, 4])), (id("2"), BTreeSet::from([4]))]);
        assert_eq!(located.due(&targets, &another).0.len(), 2, "a switch watched anew");

        located.keep_only(&BTreeSet::new());
        assert!(located.learned(&id("1")).is_empty(), "a switch no longer read locates nothing");
    }
}
