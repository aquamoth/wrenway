//! The engine's tests: the RADIUS area, and the secret the appliance picks for it.

use wrenway_hal::{Radius, RadiusDevice, RadiusRequest};

use super::*;

/// The RADIUS secret the engine picked.
pub(super) fn secret(engine: &Engine) -> String {
    engine.store().state().unwrap().radius_secret.expect("a secret was picked")
}

/// The RADIUS area before Activate: everyone accepted with no VLAN, no switch trusted.
pub(super) fn in_setup_radius(engine: &Engine) -> Radius {
    Radius { secret: secret(engine), ..Radius::default() }
}

/// The RADIUS area from Activate on, with these devices on their groups' VLANs (Home 10, Visitors 20,
/// Untrusted 30, as the appliance picked them in order), anyone else on Untrusted's, and no switch
/// trusted.
pub(super) fn answered(engine: &Engine, home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Radius {
    let on = |vlan: u16, devices: &[&str]| {
        devices
            .iter()
            .map(move |d| RadiusDevice { hardware_address: d.to_string(), vlan: Some(vlan) })
            .collect::<Vec<_>>()
    };
    let mut devices = [on(10, home), on(20, visitors), on(30, untrusted)].concat();
    devices.sort_by(|a, b| a.hardware_address.cmp(&b.hardware_address));
    Radius { secret: secret(engine), clients: vec![], devices, default_vlan: Some(30) }
}

#[tokio::test]
pub(super) async fn the_first_hal_to_connect_has_a_secret_picked_which_the_appliance_keeps_from_then_on() {
    let (engine, first) = connected_engine().await;
    let picked = secret(&engine);
    assert_eq!(picked.len(), crate::radius::LENGTH);
    assert_eq!(first.radius(), Some(in_setup_radius(&engine)));
    engine.disconnected().await;

    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(secret(&engine), picked);
    assert_eq!(second.radius().map(|r| r.secret), Some(picked));
}

#[tokio::test]
pub(super) async fn a_device_moved_to_another_group_is_answered_with_its_new_groups_vlan_before_the_dhcp_server_moves_it()
 {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    assert_eq!(mock.radius(), Some(answered(&engine, &[], &[], &["02:00:00:00:00:01"])));
    mock.clear_calls();

    engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None).await.unwrap();

    let calls = handed(&mock);
    let radius =
        calls.iter().position(|c| *c == Call::ApplyRadius(answered(&engine, &[], &["02:00:00:00:00:01"], &[])));
    let dhcp = calls.iter().position(|c| matches!(c, Call::ApplyDhcp(_)));
    assert!(radius.is_some() && radius < dhcp, "{calls:?}");
}

#[tokio::test]
pub(super) async fn a_rollback_to_a_revision_from_before_the_secret_keeps_the_secret_there_is_now() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let picked = secret(&engine);
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    // A revision as a store from before RADIUS holds it, with no secret, the tablet in Home.
    let old = {
        let mut store = engine.store();
        let now = store.state().unwrap();
        let before_radius = crate::state::State { radius_secret: None, ..now.clone() };
        let made = RevisionStatus {
            made_at: utc("2030-01-01T00:00:00Z"),
            made_by: None,
            summary: "Old".into(),
            same_as_now: true,
        };
        let old = store.save_revision(&before_radius, &made, crate::store::WindowAfter::Unchanged).unwrap();
        store.save_state(&now).unwrap();
        old
    };
    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();

    engine.roll_back(old.id, root_on_the_web(), None).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(secret(&engine), picked);
    assert_eq!(mock.radius(), Some(answered(&engine, &["02:00:00:00:00:01"], &[], &[])));
}

#[tokio::test]
pub(super) async fn a_radius_request_the_hal_answered_changes_nothing() {
    let (engine, mock, _) = activated_with_a_tablet().await;
    let before = (engine.devices().unwrap(), engine.infrastructure().unwrap());
    mock.clear_calls();

    let request = RadiusRequest {
        client: "192.168.37.20".into(),
        hardware_address: "02:00:00:00:00:01".into(),
        port: Some(3),
        port_id: None,
        seen: Time(utc("2030-01-01T00:00:00Z")),
    };
    engine.observed(Observation::radius(request)).await.unwrap();

    assert_eq!((engine.devices().unwrap(), engine.infrastructure().unwrap()), before);
    assert_eq!(handed(&mock), vec![]);
}
