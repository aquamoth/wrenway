//! The speed tests clients see (#417, pure): the internet's, then each switch's and access point's the
//! router trusts, with whether it can be measured now, and the speed of the ports on the way.

use std::collections::BTreeMap;

use crate::{
    adoption::Catalog,
    observations::Ports,
    resources::{
        AdoptionState, INTERNET, Infrastructure, LinkSource, SPEED_SERVER, SpeedResult, SpeedRun, SpeedTest,
        SpeedTestCannot, SpeedTestStatus,
    },
    state::{InfrastructureId, InfrastructureKind, State},
    wiring::{Wiring, appliance},
};

/// What is known of the speed tests, each by its id: the last results, which the store keeps, and the
/// rest in memory only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpeedTests {
    pub results: BTreeMap<String, SpeedResult>,
    pub runs: BTreeMap<String, SpeedRun>,
    pub failures: BTreeMap<String, String>,
}

/// Every speed test, the internet's first.
pub fn speed_tests(
    state: &State,
    ports: Option<&Ports>,
    items: &[Infrastructure],
    wiring: &Wiring,
    catalog: &Catalog,
    tests: &SpeedTests,
) -> Vec<SpeedTest> {
    let test = |id: &str, server, port_mbps, cannot| SpeedTest {
        id: id.into(),
        status: SpeedTestStatus {
            server,
            port_mbps,
            cannot,
            run: tests.runs.get(id).copied(),
            last: tests.results.get(id).copied(),
            failure: tests.failures.get(id).cloned(),
        },
    };
    // Over whichever the internet goes now, a phone too.
    let wan = super::line(state, ports);
    let leased = wan.is_some_and(|line| ports.is_some_and(|p| p.all_leases().contains_key(&line)));
    let wan_mbps = wan.and_then(|port| ports?.speeds.get(&port)?.speed_mbps);
    let internet =
        test(INTERNET, Some(SPEED_SERVER.into()), wan_mbps, (!leased).then_some(SpeedTestCannot::NoInternet));
    let nodes = items
        .iter()
        .filter(|item| matches!(item.spec.kind, InfrastructureKind::Switch | InfrastructureKind::AccessPoint))
        .filter(|item| item.status.shown && item.spec.trusted == Some(true) && item.spec.black_hole != Some(true))
        .map(|item| test(&item.id.0, None, slowest_port(wiring, &item.id), cannot(item, catalog)));
    std::iter::once(internet).chain(nodes).collect()
}

/// Why `item` can't be measured now, if it can't.
fn cannot(item: &Infrastructure, catalog: &Catalog) -> Option<SpeedTestCannot> {
    let adopted = item.status.adoption.as_ref().is_some_and(|a| a.state == AdoptionState::Adopted);
    if !catalog.serves_speed_test(item.status.model.as_deref()) {
        Some(SpeedTestCannot::Model)
    } else if !adopted {
        Some(SpeedTestCannot::NotAdopted)
    } else if !item.status.online {
        Some(SpeedTestCannot::Offline)
    } else {
        None
    }
}

/// The slowest speed told on the cables from the router to `id`, in Mbit/s; `None` where none tells, no
/// link reaches it, or one on the way is Wi-Fi.
fn slowest_port(wiring: &Wiring, id: &InfrastructureId) -> Option<u32> {
    let mut slowest: Option<u32> = None;
    let mut at = id;
    // A way up is never longer than there are links.
    for _ in 0..=wiring.links.len() {
        if *at == appliance() {
            return slowest;
        }
        let link = wiring.links.iter().find(|l| l.ends[1].item == *at)?;
        if link.source == LinkSource::WifiClient {
            return None;
        }
        slowest = slowest.into_iter().chain(link.speed_mbps).min();
        at = &link.ends[0].item;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resources::ItemPort, wiring::Link};

    fn link(near: &str, far: &str, source: LinkSource, speed_mbps: Option<u32>) -> Link {
        let end = |item: &str| ItemPort { item: InfrastructureId(item.into()), port: Some(1) };
        Link { ends: [end(near), end(far)], source, speed_mbps, both_can_mbps: None, signal_dbm: None }
    }

    #[test]
    fn a_port_speed_is_the_slowest_on_the_way_and_none_over_wifi() {
        let wiring = Wiring {
            links: vec![
                link("appliance", "1", LinkSource::BoxPort, Some(1000)),
                link("1", "2", LinkSource::Lldp, Some(100)),
                link("2", "3", LinkSource::Lldp, Some(2500)),
                link("2", "4", LinkSource::Lldp, None),
                link("3", "5", LinkSource::WifiClient, None),
            ],
            ..Wiring::default()
        };
        let slowest = |id: &str| slowest_port(&wiring, &InfrastructureId(id.into()));

        assert_eq!(slowest("1"), Some(1000));
        assert_eq!(slowest("3"), Some(100), "behind a slow cable");
        assert_eq!(slowest("4"), Some(100), "as far as anyone tells");
        assert_eq!(slowest("5"), None, "over Wi-Fi");
        assert_eq!(slowest("6"), None, "no link reaches it");
    }
}
