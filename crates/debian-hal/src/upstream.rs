//! Upstream (pure): what each port sees upstream, folded into `upstream` observations.
//!
//! networkd runs a DHCP client on every port outside the LAN bridge. The lease each holds comes
//! from networkd's description of its links ([`crate::readback::networkd`]). A renewal resets
//! networkd's own timestamp of a lease, so the HAL keeps when it first got each lease itself: a
//! lease with the same address from the same server is the same lease, whenever it is seen again.
//!
//! A served port, in the LAN bridge, runs no DHCP client. There the HAL's probe asks for an
//! address and never takes it ([`crate::probe`]): an offer it heard is reported as that port's
//! lease, with the hardware address it came from, so the core names the other router, and before
//! Activate puts its warning on the device that sent it (#318). Nothing of it is configured on the
//! box, so no internet comes through it. The probe asks on a port while the HAL listens there
//! too ([`crate::listening`]), in or out of the bridge, so an offer heard then counts at once,
//! before networkd's client holds a lease.
//!
//! The DNS servers the WAN lease named ([`wan_dns`]) are what the resolver forwards to.
//!
//! Over each lease the HAL runs the internet check ([`crate::internet`]); its result is folded in
//! here too, with when it first passed over that lease. No check runs over an offer, which puts no
//! address on the box, so an offer never has internet.

use std::{collections::BTreeMap, net::Ipv4Addr};

use serde::{Deserialize, Serialize};
use wrenway_hal::{Time, Upstream, UpstreamLease};

use crate::{ports::Port, probe::Offer, readback::networkd};

/// Which lease a port holds: the same address from the same server is the same lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeaseId {
    pub address: Ipv4Addr,
    pub server: Option<Ipv4Addr>,
}

impl From<&networkd::Lease> for LeaseId {
    fn from(lease: &networkd::Lease) -> Self {
        LeaseId { address: lease.address, server: lease.server }
    }
}

/// A lease one port holds now, on its interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub port: u32,
    pub interface: String,
    pub lease: networkd::Lease,
    /// The DNS servers the lease named, in its order.
    pub dns: Vec<Ipv4Addr>,
}

/// The lease each of `ports` holds now, by networkd's `links`.
pub fn held(ports: &[Port], links: &[networkd::Link]) -> Vec<Held> {
    ports
        .iter()
        .filter_map(|port| {
            let interface = port.interface.as_ref()?;
            let link = links.iter().find(|l| &l.name == interface)?;
            Some(Held { port: port.number, interface: interface.clone(), lease: link.lease?, dns: link.dns.clone() })
        })
        .collect()
}

/// What the HAL knows of the lease each port holds, or last held: when it first got it, whether
/// the internet check passes over it now, and when it first passed. It is kept for the HAL's run,
/// and in its runtime directory across its restarts, so a core that connects again hears the same
/// times.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Obtained(BTreeMap<u32, First>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct First {
    address: Ipv4Addr,
    server: Option<Ipv4Addr>,
    obtained: Time,
    #[serde(default)]
    internet: bool,
    #[serde(default)]
    reached_internet: Option<Time>,
    /// How many checks have failed in a row.
    #[serde(default)]
    failed: u32,
}

/// How many checks in a row fail before the internet is down: one may be a lost packet.
pub const DOWN_AFTER: u32 = 3;

impl First {
    fn new(lease: LeaseId, now: Time) -> Self {
        First {
            address: lease.address,
            server: lease.server,
            obtained: now,
            internet: false,
            reached_internet: None,
            failed: 0,
        }
    }

    fn id(&self) -> LeaseId {
        LeaseId { address: self.address, server: self.server }
    }
}

impl Obtained {
    /// What each of `ports` sees upstream now, by networkd's `links` and the probe's `offers` (on
    /// the ports it asks on, by port number), at `now`, none of it `listened` yet: that is
    /// [`crate::listening::Listening::mark`]'s. A lease the HAL hasn't seen on its port before was
    /// obtained `now`, and has no internet until a check passes over it. A port that holds no lease
    /// now has no internet when its lease comes back, until the next check. A served port holds no
    /// lease: another router's offer stands for one there, though nothing of it is configured, so
    /// it never has internet. So does an offer on a port outside the bridge, until networkd's client
    /// holds a lease there.
    pub fn upstreams(
        &mut self,
        ports: &[Port],
        links: &[networkd::Link],
        offers: &BTreeMap<u32, Offer>,
        now: Time,
    ) -> Vec<Upstream> {
        let held = held(ports, links);
        ports
            .iter()
            .map(|port| {
                let leased =
                    held.iter().find(|h| h.port == port.number).map(|h| (LeaseId::from(&h.lease), h.lease.gateway));
                let offered = offers
                    .get(&port.number)
                    .map(|o| (LeaseId { address: o.address, server: Some(o.server) }, o.gateway));
                let Some((id, gateway)) = leased.or(offered) else {
                    if let Some(first) = self.0.get_mut(&port.number) {
                        first.internet = false;
                    }
                    return Upstream { port: port.number, lease: None, listened: false };
                };
                let first = self.0.entry(port.number).or_insert_with(|| First::new(id, now));
                if first.id() != id {
                    *first = First::new(id, now);
                }
                if leased.is_none() {
                    first.internet = false;
                }
                let lease = UpstreamLease {
                    address: id.address.to_string(),
                    gateway: gateway.map(|g| g.to_string()),
                    obtained: first.obtained,
                    internet: first.internet,
                    reached_internet: first.reached_internet,
                    // Who sent the offer the probe heard there: the device that hands out addresses.
                    server_hardware_address: offers.get(&port.number).map(|o| o.source.to_string()),
                };
                Upstream { port: port.number, lease: Some(lease), listened: false }
            })
            .collect()
    }

    /// The internet check over `lease` on `port` ended at `now`, and `passed` or not. A result for a
    /// lease the port no longer holds is dropped. The internet is there from the first check that passes,
    /// and gone from the [`DOWN_AFTER`]th in a row that fails. Says whether the port's internet changed.
    pub fn checked(&mut self, port: u32, lease: LeaseId, passed: bool, now: Time) -> bool {
        let Some(first) = self.0.get_mut(&port).filter(|f| f.id() == lease) else { return false };
        if passed && first.reached_internet.is_none() {
            first.reached_internet = Some(now);
        }
        first.failed = if passed { 0 } else { first.failed.saturating_add(1) };
        let internet = passed || (first.internet && first.failed < DOWN_AFTER);
        std::mem::replace(&mut first.internet, internet) != internet
    }

    /// Nobody checks the lines `which` names now: none of them is said to have internet.
    pub fn unchecked(&mut self, which: impl Fn(u32) -> bool) {
        self.0.iter_mut().filter(|(line, _)| which(**line)).for_each(|(_, first)| first.internet = false);
    }
}

/// The DNS servers the WAN lease named, by networkd's `links`: none when there is no WAN, its port
/// is unplugged, or it holds no lease. The resolver forwards to them.
pub fn wan_dns(ports: &[Port], wan: Option<u32>, links: &[networkd::Link]) -> Vec<Ipv4Addr> {
    let interface = ports.iter().find(|p| Some(p.number) == wan).and_then(|p| p.interface.as_ref());
    interface.and_then(|i| links.iter().find(|l| &l.name == i)).map(|l| l.dns.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::ports;

    #[test]
    fn the_resolver_forwards_to_the_dns_servers_of_the_wans_lease_only() {
        let isp: Ipv4Addr = "198.51.100.1".parse().unwrap();
        let mut unplugged = ports();
        unplugged[0].interface = None;

        assert_eq!(wan_dns(&ports(), Some(1), &recorded()), [isp]);
        let none: [Ipv4Addr; 0] = [];
        assert_eq!(wan_dns(&ports(), Some(3), &recorded()), none, "port 3 has no lease");
        assert_eq!(wan_dns(&ports(), None, &recorded()), none);
        assert_eq!(wan_dns(&unplugged, Some(1), &recorded()), none);
    }

    const STATUS: &str = include_str!("../testdata/networkctl-status.json");

    fn at(second: u32) -> Time {
        Time(format!("2030-01-01T10:00:{second:02}Z").parse().unwrap())
    }

    fn recorded() -> Vec<networkd::Link> {
        networkd::links(STATUS).unwrap()
    }

    fn no_offers() -> BTreeMap<u32, Offer> {
        BTreeMap::new()
    }

    /// Another router's offer, heard on a served port.
    fn offered(address: &str) -> Offer {
        let hw = |text: &str| text.parse().unwrap();
        Offer {
            source: hw("02:00:00:00:01:01"),
            client: hw("02:00:00:00:00:04"),
            server: "192.0.2.1".parse().unwrap(),
            address: address.parse().unwrap(),
            gateway: Some("192.0.2.1".parse().unwrap()),
        }
    }

    #[test]
    fn an_offer_on_a_served_port_is_its_lease_naming_its_servers_hardware_address_and_the_same_offer_again_keeps_its_time()
     {
        let mut obtained = Obtained::default();
        let offers = BTreeMap::from([(3, offered("192.0.2.150"))]);
        let elsewhere = BTreeMap::from([(3, offered("192.0.2.151"))]);

        let first = obtained.upstreams(&ports(), &recorded(), &offers, at(0));
        let again = obtained.upstreams(&ports(), &recorded(), &offers, at(10));
        let another = obtained.upstreams(&ports(), &recorded(), &elsewhere, at(20));

        let lease = UpstreamLease {
            address: "192.0.2.150".into(),
            gateway: Some("192.0.2.1".into()),
            obtained: at(0),
            internet: false,
            reached_internet: None,
            server_hardware_address: Some("02:00:00:00:01:01".into()),
        };
        assert_eq!(first[2], Upstream { port: 3, lease: Some(lease.clone()), listened: false });
        assert_eq!(again[2], Upstream { port: 3, lease: Some(lease), listened: false });
        assert_eq!(another[2].lease.as_ref().unwrap().obtained, at(20));
        assert_eq!(first[0].lease.as_ref().unwrap().address, "198.51.100.192", "port 1 keeps networkd's lease");
    }

    #[test]
    fn networkds_lease_comes_before_an_offer_on_the_same_port() {
        let offers = BTreeMap::from([(1, offered("192.0.2.150"))]);

        let upstreams = Obtained::default().upstreams(&ports(), &recorded(), &offers, at(0));

        assert_eq!(upstreams[0].lease.as_ref().unwrap().address, "198.51.100.192");
    }

    #[test]
    fn an_offer_never_has_internet_even_over_a_lease_that_once_passed() {
        let mut obtained = Obtained::default();
        let offers = BTreeMap::from([(3, offered("192.0.2.150"))]);
        obtained.upstreams(&ports(), &recorded(), &offers, at(0));
        let id = LeaseId { address: "192.0.2.150".parse().unwrap(), server: Some("192.0.2.1".parse().unwrap()) };
        obtained.checked(3, id, true, at(1));

        let after = obtained.upstreams(&ports(), &recorded(), &offers, at(2));

        assert!(!after[2].lease.as_ref().unwrap().internet);
    }

    #[test]
    fn the_lease_networkd_holds_on_a_port_is_reported_with_its_gateway_and_no_internet_yet() {
        let upstreams = Obtained::default().upstreams(&ports(), &recorded(), &no_offers(), at(0));

        let lease = UpstreamLease {
            address: "198.51.100.192".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: at(0),
            internet: false,
            reached_internet: None,
            server_hardware_address: None,
        };
        assert_eq!(
            upstreams,
            [
                Upstream { port: 1, lease: Some(lease), listened: false },
                Upstream { port: 2, lease: None, listened: false },
                Upstream { port: 3, lease: None, listened: false }
            ]
        );
    }

    #[test]
    fn the_same_lease_seen_again_keeps_when_it_was_first_obtained_even_after_a_gap() {
        let mut obtained = Obtained::default();
        let links = recorded();
        let mut gone = links.clone();
        gone[1].lease = None;

        obtained.upstreams(&ports(), &links, &no_offers(), at(0));
        let renewed = obtained.upstreams(&ports(), &links, &no_offers(), at(30));
        obtained.upstreams(&ports(), &gone, &no_offers(), at(40));
        let again = obtained.upstreams(&ports(), &links, &no_offers(), at(50));

        assert_eq!(renewed[0].lease.as_ref().unwrap().obtained, at(0));
        assert_eq!(again[0].lease.as_ref().unwrap().obtained, at(0));
    }

    #[test]
    fn another_address_or_another_server_is_a_new_lease() {
        let mut obtained = Obtained::default();
        let links = recorded();
        let mut readdressed = links.clone();
        readdressed[1].lease.as_mut().unwrap().address = "198.51.100.150".parse().unwrap();
        let mut elsewhere = links.clone();
        elsewhere[1].lease.as_mut().unwrap().server = Some("198.51.100.2".parse().unwrap());

        obtained.upstreams(&ports(), &links, &no_offers(), at(0));
        let new_address = obtained.upstreams(&ports(), &readdressed, &no_offers(), at(10));
        let new_server = obtained.upstreams(&ports(), &elsewhere, &no_offers(), at(20));

        assert_eq!(new_address[0].lease.as_ref().unwrap().obtained, at(10));
        assert_eq!(new_server[0].lease.as_ref().unwrap().obtained, at(20));
    }

    #[test]
    fn a_port_unplugged_now_sees_nothing_and_the_times_kept_survive_a_round_trip_through_json() {
        let mut obtained = Obtained::default();
        obtained.upstreams(&ports(), &recorded(), &no_offers(), at(0));
        let mut unplugged = ports();
        unplugged[0].interface = None;

        let kept: Obtained = serde_json::from_str(&serde_json::to_string(&obtained).unwrap()).unwrap();

        assert_eq!(obtained.clone().upstreams(&unplugged, &recorded(), &no_offers(), at(5))[0].lease, None);
        assert_eq!(kept, obtained);
    }

    fn wp1() -> LeaseId {
        LeaseId { address: "198.51.100.192".parse().unwrap(), server: Some("198.51.100.1".parse().unwrap()) }
    }

    fn internet(upstreams: &[Upstream]) -> (bool, Option<Time>) {
        let lease = upstreams[0].lease.as_ref().unwrap();
        (lease.internet, lease.reached_internet)
    }

    #[test]
    fn each_port_with_a_lease_is_held_on_its_interface_with_the_dns_servers_the_lease_named() {
        let held = held(&ports(), &recorded());

        assert_eq!(held.len(), 1);
        assert_eq!((held[0].port, held[0].interface.as_str()), (1, "wp1"));
        assert_eq!(LeaseId::from(&held[0].lease), wp1());
        assert_eq!(held[0].dns, ["198.51.100.1".parse::<Ipv4Addr>().unwrap()]);
    }

    #[test]
    fn a_check_that_passes_brings_internet_and_when_it_first_passed_which_stays_until_three_in_a_row_fail() {
        let mut obtained = Obtained::default();
        obtained.upstreams(&ports(), &recorded(), &no_offers(), at(0));

        let passed = obtained.checked(1, wp1(), true, at(3));
        let up = obtained.upstreams(&ports(), &recorded(), &no_offers(), at(4));
        let passed_again = obtained.checked(1, wp1(), true, at(33));
        let once = [obtained.checked(1, wp1(), false, at(38)), obtained.checked(1, wp1(), true, at(39))];
        let twice = [40, 41].map(|second| obtained.checked(1, wp1(), false, at(second)));
        let still_up = obtained.upstreams(&ports(), &recorded(), &no_offers(), at(42));
        let failed = obtained.checked(1, wp1(), false, at(43));
        let down = obtained.upstreams(&ports(), &recorded(), &no_offers(), at(44));

        assert_eq!((passed, passed_again, failed), (true, false, true), "whether the internet changed");
        assert_eq!((once, twice), ([false; 2], [false; 2]), "a check that fails now and then is a lost packet");
        assert_eq!(internet(&up), (true, Some(at(3))));
        assert_eq!(internet(&still_up), (true, Some(at(3))));
        assert_eq!(internet(&down), (false, Some(at(3))));
    }

    #[test]
    fn a_result_for_a_lease_the_port_no_longer_holds_is_dropped_and_a_new_lease_starts_without_internet() {
        let mut obtained = Obtained::default();
        let links = recorded();
        let mut readdressed = links.clone();
        readdressed[1].lease.as_mut().unwrap().address = "198.51.100.150".parse().unwrap();
        obtained.upstreams(&ports(), &links, &no_offers(), at(0));
        obtained.checked(1, wp1(), true, at(1));

        let new_lease = obtained.upstreams(&ports(), &readdressed, &no_offers(), at(10));
        let late = obtained.checked(1, wp1(), true, at(11));

        assert_eq!(internet(&new_lease), (false, None));
        assert!(!late);
        assert_eq!(internet(&obtained.upstreams(&ports(), &readdressed, &no_offers(), at(12))), (false, None));
    }

    #[test]
    fn a_lease_back_after_a_gap_keeps_when_it_first_reached_the_internet_but_waits_for_a_check() {
        let mut obtained = Obtained::default();
        let links = recorded();
        let mut gone = links.clone();
        gone[1].lease = None;
        obtained.upstreams(&ports(), &links, &no_offers(), at(0));
        obtained.checked(1, wp1(), true, at(1));

        obtained.upstreams(&ports(), &gone, &no_offers(), at(10));
        let back = obtained.upstreams(&ports(), &links, &no_offers(), at(20));
        let kept: Obtained = serde_json::from_str(&serde_json::to_string(&obtained).unwrap()).unwrap();

        assert_eq!(internet(&back), (false, Some(at(1))));
        assert_eq!(kept, obtained, "kept across the HAL's restarts");
    }
}
