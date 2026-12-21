//! The engine's tests: the LAN subnet.

use super::*;

/// The LAN subnet the HAL was last handed, with the networks area.
pub(super) fn lan(mock: &MockHal) -> state::LanSubnet {
    let networks = mock.networks().expect("the HAL was handed the networks");
    let address: std::net::Ipv4Addr = networks.lan_address.parse().expect("an IPv4 address");
    let mask = u32::MAX << (32 - u32::from(networks.lan_prefix));
    state::LanSubnet { network: (u32::from(address) & mask).into(), prefix: networks.lan_prefix }
}

/// Port `port` got a lease from upstream at host 20 of `lan`, with host 1 as its gateway: the
/// network upstream is the LAN's own.
pub(super) fn upstream_in(port: u32, lan: state::LanSubnet) -> Observation {
    let [a, b, c, _] = lan.network.octets();
    Observation::upstream(Upstream {
        port,
        lease: Some(UpstreamLease {
            address: format!("{a}.{b}.{c}.20"),
            gateway: Some(format!("{a}.{b}.{c}.1")),
            obtained: at(0),
            internet: true,
            reached_internet: Some(at(0)),
            server_hardware_address: None,
        }),
        listened: true,
    })
}

#[tokio::test]
pub(super) async fn the_first_hal_is_handed_a_random_192_168_x_0_24_with_the_appliance_on_its_first_address() {
    let (engine, mock) = connected_engine().await;

    let lan = lan(&mock);
    let [a, b, c, d] = lan.network.octets();
    assert_eq!(([a, b, d], lan.prefix), ([192, 168, 0], 24));
    assert!(!lan_pick::SKIPPED.contains(&c), "{lan} is a range home routers ship with");
    assert_eq!(mock.networks().unwrap().lan_address, format!("192.168.{c}.1"));
    assert_eq!(engine.store().state().unwrap().lan, Some(lan), "it is in the store");
}

#[tokio::test]
pub(super) async fn before_activate_an_upstream_lease_in_the_lan_subnet_makes_the_appliance_pick_another_and_hand_it_over()
 {
    let (engine, mock) = connected_engine().await;
    let first = lan(&mock);

    engine.observed(upstream_in(2, first)).await.unwrap();

    let second = lan(&mock);
    let [a, b, c, _] = first.network.octets();
    assert!(!second.contains(std::net::Ipv4Addr::new(a, b, c, 20)), "{second} has the upstream lease in it");
    assert_eq!(engine.store().state().unwrap().lan, Some(second), "the new subnet is in the store");
    assert_eq!(wan_port(&mock), Some(2), "the lease upstream is the WAN's, as before");
}

#[tokio::test]
pub(super) async fn an_upstream_lease_elsewhere_leaves_the_lan_subnet_as_it_is() {
    let (engine, mock) = connected_engine().await;
    let first = lan(&mock);

    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(lan(&mock), first);
}

#[tokio::test]
pub(super) async fn after_activate_the_lan_subnet_stays_when_an_upstream_lease_lands_in_it() {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();
    let fixed = lan(&mock);

    engine.observed(upstream_in(2, fixed)).await.unwrap();

    assert_eq!(lan(&mock), fixed);
    assert_eq!(engine.store().state().unwrap().lan, Some(fixed));
}

#[tokio::test]
pub(super) async fn the_lan_subnet_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let first = MockHal::new();
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
        // A clash moves it first, so the subnet that survives is the second one picked.
        engine.observed(upstream_in(2, lan(&first))).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(lan(&second), lan(&first));
}

#[tokio::test]
pub(super) async fn while_no_hal_is_connected_activate_is_refused() {
    let (engine, _mock) = engine_with_password().await;
    engine.disconnected().await;

    let refused = refusal(engine.activate(root_on_the_web()).await);

    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "no_hal"));
    assert!(!engine.setup().unwrap().status.activated);
}

#[tokio::test]
pub(super) async fn activate_holds_even_when_the_hal_fails_to_take_it_and_a_hal_that_connects_gets_it() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    mock.set_failing(true);

    engine.activate(root_on_the_web()).await.unwrap();
    engine.disconnected().await;
    let later = MockHal::new();
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert!(engine.setup().unwrap().status.activated);
    assert_eq!(
        later.reachability().unwrap().groups,
        routed(&["02:00:00:00:00:01"], &[], &[]),
        "in Home, where it was found"
    );
}
