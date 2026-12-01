//! Upstream (pure): what each port sees upstream, folded into `upstream` observations.
//!
//! networkd runs a DHCP client on every port outside the LAN bridge. The lease each holds comes
//! from networkd's description of its links ([`crate::readback::networkd`]). A renewal resets
//! networkd's own timestamp of a lease, so the HAL keeps when it first got each lease itself: a
//! lease with the same address from the same server is the same lease, whenever it is seen again.
//!
//! The DNS servers the WAN lease named ([`wan_dns`]) are what the resolver forwards to.
//!
//! The internet check over each lease, and the probe on bridged ports, come later; until then a
//! lease never reports internet.

use std::{collections::BTreeMap, net::Ipv4Addr};

use serde::{Deserialize, Serialize};
use wrenway_hal::{Time, Upstream, UpstreamLease};

use crate::{ports::Port, readback::networkd};

/// When the HAL first got the lease each port holds, or last held. It is kept for the HAL's run,
/// and in its runtime directory across its restarts, so a core that connects again hears the same
/// times.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Obtained(BTreeMap<u32, First>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct First {
    address: Ipv4Addr,
    server: Option<Ipv4Addr>,
    obtained: Time,
}

impl Obtained {
    /// What each of `ports` sees upstream now, by networkd's `links`, at `now`. A lease the HAL
    /// hasn't seen on its port before was obtained `now`.
    pub fn upstreams(&mut self, ports: &[Port], links: &[networkd::Link], now: Time) -> Vec<Upstream> {
        ports
            .iter()
            .map(|port| {
                let lease = port
                    .interface
                    .as_ref()
                    .and_then(|interface| links.iter().find(|l| &l.name == interface))
                    .and_then(|link| link.lease);
                let lease = lease.map(|lease| {
                    let first = self.0.entry(port.number).or_insert(First {
                        address: lease.address,
                        server: lease.server,
                        obtained: now,
                    });
                    if (first.address, first.server) != (lease.address, lease.server) {
                        *first = First { address: lease.address, server: lease.server, obtained: now };
                    }
                    UpstreamLease {
                        address: lease.address.to_string(),
                        gateway: lease.gateway.map(|g| g.to_string()),
                        obtained: first.obtained,
                        internet: false,
                        reached_internet: None,
                    }
                });
                Upstream { port: port.number, lease }
            })
            .collect()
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

    #[test]
    fn the_lease_networkd_holds_on_a_port_is_reported_with_its_gateway_and_no_internet_yet() {
        let upstreams = Obtained::default().upstreams(&ports(), &recorded(), at(0));

        let lease = UpstreamLease {
            address: "198.51.100.192".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: at(0),
            internet: false,
            reached_internet: None,
        };
        assert_eq!(
            upstreams,
            [
                Upstream { port: 1, lease: Some(lease) },
                Upstream { port: 2, lease: None },
                Upstream { port: 3, lease: None }
            ]
        );
    }

    #[test]
    fn the_same_lease_seen_again_keeps_when_it_was_first_obtained_even_after_a_gap() {
        let mut obtained = Obtained::default();
        let links = recorded();
        let mut gone = links.clone();
        gone[1].lease = None;

        obtained.upstreams(&ports(), &links, at(0));
        let renewed = obtained.upstreams(&ports(), &links, at(30));
        obtained.upstreams(&ports(), &gone, at(40));
        let again = obtained.upstreams(&ports(), &links, at(50));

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

        obtained.upstreams(&ports(), &links, at(0));
        let new_address = obtained.upstreams(&ports(), &readdressed, at(10));
        let new_server = obtained.upstreams(&ports(), &elsewhere, at(20));

        assert_eq!(new_address[0].lease.as_ref().unwrap().obtained, at(10));
        assert_eq!(new_server[0].lease.as_ref().unwrap().obtained, at(20));
    }

    #[test]
    fn a_port_unplugged_now_sees_nothing_and_the_times_kept_survive_a_round_trip_through_json() {
        let mut obtained = Obtained::default();
        obtained.upstreams(&ports(), &recorded(), at(0));
        let mut unplugged = ports();
        unplugged[0].interface = None;

        let kept: Obtained = serde_json::from_str(&serde_json::to_string(&obtained).unwrap()).unwrap();

        assert_eq!(obtained.clone().upstreams(&unplugged, &recorded(), at(5))[0].lease, None);
        assert_eq!(kept, obtained);
    }
}
