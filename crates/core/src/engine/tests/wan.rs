//! The engine's tests: the WAN.

use super::*;

pub(super) fn at(minute: u32) -> Time {
    Time(format!("2030-01-01T10:{minute:02}:00Z").parse().unwrap())
}

/// Port `port` has a lease, obtained at minute `obtained` by the HAL's clock, that first
/// reached the internet at minute `reached`, if it has, with the internet up now or not.
pub(super) fn upstream(port: u32, obtained: u32, reached: Option<u32>, internet: bool) -> Observation {
    Observation::upstream(Upstream {
        port,
        lease: Some(UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: at(obtained),
            internet,
            reached_internet: reached.map(at),
            server_hardware_address: None,
        }),
        listened: true,
    })
}

/// The cable on `port` was pulled.
pub(super) fn unplugged(port: u32) -> Observation {
    Observation::upstream(Upstream { port, lease: None, listened: false })
}

/// The HAL has listened on `port` long enough, and nothing there hands out addresses.
pub(super) fn quiet(port: u32) -> Observation {
    Observation::upstream(Upstream { port, lease: None, listened: true })
}

/// The HAL has listened on every port of the box.
pub(super) async fn listened_on_every_port(engine: &Engine) {
    for port in BOX {
        engine.observed(quiet(*port)).await.unwrap();
    }
}

pub(super) fn wan_port(mock: &MockHal) -> Option<u32> {
    mock.networks().expect("the HAL was handed the networks").wan
}

#[tokio::test]
pub(super) async fn until_a_hal_connects_and_while_it_is_away_the_wan_is_being_checked() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    assert!(engine.wans().unwrap()[0].status.checking, "no HAL has connected yet");

    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    assert!(!engine.wans().unwrap()[0].status.checking);

    let mut live = engine.subscribe();
    engine.disconnected().await;
    let wan = &engine.wans().unwrap()[0];
    assert!(wan.status.checking, "the HAL went away");
    assert_eq!((wan.spec.port, &wan.status.lease, wan.status.internet), (None, &None, false));
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");
}

#[tokio::test]
pub(super) async fn with_no_lease_on_any_port_the_hal_is_handed_no_wan() {
    let (engine, mock) = connected_engine().await;

    assert_eq!(wan_port(&mock), None);
    let wans = engine.wans().unwrap();
    assert_eq!(wans.len(), 1, "wans is a collection with one item");
    assert_eq!(wans[0].spec.port, None);
    assert_eq!(wans[0].status.lease, None);
    assert!(!wans[0].status.internet);
    assert!(!wans[0].status.checking);
}

#[tokio::test]
pub(super) async fn a_port_with_a_lease_but_no_internet_is_the_wan() {
    let (engine, mock) = connected_engine().await;

    engine.observed(upstream(2, 0, None, false)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(2));
    let wan = &engine.wans().unwrap()[0];
    assert_eq!(wan.spec.port, Some(2));
    assert_eq!(
        wan.status.lease,
        Some(WanLease { address: "198.51.100.102".into(), gateway: Some("198.51.100.1".into()) })
    );
    assert!(!wan.status.internet);
}

#[tokio::test]
pub(super) async fn the_hals_times_pick_the_wan_whatever_order_the_reports_arrive_in() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();

    // As after a restart: port 2 reached the internet first, but port 1 is reported first.
    engine.observed(upstream(1, 0, Some(9), true)).await.unwrap();
    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(2));
    assert_eq!(mock.calls().iter().filter(|c| **c == Call::Now).count(), 0, "the core stamped nothing");
}

#[tokio::test]
pub(super) async fn the_internet_arriving_on_another_port_moves_the_wan_and_a_dropped_line_does_not() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(1, 0, None, false)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(1), "the first port that got a lease");

    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(2), "the first to reach the internet, at once");
    assert!(engine.wans().unwrap()[0].status.internet);

    // The modem's line drops: the cable is where it was, so the WAN stays, without internet.
    engine.observed(upstream(2, 5, Some(6), false)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(2));
    assert!(!engine.wans().unwrap()[0].status.internet);
}

#[tokio::test]
pub(super) async fn moving_the_cable_to_another_port_moves_the_wan() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();

    engine.observed(unplugged(1)).await.unwrap();
    assert_eq!(wan_port(&mock), None);
    assert_eq!(engine.wans().unwrap()[0].status.lease, None);

    engine.observed(upstream(2, 3, Some(3), true)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(2));
}

#[tokio::test]
pub(super) async fn a_change_to_the_wan_is_announced_and_a_report_that_changes_nothing_is_not() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    engine.observed(upstream(2, 0, None, false)).await.unwrap();
    let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
    assert_eq!(wan, engine.wans().unwrap()[0]);
    let Ok(Changed::Infrastructure(router)) = live.try_recv() else { panic!("the router was announced") };
    assert!(router.status.ports.iter().any(|p| p.port == 2 && p.wan), "its port 2 is the WAN's now");
    let Ok(Changed::SpeedTests(tests)) = live.try_recv() else { panic!("the internet can be measured now") };
    assert_eq!(tests[0].status.cannot, None);

    engine.observed(upstream(2, 0, None, false)).await.unwrap();
    assert!(live.try_recv().is_err(), "nothing was announced");

    engine.observed(upstream(2, 0, Some(1), true)).await.unwrap();
    let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
    assert!(wan.status.internet);
}

#[tokio::test]
pub(super) async fn a_hal_that_connects_again_runs_the_check_again() {
    let (engine, _first) = connected_engine().await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    engine.disconnected().await;

    // While the cable moves, no HAL is there to see it; the next HAL reports what is there now.
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();
    assert_eq!(wan_port(&second), None, "what the first HAL saw is forgotten");
    engine.observed(upstream(2, 5, Some(5), true)).await.unwrap();

    assert_eq!(wan_port(&second), Some(2));
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(2));
}

// ---- the WAN, set by hand ----

pub(super) fn by_hand(port: u32) -> WanSpecPatch {
    WanSpecPatch { port: Some(Some(port)), ..WanSpecPatch::default() }
}

/// The owner made port 1 the WAN, with no lease on it.
pub(super) async fn the_wan_is_port_1(engine: &Engine) {
    engine.update_wan(&WanId::first(), &by_hand(1), None, None).await.unwrap();
}

#[tokio::test]
pub(super) async fn the_owner_can_make_a_port_with_no_lease_the_wan() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    let mut live = engine.subscribe();

    let wan = engine.update_wan(&WanId::first(), &by_hand(4), None, None).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4));
    assert_eq!(wan.spec.port, Some(4));
    assert_eq!((&wan.status.lease, wan.status.internet), (&None, false), "port 4 has no lease");
    assert_eq!(engine.wans().unwrap()[0], wan);
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan));
    let Ok(Changed::Infrastructure(router)) = live.try_recv() else { panic!("the router was announced") };
    assert!(router.status.ports.iter().any(|p| p.port == 4 && p.wan), "its port 4 is the WAN's now");
}

#[tokio::test]
pub(super) async fn a_hand_choice_is_not_overridden_by_a_later_lease_on_another_port() {
    let (engine, mock) = connected_engine().await;
    engine.update_wan(&WanId::first(), &by_hand(4), None, None).await.unwrap();

    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4));
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4));
}

#[tokio::test]
pub(super) async fn choosing_the_port_the_appliance_picked_keeps_it_when_another_port_reaches_the_internet() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(1, 0, None, false)).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(1), None, None).await.unwrap();

    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(1));
}

#[tokio::test]
pub(super) async fn a_hand_choice_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(4), None, None).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4), "known before any HAL connects");
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4));
}

#[tokio::test]
pub(super) async fn a_port_the_box_does_not_have_is_refused_and_nothing_changes() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let err = engine.update_wan(&WanId::first(), &by_hand(9), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_port"));
    assert_eq!(engine.wans().unwrap()[0].spec.port, None);
    assert_eq!(mock.calls(), vec![]);
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
pub(super) async fn while_no_hal_is_connected_the_wan_is_not_set_by_hand() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

    let err = engine.update_wan(&WanId::first(), &by_hand(2), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "ports_unknown"));
}

#[tokio::test]
pub(super) async fn setting_a_wan_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_wan(&WanId("2".into()), &by_hand(2), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_wan"));
}

// ---- DHCP, and other routers on the ports ----

pub(super) fn dhcp_ports(mock: &MockHal) -> Vec<u32> {
    mock.dhcp().expect("the HAL was handed DHCP").ports
}

#[tokio::test]
pub(super) async fn with_nothing_upstream_the_dhcp_server_serves_every_port_of_the_box_once_the_hal_has_listened_there()
{
    let (engine, mock) = connected_engine().await;
    assert_eq!(dhcp_ports(&mock), Vec::<u32>::new(), "nothing listened on yet");

    engine.observed(quiet(3)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![3]);
    listened_on_every_port(&engine).await;

    assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
    assert_eq!(engine.wans().unwrap()[0].status.ports, vec![1, 2, 3, 4]);
}

#[tokio::test]
pub(super) async fn another_router_on_a_port_that_is_not_the_wan_is_named_and_before_activate_nobody_untagged_gets_dhcp()
 {
    let (engine, mock) = connected_engine().await;
    listened_on_every_port(&engine).await;
    // The modem on port 2 reaches the internet; an old router left on port 3 hands out
    // addresses too.
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    let mut live = engine.subscribe();
    engine.observed(upstream(3, 1, None, false)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(2));
    // Its port stays in the LAN, and the box answers nobody on the LAN untagged meanwhile (#318).
    assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
    assert!(mock.dhcp().unwrap().quiet_untagged);
    let wan = &engine.wans().unwrap()[0];
    assert_eq!(wan.status.other_routers, vec![3]);
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");

    // The old router is taken away, and a device plugged in in its place.
    engine.observed(quiet(3)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
    assert!(!mock.dhcp().unwrap().quiet_untagged);
    assert_eq!(engine.wans().unwrap()[0].status.other_routers, Vec::<u32>::new());
}

#[tokio::test]
pub(super) async fn a_wan_set_by_hand_gets_no_dhcp_even_with_no_lease_and_the_modem_elsewhere_is_another_router() {
    let (engine, mock) = connected_engine().await;
    listened_on_every_port(&engine).await;
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    engine.update_wan(&WanId::first(), &by_hand(4), None, None).await.unwrap();

    assert_eq!(dhcp_ports(&mock), vec![1, 2, 3], "the modem on port 2 is another DHCP server on the LAN now");
    assert!(mock.dhcp().unwrap().quiet_untagged);
    assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
}

#[tokio::test]
pub(super) async fn before_activate_a_port_whose_link_went_down_is_served_again_once_the_hal_has_listened_there_again()
{
    let (engine, mock) = connected_engine().await;
    listened_on_every_port(&engine).await;

    engine.observed(unplugged(2)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
    engine.observed(quiet(2)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
}
