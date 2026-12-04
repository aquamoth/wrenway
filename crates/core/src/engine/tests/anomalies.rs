//! The engine's tests: the anomalies, as what the HAL observes brings them and takes them away.

use super::*;

const TABLET: &str = "02:00:00:00:00:01";

/// The anomalies the owner hasn't accepted, by id.
fn open(engine: &Engine) -> Vec<String> {
    engine.anomalies().unwrap().into_iter().filter(|a| !a.spec.accepted).map(|a| a.id).collect()
}

/// Every set of anomalies clients heard on `live` so far.
fn heard_anomalies(live: &mut tokio::sync::broadcast::Receiver<Changed>) -> Vec<Vec<String>> {
    std::iter::from_fn(|| live.try_recv().ok())
        .filter_map(|c| match c {
            Changed::Anomalies(anomalies) => Some(anomalies.into_iter().map(|a| a.id).collect()),
            _ => None,
        })
        .collect()
}

/// The tablet gets a lease at `ip_address`.
fn leased_at(ip_address: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: TABLET.into(),
        ip_address: ip_address.into(),
        hostname: Some("tablet".into()),
    })
}

#[tokio::test]
pub(super) async fn a_freshly_trusted_switch_has_no_no_group_vlan_until_a_device_on_it_comes_online_unasked() {
    let (engine, _, _) = a_tablet_behind_a_reported_switch().await;
    assert_eq!(open(&engine), Vec::<String>::new(), "the tablet was on it before it was trusted");
    let mut live = engine.subscribe();

    engine.observed(presence(TABLET, true)).await.unwrap();

    assert_eq!(open(&engine), ["no_group_vlan:1"], "the tablet came online, and the switch never asked RADIUS");
    assert_eq!(heard_anomalies(&mut live), [["no_group_vlan:1"]]);
    let switch = engine.store().seen_infrastructure().unwrap().pop().unwrap();
    assert!(switch.connected_unasked.is_some(), "the store keeps it, so a restarted core knows it");

    engine.observed(presence(TABLET, false)).await.unwrap();
    engine.observed(presence(TABLET, true)).await.unwrap();
    assert_eq!(open(&engine), ["no_group_vlan:1"], "it stays, though the tablet comes and goes");
}

#[tokio::test]
pub(super) async fn a_new_lease_on_it_shows_it_too_but_a_renewal_doesnt() {
    let (engine, _, _) = a_tablet_behind_a_reported_switch().await;

    engine.observed(leased_at("192.0.2.10")).await.unwrap();
    assert_eq!(open(&engine), Vec::<String>::new(), "the same address again: a renewal");

    engine.observed(leased_at("192.0.2.11")).await.unwrap();
    assert_eq!(open(&engine), ["no_group_vlan:1"]);
}

#[tokio::test]
pub(super) async fn a_switch_that_asked_radius_never_has_it() {
    let (engine, _, _) = a_tablet_behind_a_reported_switch().await;
    engine.observed(the_switch_asked_radius()).await.unwrap();

    engine.observed(presence(TABLET, true)).await.unwrap();
    engine.observed(leased_at("192.0.2.11")).await.unwrap();

    assert_eq!(open(&engine), Vec::<String>::new());
}

#[tokio::test]
pub(super) async fn the_first_radius_request_from_a_switch_has_clients_hear_its_anomaly_gone() {
    let (engine, _, _) = a_tablet_behind_a_reported_switch().await;
    engine.observed(presence(TABLET, true)).await.unwrap();
    assert_eq!(open(&engine), ["no_group_vlan:1"], "the tablet is on the LAN untagged behind it");
    let mut live = engine.subscribe();

    engine.observed(the_switch_asked_radius()).await.unwrap();

    assert_eq!(open(&engine), Vec::<String>::new());
    assert_eq!(heard_anomalies(&mut live), [Vec::<String>::new()]);
    engine.observed(the_switch_asked_radius()).await.unwrap();
    assert!(live.try_recv().is_err(), "a later request changes nothing");
}

#[tokio::test]
pub(super) async fn a_device_coming_online_on_the_routers_own_port_shows_nothing() {
    let (engine, _) = connected_engine().await;
    engine.observed(lease(TABLET, "tablet")).await.unwrap();
    engine.observed(heard(&[(TABLET, 2)])).await.unwrap();

    engine.observed(presence(TABLET, true)).await.unwrap();

    assert_eq!(open(&engine), Vec::<String>::new());
}
