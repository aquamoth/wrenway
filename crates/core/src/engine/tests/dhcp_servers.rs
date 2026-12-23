//! The engine's tests: another DHCP server on the LAN (#318), or on a VLAN the appliance uses
//! (#319), before Activate.

use super::*;

/// The hardware address the other server's offers come from: a factory access point's.
const SERVER: &str = "02:00:00:00:00:31";

/// Port 3 sees another DHCP server, handing out `192.168.1.0/24` from `server`.
pub(super) fn another_server(server: Option<&str>) -> Observation {
    Observation::upstream(Upstream {
        port: 3,
        lease: Some(UpstreamLease {
            address: "192.168.1.152".into(),
            gateway: Some("192.168.1.1".into()),
            obtained: at(1),
            internet: false,
            reached_internet: None,
            server_hardware_address: server.map(String::from),
        }),
        listened: true,
    })
}

/// A box with the admin password, every port listened on, the modem on port 2, and `SERVER` known
/// as a device named `old-router` by its lease.
async fn a_box_with_the_server_known() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = engine_with_password().await;
    listened_on_every_port(&engine).await;
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    engine.observed(lease(SERVER, "old-router")).await.unwrap();
    (engine, mock)
}

#[tokio::test]
pub(super) async fn the_device_another_dhcp_servers_offers_come_from_carries_the_warning_and_activate_is_refused_naming_it()
 {
    let (engine, mock) = a_box_with_the_server_known().await;
    let mut live = engine.subscribe();

    engine.observed(another_server(Some(SERVER))).await.unwrap();

    let device = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "old-router").unwrap();
    assert!(device.status.dhcp_server);
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Device(device.clone())), "clients hear it: {heard:?}");
    let refused = refusal(engine.activate(root_on_the_web()).await);
    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "dhcp_server_on_the_lan"));
    assert_eq!(
        refused.message(),
        "old-router hands out addresses on the LAN. Turn its DHCP off, or adopt it, before Activate."
    );
    assert!(!engine.setup().unwrap().status.activated);
    let dhcp = mock.dhcp().unwrap();
    assert_eq!((dhcp.ports, dhcp.quiet_untagged, dhcp.hold_addresses), (vec![1, 3, 4], true, vec![3]));
}

#[tokio::test]
pub(super) async fn a_dhcp_server_the_appliance_knows_nothing_of_is_named_by_its_port() {
    let (engine, _mock) = a_box_with_the_server_known().await;

    engine.observed(another_server(None)).await.unwrap();

    let refused = refusal(engine.activate(root_on_the_web()).await);
    assert!(refused.message().starts_with("The router on port 3 hands out addresses"), "{}", refused.message());
    assert!(engine.devices().unwrap().iter().all(|d| !d.status.dhcp_server));
}

#[tokio::test]
pub(super) async fn once_the_other_dhcp_server_is_silenced_the_warning_goes_and_activate_goes_through() {
    let (engine, mock) = a_box_with_the_server_known().await;
    engine.observed(another_server(Some(SERVER))).await.unwrap();

    // No offer heard for a while: the HAL reports port 3 with no lease.
    engine.observed(quiet(3)).await.unwrap();

    assert!(engine.devices().unwrap().iter().all(|d| !d.status.dhcp_server));
    assert!(!mock.dhcp().unwrap().quiet_untagged);
    assert!(engine.activate(root_on_the_web()).await.is_ok());
}

#[tokio::test]
pub(super) async fn the_address_the_appliance_holds_in_the_other_servers_range_is_the_wans_to_show_until_it_ends() {
    let (engine, _mock) = a_box_with_the_server_known().await;
    engine.observed(another_server(Some(SERVER))).await.unwrap();
    let mut live = engine.subscribe();
    let held = wrenway_hal::HeldAddress { port: 3, address: "192.168.1.152".into(), prefix: 24, until: at(3) };

    engine.observed(Observation::held(wrenway_hal::HeldAddresses { addresses: vec![held] })).await.unwrap();

    let wan = &engine.wans().unwrap()[0];
    let expected = crate::resources::HeldAddress { port: 3, address: "192.168.1.152".into(), until: at(3).0 };
    assert_eq!(wan.status.held_addresses, [expected]);
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");
    assert_eq!(engine.held_addresses(), ["192.168.1.152".parse::<std::net::Ipv4Addr>().unwrap()]);

    // Its lease ended: the HAL dropped it.
    engine.observed(Observation::held(wrenway_hal::HeldAddresses::default())).await.unwrap();
    assert!(engine.wans().unwrap()[0].status.held_addresses.is_empty());
    assert!(engine.held_addresses().is_empty());
}

/// Port 3 hears a DHCP server tagged with each of `vlans`, its offers from `SERVER` (#319).
fn on_vlans(vlans: &[u16]) -> Observation {
    let server = |vlan: &u16| wrenway_hal::VlanServer { port: 3, vlan: *vlan, hardware_address: SERVER.into() };
    Observation::vlan_servers(wrenway_hal::VlanServers { servers: vlans.iter().map(server).collect() })
}

#[tokio::test]
pub(super) async fn before_activate_the_hal_listens_on_each_vlan_the_appliance_uses() {
    let (_engine, mock) = a_box_with_the_server_known().await;

    assert_eq!(mock.dhcp().unwrap().listen_vlans, [10, 20, 30, 40, 99]);
}

#[tokio::test]
pub(super) async fn a_dhcp_server_on_a_vlan_the_appliance_uses_stops_all_its_dhcp_warns_on_it_and_activate_is_refused()
{
    let (engine, mock) = a_box_with_the_server_known().await;
    let mut live = engine.subscribe();

    engine.observed(on_vlans(&[20])).await.unwrap();

    let dhcp = mock.dhcp().unwrap();
    assert!(dhcp.quiet_everywhere, "{dhcp:?}");
    let device = engine.devices().unwrap().into_iter().find(|d| d.spec.name == "old-router").unwrap();
    assert!(device.status.dhcp_server);
    let wan = &engine.wans().unwrap()[0];
    assert_eq!(wan.status.vlan_servers, [crate::resources::VlanServer { port: 3, vlan: 20 }]);
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Device(device.clone())), "clients hear it: {heard:?}");
    assert!(heard.contains(&Changed::Wan(wan.clone())), "clients hear it: {heard:?}");
    let refused = refusal(engine.activate(root_on_the_web()).await);
    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "dhcp_server_on_a_vlan"));
    assert_eq!(
        refused.message(),
        "old-router hands out addresses on VLAN 20. Turn its DHCP off, or unplug port 3, before Activate."
    );
    assert!(!engine.setup().unwrap().status.activated);
}

#[tokio::test]
pub(super) async fn a_dhcp_server_on_a_vlan_comes_before_one_on_the_lan_and_one_unknown_is_named_by_its_port() {
    let (engine, _mock) = a_box_with_the_server_known().await;
    engine.observed(another_server(None)).await.unwrap();
    let unknown = wrenway_hal::VlanServer { port: 4, vlan: 99, hardware_address: "02:00:00:00:00:44".into() };

    engine.observed(Observation::vlan_servers(wrenway_hal::VlanServers { servers: vec![unknown] })).await.unwrap();

    let refused = refusal(engine.activate(root_on_the_web()).await);
    assert_eq!(refused.code(), "dhcp_server_on_a_vlan");
    assert!(
        refused.message().starts_with("A router behind port 4 hands out addresses on VLAN 99."),
        "{}",
        refused.message()
    );
}

#[tokio::test]
pub(super) async fn a_dhcp_server_on_a_vlan_the_appliance_doesnt_use_is_ignored() {
    let (engine, mock) = a_box_with_the_server_known().await;

    engine.observed(on_vlans(&[50])).await.unwrap();

    assert!(!mock.dhcp().unwrap().quiet_everywhere);
    assert!(engine.devices().unwrap().iter().all(|d| !d.status.dhcp_server));
    assert!(engine.wans().unwrap()[0].status.vlan_servers.is_empty());
    assert!(engine.activate(root_on_the_web()).await.is_ok());
}

#[tokio::test]
pub(super) async fn once_none_is_heard_on_the_vlans_the_appliance_serves_again_and_activate_goes_through() {
    let (engine, mock) = a_box_with_the_server_known().await;
    engine.observed(on_vlans(&[20])).await.unwrap();

    // No offer heard for a while: the HAL reports nobody on the VLANs.
    engine.observed(on_vlans(&[])).await.unwrap();

    assert!(!mock.dhcp().unwrap().quiet_everywhere);
    assert!(engine.devices().unwrap().iter().all(|d| !d.status.dhcp_server));
    assert!(engine.activate(root_on_the_web()).await.is_ok());
    assert!(mock.dhcp().unwrap().listen_vlans.is_empty(), "from Activate on, #312 blocks them instead");
}
