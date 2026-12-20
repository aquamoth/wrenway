//! Holding an address in another DHCP server's range (pure, #318).
//!
//! Before Activate, while another DHCP server hands out addresses on a LAN port, the core keeps
//! that port in the LAN and has the box answer nobody on the LAN untagged, and lists the port in the
//! DHCP area's `hold_addresses` when that server's range is private space. The box then holds an
//! address in it, so that a device on that server's network reaches setup there: the management and
//! mDNS answer on the LAN bridge, whatever its address.
//!
//! The address is the lease that server gives the port, as the probe asks there ([`crate::probe`]),
//! by the port's hardware address: once the probe heard the server's offer, the HAL asks for the
//! address offered ([`crate::probe::request`]), and on the server's lease (a DHCPACK) holds it on
//! the LAN bridge, with the lease's lifetime, so that the kernel drops it by itself once the lease
//! ends. It asks again at half the lease, as a client renews, and every [`ASK_AGAIN`] after until
//! the server answers, for as long as the port is listed. Once it isn't, the server was silenced
//! (no offer for a while: adopted, its DHCP turned off, unplugged), and the HAL asks no more: the
//! address stays until the lease ends, so a device still on the old network reaches the box there
//! meanwhile. A refusal (a DHCPNAK) drops it at once, and so does its port leaving the LAN, which a
//! port that becomes the WAN does: the box must never have the WAN's network on its LAN too.
//!
//! **Why the probe's socket, and not networkd's DHCP client.** No client runs on a port in the
//! bridge, and one on the bridge would ask from the bridge on every port, the box's own DHCP server
//! included once it serves again; and the other server's answers are dropped where they come in
//! (#312's rule, which the DHCP area asks for meanwhile), before any socket but the probe's sees
//! them. The probe asks as the port already, and its socket sees a frame before the ingress hook.
//!
//! Here: [`Holding`] keeps what the DHCP area lists, what was asked and what is held, and says what
//! to ask ([`Holding::asks`]) and what to put on the bridge or take off it ([`Change`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    time::{Duration, Instant},
};

use wrenway_hal::{HeldAddress, HeldAddresses, Time};

use crate::probe::{Answer, HardwareAddress, Offer};

/// How long the HAL waits for an answer before it asks again.
pub const ASK_AGAIN: Duration = Duration::from_secs(5);

/// How long a lease lasts when the server's answer doesn't say: an hour, dnsmasq's default.
const UNSAID_LEASE: u32 = 3600;

/// A request to send: on `port`, as transaction `xid`, for `address` from `server`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask {
    pub port: u32,
    pub xid: u32,
    pub address: Ipv4Addr,
    pub server: Ipv4Addr,
}

/// What to do on the LAN bridge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Hold `address`, with its prefix length, for `seconds` from now.
    Hold { address: Ipv4Addr, prefix: u8, seconds: u32 },
    /// Hold it no more.
    Drop { address: Ipv4Addr, prefix: u8 },
}

/// A request under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    xid: u32,
    /// Whom it asks for: the port's hardware address.
    client: Option<HardwareAddress>,
    at: Instant,
}

/// A lease held.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    address: Ipv4Addr,
    prefix: u8,
    server: Ipv4Addr,
    /// When to ask again: halfway through it.
    renew_at: Instant,
    /// When it ends, by the HAL's monotonic clock and by its wall clock.
    ends: Instant,
    until: Time,
}

/// What the DHCP area lists, and what the HAL asked and holds on each port.
#[derive(Debug, Clone, Default)]
pub struct Holding {
    wanted: BTreeSet<u32>,
    quiet: bool,
    asked: BTreeMap<u32, Asked>,
    held: BTreeMap<u32, Held>,
}

impl Holding {
    /// The DHCP area as handed: the ports to hold an address on, and whether the box answers nobody
    /// on the LAN untagged.
    pub fn handed(&mut self, hold: &[u32], quiet: bool) {
        self.wanted = hold.iter().copied().collect();
        self.quiet = quiet;
        self.asked.retain(|port, _| self.wanted.contains(port));
    }

    /// Whether the box answers nobody on the LAN untagged now.
    pub fn quiet(&self) -> bool {
        self.quiet
    }

    /// What to ask for `now`, by the probe's `offers` (each port's last, within its time), each
    /// request with a new transaction from `xid`, on `client`'s behalf (the port's hardware
    /// address): on each listed port that holds nothing, the address its server offers; on each that
    /// holds a lease due to be renewed, that address again. Nothing on a port asked on within
    /// [`ASK_AGAIN`].
    pub fn asks(
        &mut self,
        offers: &BTreeMap<u32, Offer>,
        now: Instant,
        client: impl Fn(u32) -> Option<HardwareAddress>,
        mut xid: impl FnMut() -> u32,
    ) -> Vec<Ask> {
        let mut asks = Vec::new();
        for port in self.wanted.clone() {
            if self.asked.get(&port).is_some_and(|a| now.saturating_duration_since(a.at) < ASK_AGAIN) {
                continue;
            }
            let wanted = match self.held.get(&port) {
                Some(held) if now >= held.renew_at => Some((held.address, held.server)),
                Some(_) => None,
                None => offers.get(&port).map(|offer| (offer.address, offer.server)),
            };
            let Some((address, server)) = wanted else { continue };
            let xid = xid();
            self.asked.insert(port, Asked { xid, client: client(port), at: now });
            asks.push(Ask { port, xid, address, server });
        }
        asks
    }

    /// The server's `answer`, heard on `port` `now` (`clock`: the HAL's wall clock now): what to
    /// change, if it answers the request under way there. A lease is held from now for as long as
    /// it lasts, in place of another address held there before; a refusal drops what is held.
    pub fn answered(&mut self, port: u32, answer: &Answer, now: Instant, clock: Time) -> Vec<Change> {
        let asked = self.asked.get(&port);
        if asked.is_none_or(|a| a.xid != answer.xid || a.client.is_some_and(|c| c != answer.client)) {
            return Vec::new();
        }
        self.asked.remove(&port);
        let mut changes: Vec<Change> = Vec::new();
        let before = self.held.remove(&port);
        if !answer.leased {
            changes.extend(before.map(|b| Change::Drop { address: b.address, prefix: b.prefix }));
            return changes;
        }
        if let Some(before) = before.filter(|b| b.address != answer.address) {
            changes.push(Change::Drop { address: before.address, prefix: before.prefix });
        }
        let prefix = answer.prefix.filter(|p| (1..=30).contains(p)).unwrap_or(24);
        let seconds = answer.seconds.unwrap_or(UNSAID_LEASE).max(1);
        let lasts = Duration::from_secs(u64::from(seconds));
        let until = Time(clock.0 + jiff::SignedDuration::from_secs(i64::from(seconds)));
        let held = Held {
            address: answer.address,
            prefix,
            server: answer.server,
            renew_at: now + lasts / 2,
            ends: now + lasts,
            until,
        };
        changes.push(Change::Hold { address: held.address, prefix, seconds });
        self.held.insert(port, held);
        changes
    }

    /// What to drop `now`: each lease that ended, and at once each one on a port no longer listed
    /// that isn't `served`, in the LAN, any more.
    pub fn ended(&mut self, now: Instant, served: impl Fn(u32) -> bool) -> Vec<Change> {
        let gone: Vec<u32> = self
            .held
            .iter()
            .filter(|(port, held)| now >= held.ends || (!self.wanted.contains(port) && !served(**port)))
            .map(|(port, _)| *port)
            .collect();
        gone.into_iter()
            .filter_map(|port| self.held.remove(&port))
            .map(|held| Change::Drop { address: held.address, prefix: held.prefix })
            .collect()
    }

    /// Each address held whose lease hasn't ended `now` but that isn't among those on the bridge
    /// (`on_bridge`): something took it off, such as networkd as it configured the bridge again. It
    /// goes back for what is left of its lease.
    pub fn missing(&self, on_bridge: &[(Ipv4Addr, u8)], now: Instant) -> Vec<Change> {
        self.held
            .values()
            .filter(|held| !on_bridge.contains(&(held.address, held.prefix)))
            .filter_map(|held| {
                let left = held.ends.saturating_duration_since(now).as_secs();
                (left > 0).then_some(Change::Hold { address: held.address, prefix: held.prefix, seconds: left as u32 })
            })
            .collect()
    }

    /// Every address held, as the HAL reports it.
    pub fn report(&self) -> HeldAddresses {
        let addresses = self
            .held
            .iter()
            .map(|(port, held)| HeldAddress {
                port: *port,
                address: held.address.to_string(),
                prefix: held.prefix,
                until: held.until,
            })
            .collect();
        HeldAddresses { addresses }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: u32 = 3;

    fn ip(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    fn hw(text: &str) -> HardwareAddress {
        text.parse().unwrap()
    }

    /// The factory access point's offer on port 3, to the port's hardware address.
    fn offer() -> Offer {
        Offer {
            source: hw("02:00:00:00:00:31"),
            client: hw("02:00:00:00:00:04"),
            server: ip("192.168.1.1"),
            address: ip("192.168.1.152"),
            gateway: Some(ip("192.168.1.1")),
        }
    }

    fn offers() -> BTreeMap<u32, Offer> {
        [(PORT, offer())].into()
    }

    fn lease(xid: u32, leased: bool) -> Answer {
        Answer {
            leased,
            xid,
            client: hw("02:00:00:00:00:04"),
            server: ip("192.168.1.1"),
            address: ip("192.168.1.152"),
            prefix: Some(24),
            seconds: Some(120),
        }
    }

    fn clock() -> Time {
        Time("2030-01-01T10:00:00Z".parse().unwrap())
    }

    /// Asks `now`, each transaction numbered from 1.
    fn asks(holding: &mut Holding, offers: &BTreeMap<u32, Offer>, now: Instant) -> Vec<Ask> {
        let mut next = 0;
        holding.asks(
            offers,
            now,
            |_| Some(hw("02:00:00:00:00:04")),
            || {
                next += 1;
                next
            },
        )
    }

    /// Holding on port 3, leased at `start`.
    fn holding_at(start: Instant) -> Holding {
        let mut holding = Holding::default();
        holding.handed(&[PORT], true);
        asks(&mut holding, &offers(), start);
        holding.answered(PORT, &lease(1, true), start, clock());
        holding
    }

    #[test]
    fn on_a_listed_port_it_asks_for_the_address_offered_and_holds_it_for_as_long_as_the_lease_lasts() {
        let start = Instant::now();
        let mut holding = Holding::default();
        holding.handed(&[PORT], true);

        let asked = asks(&mut holding, &offers(), start);
        let again = asks(&mut holding, &offers(), start + Duration::from_secs(1));
        let changes = holding.answered(PORT, &lease(1, true), start + Duration::from_secs(1), clock());

        let ask = Ask { port: PORT, xid: 1, address: ip("192.168.1.152"), server: ip("192.168.1.1") };
        assert_eq!(asked, [ask]);
        assert_eq!(again, [], "an answer is awaited");
        assert_eq!(changes, [Change::Hold { address: ip("192.168.1.152"), prefix: 24, seconds: 120 }]);
        let held = HeldAddress {
            port: PORT,
            address: "192.168.1.152".into(),
            prefix: 24,
            until: Time("2030-01-01T10:02:00Z".parse().unwrap()),
        };
        assert_eq!(holding.report(), HeldAddresses { addresses: vec![held] });
    }

    #[test]
    fn nothing_is_asked_on_a_port_not_listed_nor_taken_from_an_answer_to_another_request() {
        let start = Instant::now();
        let mut holding = Holding::default();
        holding.handed(&[2], true);

        assert_eq!(asks(&mut holding, &offers(), start), []);
        assert_eq!(holding.answered(PORT, &lease(1, true), start, clock()), []);
        holding.handed(&[PORT], true);
        asks(&mut holding, &offers(), start);
        assert_eq!(holding.answered(PORT, &lease(7, true), start, clock()), [], "another transaction");
        assert!(holding.report().addresses.is_empty());
    }

    #[test]
    fn it_asks_again_at_half_the_lease_and_every_few_seconds_until_answered_while_the_port_is_listed() {
        let start = Instant::now();
        let mut holding = holding_at(start);

        assert_eq!(asks(&mut holding, &BTreeMap::new(), start + Duration::from_secs(59)), []);
        let renewal = asks(&mut holding, &BTreeMap::new(), start + Duration::from_secs(60));
        let soon = asks(&mut holding, &BTreeMap::new(), start + Duration::from_secs(62));
        let later = asks(&mut holding, &BTreeMap::new(), start + Duration::from_secs(65));

        assert_eq!(renewal.iter().map(|a| a.address).collect::<Vec<_>>(), [ip("192.168.1.152")], "with no offer heard");
        assert_eq!(soon, []);
        assert_eq!(later.len(), 1);
        let changes = holding.answered(PORT, &lease(later[0].xid, true), start + Duration::from_secs(65), clock());
        assert_eq!(changes, [Change::Hold { address: ip("192.168.1.152"), prefix: 24, seconds: 120 }]);
        assert_eq!(holding.ended(start + Duration::from_secs(150), |_| true), [], "the renewal moved its end");
    }

    #[test]
    fn once_the_port_isnt_listed_it_asks_no_more_and_drops_the_address_when_the_lease_ends() {
        let start = Instant::now();
        let mut holding = holding_at(start);
        holding.handed(&[], false);

        assert_eq!(asks(&mut holding, &offers(), start + Duration::from_secs(60)), []);
        assert_eq!(holding.ended(start + Duration::from_secs(119), |_| true), []);
        assert_eq!(holding.report().addresses.len(), 1, "kept meanwhile");
        let dropped = holding.ended(start + Duration::from_secs(120), |_| true);
        assert_eq!(dropped, [Change::Drop { address: ip("192.168.1.152"), prefix: 24 }]);
        assert!(holding.report().addresses.is_empty());
    }

    #[test]
    fn a_port_that_left_the_lan_drops_its_address_at_once_and_a_refusal_does_too() {
        let start = Instant::now();
        let mut left = holding_at(start);
        left.handed(&[], false);
        assert_eq!(left.ended(start, |_| false), [Change::Drop { address: ip("192.168.1.152"), prefix: 24 }]);

        let mut refused = holding_at(start);
        let asked = asks(&mut refused, &offers(), start + Duration::from_secs(60));
        let changes = refused.answered(PORT, &lease(asked[0].xid, false), start + Duration::from_secs(60), clock());
        assert_eq!(changes, [Change::Drop { address: ip("192.168.1.152"), prefix: 24 }]);
    }

    #[test]
    fn an_address_taken_off_the_bridge_goes_back_for_what_is_left_of_its_lease() {
        let start = Instant::now();
        let holding = holding_at(start);

        let on_bridge = [(ip("192.168.37.1"), 24)];

        assert_eq!(
            holding.missing(&on_bridge, start + Duration::from_secs(20)),
            [Change::Hold { address: ip("192.168.1.152"), prefix: 24, seconds: 100 }]
        );
        assert_eq!(holding.missing(&[(ip("192.168.1.152"), 24)], start), []);
    }
}
