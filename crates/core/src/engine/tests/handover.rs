//! The engine's tests: Activate's handover from the setup Wi-Fi when the phone that drove setup joins
//! the household Wi-Fi under another hardware address (#300).

use super::*;
use crate::resources::BuiltInRadio;

/// The phone as the setup Wi-Fi knows it, and as the household Wi-Fi does.
const ON_SETUP: &str = "02:00:00:00:00:05";
const ON_HOUSEHOLD: &str = "02:00:00:00:00:06";
/// A laptop that signs in too, but never drove setup.
const LAPTOP: &str = "02:00:00:00:00:07";

fn leased(mac: &str, ip_address: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: ip_address.into(),
        hostname: None,
        granted: None,
        asked_again: false,
        client: None,
    })
}

fn device_of(engine: &Engine, mac: &str) -> Option<DeviceId> {
    let devices = engine.devices().unwrap();
    devices.into_iter().find(|d| d.status.hardware_addresses.iter().any(|a| a == mac)).map(|d| d.id)
}

fn untrusted_management(mock: &MockHal) -> bool {
    mock.reachability().unwrap().groups.iter().any(|g| g.id == "untrusted" && g.management)
}

/// A box whose own radio serves one network at a time, set up from the phone on its setup Wi-Fi,
/// which saved the admin password, with the laptop signed in too, then activated: Activate's confirm
/// window is open, and the phone has joined the household Wi-Fi under its other hardware address,
/// a new device in Untrusted. Gives the phone's session and the laptop's, and the phone as each
/// Wi-Fi knows it.
async fn activated_from_the_setup_wifi() -> (Arc<Engine>, Arc<MockHal>, String, String, DeviceId, DeviceId) {
    let (engine, mock) = connected_engine().await;
    mock.set_radio(true, false);
    engine.handshake_has_radio(Some(BuiltInRadio { one_network: true, fast_handover: false }));
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(leased(ON_SETUP, "192.0.2.100")).await.unwrap();
    engine.observed(leased(LAPTOP, "192.0.2.101")).await.unwrap();
    let phone = device_of(&engine, ON_SETUP).unwrap();
    let (_, token) = engine.save_password(PASSWORD, None, Some(&phone)).await.unwrap();
    let laptop = engine.sign_in(&AccountId::root(), PASSWORD, device_of(&engine, LAPTOP).as_ref()).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(leased(ON_HOUSEHOLD, "192.0.2.102")).await.unwrap();
    let household = device_of(&engine, ON_HOUSEHOLD).unwrap();
    assert_eq!(engine.device(&household).unwrap().spec.group, GroupId::untrusted(), "a new device");
    (engine, mock, token, laptop, phone, household)
}

fn web() -> Author {
    Author { account: AccountId::root(), via: Via::Web }
}

#[tokio::test]
async fn while_activates_window_is_open_untrusted_reaches_the_management_and_not_once_it_is_confirmed() {
    let (engine, mock, ..) = activated_from_the_setup_wifi().await;
    assert!(untrusted_management(&mock), "while the window is open");

    let window = engine.confirm_window().unwrap().unwrap();
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();

    assert!(!untrusted_management(&mock), "back to its own rules");
}

#[tokio::test]
async fn untrusted_is_back_to_its_own_rules_once_activate_reverts() {
    let (engine, mock, ..) = activated_from_the_setup_wifi().await;

    clock_at(&engine, &mock, "2030-01-01T00:06:30Z").await;

    assert!(!engine.activated().unwrap());
    assert!(!untrusted_management(&mock));
}

#[tokio::test]
async fn the_session_that_drove_setup_from_the_phone_on_the_household_wifi_makes_it_one_machine_in_home_which_confirms()
{
    let (engine, mock, token, _, phone, household) = activated_from_the_setup_wifi().await;

    let joined = engine.join_setup_device(&token, &household, Some(&household), web()).await.unwrap();

    assert_eq!(joined, Some(phone.clone()), "the device that drove setup, known first");
    let machine = engine.device(&phone).unwrap();
    assert_eq!(machine.status.hardware_addresses, [ON_SETUP, ON_HOUSEHOLD]);
    assert_eq!(machine.spec.group, GroupId::home());
    let home = mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "home").unwrap();
    assert!(home.devices.contains(&ON_HOUSEHOLD.to_string()), "{home:?}");
    let window = engine.confirm_window().unwrap().expect("the merge joins Activate's window");
    let summaries: Vec<&str> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
    assert_eq!(
        summaries,
        ["Activated", "Merged device \"Device 00:06\" into device \"Device 00:05\", signed in where it drove setup"]
    );
    let last = window.status.revisions.last().unwrap().id;
    engine.confirm(window.id, last, root_on_the_web()).await.unwrap();
    assert!(engine.activated().unwrap());
    assert_eq!(engine.device(&phone).unwrap().status.hardware_addresses, [ON_SETUP, ON_HOUSEHOLD], "kept");
    assert_eq!(engine.join_setup_device(&token, &phone, Some(&household), web()).await.unwrap(), None, "once");
}

#[tokio::test]
async fn the_machine_goes_where_the_device_that_drove_setup_was_even_when_the_other_was_known_first() {
    let (engine, mock) = connected_engine().await;
    mock.set_radio(true, false);
    engine.handshake_has_radio(Some(BuiltInRadio { one_network: true, fast_handover: false }));
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    // Heard first, as the phone that left its address on the household Wi-Fi at an earlier Activate.
    engine.observed(leased(ON_HOUSEHOLD, "192.0.2.102")).await.unwrap();
    let household = device_of(&engine, ON_HOUSEHOLD).unwrap();
    engine
        .update_device(
            &household,
            &DeviceSpecPatch { group: Some(GroupId::untrusted()), ..Default::default() },
            None,
            None,
        )
        .await
        .unwrap();
    engine.observed(leased(ON_SETUP, "192.0.2.100")).await.unwrap();
    let phone = device_of(&engine, ON_SETUP).unwrap();
    let (_, token) = engine.save_password(PASSWORD, None, Some(&phone)).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    let joined = engine.join_setup_device(&token, &household, Some(&household), web()).await.unwrap();

    assert_eq!(joined, Some(household.clone()), "the one known first is the machine");
    assert_eq!(engine.device(&household).unwrap().spec.group, GroupId::home());
}

#[tokio::test]
async fn nothing_is_merged_for_another_session_another_group_or_once_the_window_closed() {
    let (engine, _mock, token, laptop, phone, household) = activated_from_the_setup_wifi().await;

    assert_eq!(
        engine.join_setup_device(&laptop, &household, Some(&household), web()).await.unwrap(),
        None,
        "a session that didn't drive setup"
    );
    assert_eq!(
        engine.join_setup_device(&token, &phone, Some(&phone), web()).await.unwrap(),
        None,
        "the device that drove setup itself"
    );
    let laptop_device = device_of(&engine, LAPTOP).unwrap();
    assert_eq!(
        engine.join_setup_device(&token, &laptop_device, Some(&laptop_device), web()).await.unwrap(),
        None,
        "a device in Home"
    );
    let window = engine.confirm_window().unwrap().unwrap();
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();
    assert_eq!(
        engine.join_setup_device(&token, &household, Some(&household), web()).await.unwrap(),
        None,
        "the window closed"
    );
    assert_eq!(engine.device(&household).unwrap().spec.group, GroupId::untrusted());
}
