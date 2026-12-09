//! Listening (pure): which ports the HAL has listened on long enough to tell whether another router
//! is there, as each port's `upstream` reports it (`listened`).
//!
//! A port's listening starts when the HAL first sees its link up, and ends [`LISTEN_FOR`] later. A
//! port whose link goes down is listened on again from the start once it is back. Meanwhile two
//! things ask for an address on it: networkd's DHCP client, since until Activate the core serves no
//! port that hasn't been listened on, so it is outside the bridge, and the probe, every
//! [`ASK_EVERY`] ([`crate::probe`]). An answer is reported as the port's lease at once.
//!
//! [`LISTEN_FOR`] is twice what the slowest common DHCP server takes to answer: dnsmasq, which most
//! home routers run, pings an address for three seconds before it first offers it, and answers a
//! DISCOVER that comes after. The probe asks every second so that one does.
//!
//! A link the HAL drops itself, when the LAN moves ([`crate::converge::bounce`]), is no link going
//! down: nobody touched the cable, so the port stays listened on, and the core keeps serving it.
//! That holds until a while after the HAL brings the link up again ([`CARRIER_BACK_WITHIN`]); a link
//! still down then went down for real.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use wrenway_hal::Upstream;

/// How long the HAL listens on a port, from when its link comes up, before it reports the port
/// `listened`.
pub const LISTEN_FOR: Duration = Duration::from_secs(6);

/// How often the probe asks on a port while the HAL listens there.
pub const ASK_EVERY: Duration = Duration::from_secs(1);

/// How long a NIC may take to see its carrier again once the HAL brings its link up: an Ethernet
/// link negotiates its speed first, which takes a few seconds.
pub const CARRIER_BACK_WITHIN: Duration = Duration::from_secs(5);

/// Which ports' links are up, since when, and which links the HAL drops itself.
#[derive(Debug, Clone, Default)]
pub struct Listening {
    /// When the HAL first saw each port's link up, for the ports whose link is up.
    since: BTreeMap<u32, Instant>,
    /// The ports whose link the HAL drops itself, each until when its link down is the HAL's own.
    bounced: BTreeMap<u32, Instant>,
}

impl Listening {
    /// Each port's link, up or not, as the HAL sees it `now`. Says whether a port's link came up,
    /// so that the probe asks there at once.
    pub fn links(&mut self, links: impl IntoIterator<Item = (u32, bool)>, now: Instant) -> bool {
        self.bounced.retain(|_, until| now < *until);
        let mut came_up = false;
        for (port, up) in links {
            if !up {
                if !self.bounced.contains_key(&port) {
                    self.since.remove(&port);
                }
            } else if let std::collections::btree_map::Entry::Vacant(since) = self.since.entry(port) {
                since.insert(now);
                came_up = true;
            }
        }
        came_up
    }

    /// The HAL drops the links of `ports` itself, and brings them up again: until `until`, a link
    /// down there is its own.
    pub fn bounced(&mut self, ports: impl IntoIterator<Item = u32>, until: Instant) {
        self.bounced.extend(ports.into_iter().map(|port| (port, until)));
    }

    /// Whether the HAL has listened on `port` for [`LISTEN_FOR`] by `now`, with its link up all the
    /// while.
    pub fn listened(&self, port: u32, now: Instant) -> bool {
        self.since.get(&port).is_some_and(|since| now.saturating_duration_since(*since) >= LISTEN_FOR)
    }

    /// The ports the HAL is listening on `now`: their link is up, and they haven't been listened on
    /// long enough yet.
    pub fn listening(&self, now: Instant) -> Vec<u32> {
        self.since.keys().copied().filter(|port| !self.listened(*port, now)).collect()
    }

    /// The ports whose link is up.
    pub fn up(&self) -> Vec<u32> {
        self.since.keys().copied().collect()
    }
    /// Marks each of `upstreams` `listened`, or not, as of `now`.
    pub fn mark(&self, upstreams: &mut [Upstream], now: Instant) {
        for upstream in upstreams {
            upstream.listened = self.listened(upstream.port, now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_listened_on_once_its_link_has_been_up_long_enough() {
        let start = Instant::now();
        let mut listening = Listening::default();

        assert!(listening.links([(1, true), (2, false)], start), "port 1 came up");
        assert!(!listening.links([(1, true), (2, false)], start + ASK_EVERY), "nothing new");

        assert!(!listening.listened(1, start + LISTEN_FOR - ASK_EVERY));
        assert_eq!(listening.listening(start + ASK_EVERY), [1]);
        assert!(listening.listened(1, start + LISTEN_FOR));
        assert!(listening.listening(start + LISTEN_FOR).is_empty());
        assert!(!listening.listened(2, start + LISTEN_FOR * 2), "port 2 has no link");
        assert_eq!(listening.up(), [1]);
    }

    #[test]
    fn a_port_whose_link_went_down_is_listened_on_again_from_the_start() {
        let start = Instant::now();
        let mut listening = Listening::default();
        listening.links([(1, true)], start);

        listening.links([(1, false)], start + LISTEN_FOR);
        assert!(!listening.listened(1, start + LISTEN_FOR));
        assert!(listening.up().is_empty());
        let back = start + LISTEN_FOR * 2;
        assert!(listening.links([(1, true)], back), "it came up again");

        assert!(!listening.listened(1, back + LISTEN_FOR - ASK_EVERY));
        assert!(listening.listened(1, back + LISTEN_FOR));
    }

    #[test]
    fn each_upstream_says_whether_its_port_has_been_listened_on() {
        let start = Instant::now();
        let mut listening = Listening::default();
        listening.links([(1, true)], start);
        listening.links([(2, true)], start + ASK_EVERY);
        let mut upstreams: Vec<Upstream> =
            (1..=3).map(|port| Upstream { port, lease: None, listened: false }).collect();

        listening.mark(&mut upstreams, start + LISTEN_FOR);

        assert_eq!(upstreams.iter().map(|u| u.listened).collect::<Vec<_>>(), [true, false, false]);
    }

    #[test]
    fn a_link_the_hal_drops_itself_stays_listened_on_unless_it_is_still_down_after() {
        let start = Instant::now();
        let mut listening = Listening::default();
        listening.links([(1, true), (2, true)], start);
        let bounce = start + LISTEN_FOR;
        let until = bounce + Duration::from_secs(7);

        listening.bounced([1, 2], until);
        listening.links([(1, false), (2, false)], bounce);
        let back = listening.links([(1, true), (2, false)], bounce + Duration::from_secs(3));

        assert!(!back, "port 1 never went down, as far as listening goes");
        assert!(listening.listened(1, bounce + Duration::from_secs(3)));
        assert!(listening.listened(2, bounce + Duration::from_secs(3)), "port 2's carrier may come yet");
        listening.links([(1, true), (2, false)], until);
        assert!(listening.listened(1, until));
        assert!(!listening.listened(2, until), "port 2 went down for real");
        listening.links([(1, false)], until + ASK_EVERY);
        assert!(!listening.listened(1, until + ASK_EVERY), "a later link down is one");
    }
}
