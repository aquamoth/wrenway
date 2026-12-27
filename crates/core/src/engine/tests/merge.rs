//! The engine's tests: two devices the owner says are one machine (#287), merged, split again, and
//! rolled back.

use super::*;

const CABLE: &str = "02:00:00:00:00:01";
const WIFI: &str = "02:00:00:00:00:05";

pub(super) fn leased(mac: &str, hostname: &str, ip_address: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: ip_address.into(),
        hostname: Some(hostname.into()),
        granted: None,
        asked_again: false,
        client: None,
    })
}

/// An activated appliance with a laptop's cable, moved to Home and renamed, and then its Wi-Fi,
/// found later, so in Untrusted: two devices under one hostname. Gives both ids, cable first.
async fn a_laptop_as_two_devices() -> (Arc<Engine>, Arc<MockHal>, DeviceId, DeviceId) {
    let (engine, mock) = engine_with_password().await;
    the_wan_is_port_1(&engine).await;
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(leased(CABLE, "laptop", "192.0.2.10")).await.unwrap();
    let cable = engine.devices().unwrap()[0].id.clone();
    let patch =
        DeviceSpecPatch { group: Some(GroupId::home()), name: Some("Work laptop".into()), ..Default::default() };
    engine.update_device(&cable, &patch, root_on_the_web(), None).await.unwrap();
    mock.set_time("2030-01-01T00:05:00Z".parse().unwrap());
    engine.observed(leased(WIFI, "laptop", "192.0.2.11")).await.unwrap();
    let wifi = engine.devices().unwrap()[1].id.clone();
    (engine, mock, cable, wifi)
}

fn home_laptop() -> DeviceSpec {
    DeviceSpec { name: "Work laptop".into(), group: GroupId::home(), paused: false, icon: None }
}

#[tokio::test]
async fn merged_from_either_sheet_the_device_known_first_keeps_its_settings_and_takes_the_others_address() {
    for from_the_wifi in [false, true] {
        let (engine, mock, cable, wifi) = a_laptop_as_two_devices().await;
        let (id, with) = if from_the_wifi { (&wifi, &cable) } else { (&cable, &wifi) };

        let machine = engine.merge_devices(id, with, root_on_the_web(), None).await.unwrap();

        assert_eq!(machine.id, cable, "the one known first");
        assert_eq!(machine.spec, home_laptop());
        assert_eq!(machine.status.hardware_addresses, [CABLE, WIFI]);
        assert_eq!(machine.status.ip_address.as_deref(), Some("192.0.2.11"), "the one leased last");
        assert_eq!(engine.devices().unwrap().len(), 1, "listed once");
        assert!(matches!(engine.device(&wifi), Err(Error::Refused(r)) if r.code() == "no_such_device"));
        let state = engine.store().state().unwrap();
        assert_eq!(state.merged_devices, [(wifi.clone(), cable.clone())].into());
        assert_eq!(state.devices.get(&wifi), None, "the other's settings go");
        assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[CABLE, WIFI], &[], &[]), &[]));
        assert_eq!(mock.dhcp().unwrap(), served_from(&[CABLE, WIFI], &[], &[]));
        assert_eq!(mock.rate_limits().unwrap().groups.iter().flat_map(|g| g.devices.clone()).count(), 0);
        assert_eq!(summaries(&engine).last().unwrap(), "Merged device \"laptop\" into device \"Work laptop\"");
    }
}

#[tokio::test]
async fn a_merge_never_happens_by_itself_not_even_by_the_name() {
    let (engine, _mock, cable, wifi) = a_laptop_as_two_devices().await;

    let devices = engine.devices().unwrap();

    assert_eq!(devices.iter().map(|d| d.id.clone()).collect::<Vec<_>>(), [cable, wifi]);
    assert_eq!(devices[1].spec.group, GroupId::untrusted());
}

#[tokio::test]
async fn a_rollback_to_before_a_merge_has_both_devices_back_as_they_were() {
    let (engine, mock, cable, wifi) = a_laptop_as_two_devices().await;
    engine.update_device(&wifi, &rename("Laptop Wi-Fi"), root_on_the_web(), None).await.unwrap();
    let before = engine.revisions().unwrap().last().unwrap().id;
    engine.merge_devices(&cable, &wifi, root_on_the_web(), None).await.unwrap();

    engine.roll_back(before, root_on_the_web(), None).await.unwrap();

    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].spec, home_laptop());
    assert_eq!(devices[1].spec.name, "Laptop Wi-Fi");
    assert_eq!(devices[1].status.hardware_addresses, [WIFI]);
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[CABLE], &[], &[WIFI]), &[]));
}

#[tokio::test]
async fn not_this_machine_splits_the_address_off_as_a_device_with_nothing_set_in_untrusted() {
    let (engine, mock, cable, wifi) = a_laptop_as_two_devices().await;
    engine.update_device(&wifi, &rename("Laptop Wi-Fi"), root_on_the_web(), None).await.unwrap();
    engine.merge_devices(&cable, &wifi, root_on_the_web(), None).await.unwrap();

    let split = engine.split_device(&cable, "02:00:00:00:00:05", root_on_the_web(), None).await.unwrap();

    assert_eq!(split.id, wifi);
    assert_eq!(
        split.spec,
        DeviceSpec { name: "laptop".into(), group: GroupId::untrusted(), paused: false, icon: None }
    );
    assert_eq!(split.status.hardware_addresses, [WIFI]);
    assert_eq!(engine.device(&cable).unwrap().status.hardware_addresses, [CABLE]);
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[CABLE], &[], &[WIFI]), &[]));
    assert_eq!(summaries(&engine).last().unwrap(), "Split 02:00:00:00:00:05 off device \"Work laptop\"");

    // A rollback to before the split has it merged again.
    let merged = engine.revisions().unwrap().iter().rev().nth(1).unwrap().id;
    engine.roll_back(merged, root_on_the_web(), None).await.unwrap();
    assert_eq!(engine.devices().unwrap().len(), 1);
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[CABLE, WIFI], &[], &[]), &[]));
}

#[tokio::test]
async fn the_address_a_device_was_first_known_by_and_one_it_lacks_are_not_split_off() {
    let (engine, _mock, cable, wifi) = a_laptop_as_two_devices().await;
    engine.merge_devices(&cable, &wifi, root_on_the_web(), None).await.unwrap();

    let own = engine.split_device(&cable, CABLE, root_on_the_web(), None).await.unwrap_err();
    let other = engine.split_device(&cable, "02:00:00:00:00:09", root_on_the_web(), None).await.unwrap_err();
    let itself = engine.merge_devices(&cable, &cable, root_on_the_web(), None).await.unwrap_err();
    let part = engine.merge_devices(&wifi, &cable, root_on_the_web(), None).await.unwrap_err();

    assert!(matches!(own, Error::Refused(r) if r.code() == "own_hardware_address"));
    assert!(matches!(other, Error::Refused(r) if r.code() == "no_such_hardware_address"));
    assert!(matches!(itself, Error::Refused(r) if r.code() == "same_device"));
    assert!(matches!(part, Error::Refused(r) if r.code() == "no_such_device"), "merged, it is part of the other");
}

#[tokio::test]
async fn before_activate_an_address_split_off_is_in_home() {
    let (engine, _mock) = engine_with_password().await;
    engine.observed(leased(CABLE, "laptop", "192.0.2.10")).await.unwrap();
    engine.observed(leased(WIFI, "laptop", "192.0.2.11")).await.unwrap();
    let ids: Vec<DeviceId> = engine.devices().unwrap().into_iter().map(|d| d.id).collect();
    engine.merge_devices(&ids[1], &ids[0], None, None).await.unwrap();

    let split = engine.split_device(&ids[0], WIFI, None, None).await.unwrap();

    assert_eq!(split.spec.group, GroupId::home());
}

#[tokio::test]
async fn a_machine_merged_into_another_brings_every_address_and_forgetting_it_forgets_each_part() {
    let (engine, mock, cable, wifi) = a_laptop_as_two_devices().await;
    engine.observed(leased("02:00:00:00:00:06", "laptop", "192.0.2.12")).await.unwrap();
    let dock = engine.devices().unwrap()[2].id.clone();
    engine.merge_devices(&wifi, &dock, root_on_the_web(), None).await.unwrap();

    let machine = engine.merge_devices(&dock, &cable, root_on_the_web(), None).await.unwrap_err();
    assert!(matches!(machine, Error::Refused(r) if r.code() == "no_such_device"), "the dock is part of the Wi-Fi");
    let machine = engine.merge_devices(&wifi, &cable, root_on_the_web(), None).await.unwrap();

    assert_eq!(machine.id, cable);
    assert_eq!(machine.status.hardware_addresses, [CABLE, WIFI, "02:00:00:00:00:06"]);
    let state = engine.store().state().unwrap();
    assert_eq!(state.merged_devices, [(wifi.clone(), cable.clone()), (dock.clone(), cable.clone())].into());

    engine.forget_device(&cable, root_on_the_web(), None).await.unwrap();

    let state = engine.store().state().unwrap();
    assert_eq!(state.merged_devices, Default::default());
    assert_eq!(state.forgotten_devices.keys().cloned().collect::<Vec<_>>(), [cable.clone(), wifi.clone(), dock]);
    assert_eq!(engine.devices().unwrap(), vec![]);
    // Heard again, each address is a device of its own.
    engine.observed(leased(WIFI, "laptop", "192.0.2.11")).await.unwrap();
    let [again] = &engine.devices().unwrap()[..] else { panic!("one device") };
    assert_eq!((&again.id, &again.status.hardware_addresses[..]), (&wifi, &[WIFI.to_string()][..]));
    assert_eq!(mock.reachability().unwrap(), activated_area(routed(&[], &[], &[WIFI]), &[]));
}

#[tokio::test]
async fn the_device_in_use_is_not_merged_into_a_machine_that_cuts_it_off_nor_split_off_into_untrusted() {
    let (engine, _mock, cable, wifi) = a_laptop_as_two_devices().await;
    // The Wi-Fi in Home, the cable in Untrusted: from the Wi-Fi, merging would put it in Untrusted.
    engine.update_device(&wifi, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.update_device(&cable, &move_to(GroupId::untrusted()), root_on_the_web(), Some(&wifi)).await.unwrap();

    let refused = engine.merge_devices(&wifi, &cable, root_on_the_web(), Some(&wifi)).await.unwrap_err();
    assert!(matches!(refused, Error::Refused(r) if r.code() == "cuts_your_own_access"));

    // The other way round, the cable in Home: the merge is fine, but the Wi-Fi isn't split off from it.
    engine.update_device(&cable, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.merge_devices(&wifi, &cable, root_on_the_web(), Some(&wifi)).await.unwrap();
    let refused = engine.split_device(&cable, WIFI, root_on_the_web(), Some(&wifi)).await.unwrap_err();
    assert!(matches!(refused, Error::Refused(r) if r.code() == "cuts_your_own_access"));
    // From the cable, it is.
    engine.split_device(&cable, WIFI, root_on_the_web(), Some(&cable)).await.unwrap();
}

#[tokio::test]
async fn a_request_from_any_address_of_a_machine_is_that_machine() {
    let (engine, _mock, cable, wifi) = a_laptop_as_two_devices().await;
    engine.merge_devices(&cable, &wifi, root_on_the_web(), None).await.unwrap();

    let at = |ip: &str| engine.device_at(ip.parse().unwrap()).unwrap();
    let by = |ip: &str| engine.device_by_address(ip.parse().unwrap()).unwrap();

    assert_eq!((at("192.0.2.10"), at("192.0.2.11")), (Some(cable.clone()), Some(cable.clone())));
    assert_eq!((by("192.0.2.10"), by("192.0.2.11")), (Some(cable), Some(wifi)));
}
