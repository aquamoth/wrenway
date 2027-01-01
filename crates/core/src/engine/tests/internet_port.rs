//! The engine's tests: an activated appliance's internet port is never part of the home network,
//! whatever way it was activated (#488).

use super::*;

const LAPTOP: &str = "02:00:00:00:00:01";
const STRANGER: &str = "02:00:00:00:00:02";

/// An appliance activated with no lease on any port and no WAN set by hand, from the laptop on port
/// 2, with another device found on port 1 during setup.
async fn activated_with_no_wan() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease(LAPTOP, "laptop")).await.unwrap();
    engine.observed(lease(STRANGER, "stranger")).await.unwrap();
    engine.observed(heard(&[(LAPTOP, 2), (STRANGER, 1)])).await.unwrap();
    let laptop = engine.devices().unwrap()[0].id.clone();
    engine.save_password(PASSWORD, None, Some(&laptop)).await.unwrap();
    engine.signed_in_with(Some(&laptop), Some("A browser")).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();
    (engine, mock)
}

/// The configuration file of an appliance activated with no WAN.
async fn a_file_with_no_wan() -> std::fs::File {
    let (there, _) = activated_with_no_wan().await;
    there.configuration(PASSWORD, false).await.unwrap().1
}

#[tokio::test]
async fn activated_with_no_wan_only_the_port_someone_signed_in_on_is_served_before_and_after_the_provider_answers() {
    let (engine, mock) = activated_with_no_wan().await;
    assert_eq!(dhcp_ports(&mock), [2]);

    engine.observed(upstream(1, 5, Some(6), true)).await.unwrap();

    assert_eq!(dhcp_ports(&mock), [2]);
    assert_eq!(wan_port(&mock), None, "it may be a travel router: nothing becomes the WAN by itself");
}

#[tokio::test]
async fn the_owners_port_follows_the_owners_device_and_an_adopted_switch_is_the_owners_too() {
    let (engine, mock) = activated_with_no_wan().await;
    let mut state = engine.store().state().unwrap();
    crate::adoption::adopt(&mut state, "02:00:00:00:00:15", "a password", None);
    engine.store().save_state(&state).unwrap();

    engine.observed(heard(&[(LAPTOP, 3), (STRANGER, 1), ("02:00:00:00:00:15", 4)])).await.unwrap();

    assert_eq!(dhcp_ports(&mock), [3, 4]);
}

#[tokio::test]
async fn once_the_owner_sets_the_wan_every_other_port_is_served() {
    let (engine, mock) = activated_with_no_wan().await;

    engine.update_wan(&WanId::first(), &by_hand(1), root_on_the_web(), None).await.unwrap();

    assert_eq!((wan_port(&mock), dhcp_ports(&mock)), (Some(1), vec![2, 3, 4]));
}

#[tokio::test]
async fn without_internet_on_purpose_every_port_is_the_homes_before_activate_and_after() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(upstream(1, 5, None, false)).await.unwrap();
    let offline = WanSpecPatch { port: Some(None), mobile: Some(false), ..WanSpecPatch::default() };
    engine.update_wan(&WanId::first(), &offline, None, None).await.unwrap();
    assert_eq!(wan_port(&mock), None, "the lease on port 1 makes it no internet port any more");

    engine.observed(quiet(1)).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    let state = engine.store().state().unwrap();
    assert_eq!((state.wan_port, state.wan_mobile), (None, Some(false)));
    assert_eq!((wan_port(&mock), dhcp_ports(&mock)), (None, vec![1, 2, 3, 4]));
}

#[tokio::test]
async fn the_port_of_a_box_with_one_port_and_a_radio_is_the_wan_from_activate_on_though_nothing_answers_there() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    let mock = MockHal::new();
    engine.handshake_has_radio(super::wifi::one_network_radio());
    engine.connected(mock.clone(), vec![1]).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();

    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!((wan_port(&mock), dhcp_ports(&mock)), (Some(1), vec![]));
}

#[tokio::test]
async fn restoring_a_file_that_names_no_internet_port_keeps_the_one_there_is() {
    let file = a_file_with_no_wan().await;
    let (engine, mock, _tablet) = activated_with_a_tablet().await;

    engine.restore(brought(file), PASSWORD, root_on_the_web(), None).await.unwrap();

    assert_eq!((wan_port(&mock), dhcp_ports(&mock)), (Some(1), vec![2, 3, 4]));
}

#[tokio::test]
async fn restoring_a_file_from_before_activate_makes_no_port_the_wan_by_its_lease() {
    let (there, _) = engine_with_password().await;
    let (_, file) = there.configuration(PASSWORD, false).await.unwrap();
    let (engine, mock) = activated_with_no_wan().await;
    engine.observed(upstream(3, 5, Some(6), true)).await.unwrap();

    engine.restore(brought(file), PASSWORD, root_on_the_web(), None).await.unwrap();

    assert_eq!((wan_port(&mock), dhcp_ports(&mock)), (None, vec![2]));
}

#[tokio::test]
async fn rolling_back_to_a_revision_with_no_wan_keeps_the_one_there_is() {
    let (engine, mock) = activated_with_no_wan().await;
    engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(1), root_on_the_web(), None).await.unwrap();

    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home", "rolled back");
    assert_eq!((wan_port(&mock), dhcp_ports(&mock)), (Some(1), vec![2, 3, 4]));
}

#[tokio::test]
async fn a_port_the_box_does_not_have_is_no_internet_port() {
    let (engine, _) = activated_with_no_wan().await;
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web(), None).await.unwrap();
    // The same store on a box with fewer ports, as after a restore at first boot.
    engine.disconnected().await;
    let smaller = MockHal::new();
    engine.connected(smaller.clone(), vec![1, 2, 3]).await.unwrap();

    engine.observed(heard(&[(LAPTOP, 2), (STRANGER, 1)])).await.unwrap();

    assert_eq!(dhcp_ports(&smaller), [2]);
}
