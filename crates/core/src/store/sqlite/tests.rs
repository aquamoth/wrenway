//! The SQLite store's tests: the state, devices and what answered over SNMP, the wizard's place,
//! revisions and the confirm window, and sessions, each on a database in memory or in a file.

use wrenway_hal::DhcpClient;

use super::*;
use crate::{
    resources::{RevisionStatus, Via},
    state::{DeviceSpec, GroupId, Step},
};

fn lease(mac: &str, ip: &str, hostname: Option<&str>) -> Lease {
    Lease {
        hardware_address: mac.into(),
        ip_address: ip.into(),
        hostname: hostname.map(Into::into),
        granted: None,
        asked_again: false,
        client: None,
    }
}

fn at(text: &str) -> jiff::Timestamp {
    text.parse().unwrap()
}

#[test]
fn a_fresh_store_has_the_empty_state_and_no_devices() {
    let store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.state().unwrap(), State::default());
    assert_eq!(store.seen_devices().unwrap(), vec![]);
}

#[test]
fn the_state_reads_back_as_it_was_saved() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let mut state = State::default();
    state.devices.insert(
        DeviceId("1".into()),
        DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false, icon: None },
    );

    store.save_state(&state).unwrap();
    store.save_state(&state).unwrap();

    assert_eq!(store.state().unwrap(), state);
}

#[test]
fn a_store_opens_from_its_image_as_it_was_and_an_older_one_is_brought_up_to_date() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let mut state = State::default();
    state.devices.insert(
        DeviceId("1".into()),
        DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false, icon: None },
    );
    store.save_state(&state).unwrap();
    let mut older = Connection::open_in_memory().unwrap();
    older.execute_batch(MIGRATIONS[0]).unwrap();
    older.pragma_update(None, "user_version", 1).unwrap();
    let older = older.serialize(rusqlite::MAIN_DB).unwrap().to_vec();

    let opened = SqliteStore::from_image(&store.image().unwrap()).unwrap();
    let brought = SqliteStore::from_image(&older).unwrap();

    assert_eq!(opened.state().unwrap(), state);
    assert_eq!(brought.state().unwrap(), State::default());
    assert_eq!(brought.revisions().unwrap(), vec![], "its migrations ran: History's table is there");
    assert!(SqliteStore::from_image(b"a photo of the cat").and_then(|s| s.state()).is_err());
}

#[test]
fn the_links_the_owner_once_confirmed_or_set_by_hand_are_dropped_from_the_state_and_every_revision() {
    // A store at its seventh migration, whose state and revision hold links the owner confirmed or
    // set by hand (#149), which links no longer are (#160).
    let mut older = Connection::open_in_memory().unwrap();
    for migration in &MIGRATIONS[..7] {
        older.execute_batch(migration).unwrap();
    }
    older.pragma_update(None, "user_version", 7).unwrap();
    let document = r#"{"activated":true,"links":{"by_hand":[[{"item":"appliance","port":4},{"item":"1","port":1}]]}}"#;
    older.execute("INSERT INTO state (id, document) VALUES (1, ?1)", [document]).unwrap();
    older
        .execute(
            "INSERT INTO revisions (made_at, account, via, summary, document) VALUES (?1, 'root', 'web', 'Activated', ?2)",
            ["2030-01-01T10:00:00Z", document],
        )
        .unwrap();
    let older = older.serialize(rusqlite::MAIN_DB).unwrap().to_vec();

    let store = SqliteStore::from_image(&older).unwrap();

    let documents: Vec<String> = store
        .db
        .prepare("SELECT document FROM state UNION ALL SELECT document FROM revisions")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(documents, [r#"{"activated":true}"#, r#"{"activated":true}"#]);
    assert!(store.state().unwrap().activated, "the rest stays");
}

#[test]
fn a_lease_for_a_new_hardware_address_is_a_new_device_first_seen_then() {
    let mut store = SqliteStore::open_in_memory().unwrap();

    let seen = store
        .record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
        .unwrap();

    assert_eq!(
        seen,
        SeenDevice {
            id: seen.id.clone(),
            hardware_addresses: vec!["02:00:00:00:00:01".into()],
            ip_address: Some("192.0.2.10".into()),
            hostname: Some("tablet".into()),
            first_seen: at("2030-01-01T10:00:00Z"),
            first_leased: Some(at("2030-01-01T10:00:00Z")),
            last_seen: at("2030-01-01T10:00:00Z"),
            generation: 0,
            told: Default::default(),
        }
    );
    assert_eq!(store.seen_devices().unwrap(), vec![seen.clone()]);
    assert_eq!(store.seen_device(&seen.id).unwrap(), Some(seen));
}

#[test]
fn a_lease_for_a_known_hardware_address_is_the_same_device_seen_again() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let first = store
        .record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
        .unwrap();

    // Upper case is the same address; a lease without a hostname keeps the one it gave before.
    let again = store
        .record_lease(
            &lease("02:00:00:00:00:01".to_uppercase().as_str(), "192.0.2.11", None),
            at("2030-01-02T10:00:00Z"),
        )
        .unwrap();

    assert_eq!(again.id, first.id);
    assert_eq!(again.first_seen, at("2030-01-01T10:00:00Z"));
    assert_eq!(again.last_seen, at("2030-01-02T10:00:00Z"));
    assert_eq!(again.ip_address.as_deref(), Some("192.0.2.11"));
    assert_eq!(again.hostname.as_deref(), Some("tablet"));
    assert_eq!(store.seen_devices().unwrap().len(), 1);
}

#[test]
fn what_a_known_device_announces_is_kept_through_its_leases_and_an_unknown_one_is_no_device() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let tv = lease("02:00:00:00:00:0a", "192.0.2.10", Some("tv-1"));
    store.record_lease(&tv, at("2030-01-01T10:00:00Z")).unwrap();

    assert!(store.record_announced("02:00:00:00:00:0A", "TV", None).unwrap());
    assert!(!store.record_announced("02:00:00:00:00:0a", "TV", None).unwrap(), "it changed nothing");
    assert!(store.record_announced("02:00:00:00:00:0a", "TV", Some(LikelyKind::Tv)).unwrap());
    assert!(!store.record_announced("02:00:00:00:00:0a", "TV", Some(LikelyKind::Tv)).unwrap());
    assert!(store.record_announced("02:00:00:00:00:0a", "Living Room", None).unwrap());
    assert!(!store.record_announced("02:00:00:00:00:0b", "Kitchen", None).unwrap());

    let again = store.record_lease(&tv, at("2030-01-02T10:00:00Z")).unwrap();
    assert_eq!(again.told.announced_name.as_deref(), Some("Living Room"));
    assert_eq!(again.told.announced_kind, Some(LikelyKind::Tv), "it stays when the next one doesn't tell");
    assert_eq!(store.seen_devices().unwrap(), [again]);
}

#[test]
fn devices_are_listed_in_the_order_they_were_first_seen_each_with_an_id_of_its_own() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let a = store.record_lease(&lease("02:00:00:00:00:02", "192.0.2.10", None), at("2030-01-01T10:00:00Z")).unwrap();
    let b = store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.11", None), at("2030-01-01T11:00:00Z")).unwrap();

    assert_ne!(a.id, b.id);
    let ids: Vec<_> = store.seen_devices().unwrap().into_iter().map(|d| d.id).collect();
    assert_eq!(ids, vec![a.id, b.id]);
}

#[test]
fn an_address_belongs_to_the_device_whose_latest_lease_has_it() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let tablet =
        store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", None), at("2030-01-01T10:00:00Z")).unwrap();
    let laptop =
        store.record_lease(&lease("02:00:00:00:00:02", "192.0.2.11", None), at("2030-01-01T10:00:00Z")).unwrap();

    assert_eq!(store.seen_device_at("192.0.2.10").unwrap().map(|d| d.id), Some(tablet.id.clone()));
    assert_eq!(store.seen_device_at("192.0.2.11").unwrap().map(|d| d.id), Some(laptop.id.clone()));
    assert_eq!(store.seen_device_at("192.0.2.12").unwrap(), None);

    // The tablet left and its address went to a phone. The tablet's latest lease still has it,
    // but the phone's is newer: the address is the phone's now.
    let phone =
        store.record_lease(&lease("02:00:00:00:00:03", "192.0.2.10", None), at("2030-01-02T10:00:00.5Z")).unwrap();
    assert_eq!(store.seen_device_at("192.0.2.10").unwrap().map(|d| d.id), Some(phone.id));
    // And back to the tablet, a second later, but a shorter time to write.
    store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", None), at("2030-01-02T10:00:01Z")).unwrap();
    assert_eq!(store.seen_device_at("192.0.2.10").unwrap().map(|d| d.id), Some(tablet.id));
}

#[test]
fn an_id_the_store_never_gave_is_no_device() {
    let store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.seen_device(&DeviceId("42".into())).unwrap(), None);
    assert_eq!(store.seen_device(&DeviceId("not-a-number".into())).unwrap(), None);
}

fn found(mac: &str, ip: &str, name: Option<&str>, model: Option<&str>) -> Found {
    Found {
        ip_address: ip.parse().unwrap(),
        hardware_address: mac.into(),
        kind: None,
        name: name.map(Into::into),
        model: model.map(Into::into),
    }
}

#[test]
fn a_device_that_answered_over_snmp_is_a_new_device_at_the_address_it_answered_at() {
    let mut store = SqliteStore::open_in_memory().unwrap();

    let (seen, new) = store
        .record_found_device(
            &found("02:00:00:00:00:31", "192.0.2.31", Some("printer"), None),
            at("2030-01-01T10:00:00Z"),
        )
        .unwrap();

    assert!(new);
    assert_eq!(
        seen,
        SeenDevice {
            id: seen.id.clone(),
            hardware_addresses: vec!["02:00:00:00:00:31".into()],
            ip_address: Some("192.0.2.31".into()),
            hostname: Some("printer".into()),
            first_seen: at("2030-01-01T10:00:00Z"),
            first_leased: None,
            last_seen: at("2030-01-01T10:00:00Z"),
            generation: 0,
            told: Default::default(),
        }
    );
    assert_eq!(store.seen_devices().unwrap(), vec![seen]);
}

#[test]
fn a_device_that_answers_over_snmp_and_had_a_lease_is_left_as_it_is() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let leased = store
        .record_lease(&lease("02:00:00:00:00:31", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
        .unwrap();

    let (seen, new) = store
        .record_found_device(&found("02:00:00:00:00:31", "192.0.2.31", Some("other"), None), at("2030-01-02T10:00:00Z"))
        .unwrap();

    assert!(!new);
    assert_eq!(seen, leased);
    assert_eq!(store.seen_devices().unwrap(), vec![leased]);
}

#[test]
fn a_hardware_address_heard_online_is_a_new_device_unless_a_device_or_a_switch_has_it() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z")).unwrap();
    let switch =
        Found { kind: Some(InfrastructureKind::Switch), ..found("02:00:00:00:00:21", "192.0.2.21", None, None) };
    store.record_infrastructure(&switch, InfrastructureKind::Switch, at("2030-01-01T10:00:00Z")).unwrap();

    let heard = store.record_heard_device("02:00:00:00:00:31", Some("192.0.2.31"), at("2030-01-02T10:00:00Z")).unwrap();
    let silent = store.record_heard_device("02:00:00:00:00:32", None, at("2030-01-02T10:00:00Z")).unwrap();
    let leased =
        store.record_heard_device("02:00:00:00:00:01", Some("192.0.2.99"), at("2030-01-02T10:00:00Z")).unwrap();
    let a_switch =
        store.record_heard_device("02:00:00:00:00:21", Some("192.0.2.21"), at("2030-01-02T10:00:00Z")).unwrap();

    let heard = heard.expect("a new device");
    assert_eq!((heard.ip_address.as_deref(), heard.hostname.as_deref()), (Some("192.0.2.31"), None));
    assert_eq!(heard.first_seen, at("2030-01-02T10:00:00Z"));
    assert_eq!(silent.map(|s| s.ip_address), Some(None), "one heard at no address is a device too");
    assert_eq!((leased, a_switch), (None, None));
    let devices: Vec<_> = store.seen_devices().unwrap().into_iter().map(|d| d.ip_address).collect();
    assert_eq!(devices, [Some("192.0.2.10".into()), Some("192.0.2.31".into()), None], "the tablet keeps its lease");
}

#[test]
fn a_device_heard_with_no_name_takes_the_one_it_answers_with_over_snmp() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    store.record_heard_device("02:00:00:00:00:31", Some("192.0.2.31"), at("2030-01-01T10:00:00Z")).unwrap();

    let (seen, new) = store
        .record_found_device(
            &found("02:00:00:00:00:31", "192.0.2.31", Some("printer"), None),
            at("2030-01-02T10:00:00Z"),
        )
        .unwrap();

    assert!(!new);
    assert_eq!(seen.hostname.as_deref(), Some("printer"));
}

#[test]
fn a_switch_found_is_kept_and_found_again_with_what_it_answered_now() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    assert_eq!(store.seen_infrastructure().unwrap(), vec![]);

    let first = store
        .record_infrastructure(
            &found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), Some("Example GS-8")),
            InfrastructureKind::Switch,
            at("2030-01-01T10:00:00Z"),
        )
        .unwrap();
    assert_eq!(
        first,
        SeenInfrastructure {
            id: first.id.clone(),
            kind: InfrastructureKind::Switch,
            hardware_address: "02:00:00:00:00:21".into(),
            ip_address: Some("192.0.2.21".into()),
            name: Some("hall-switch".into()),
            model: Some("Example GS-8".into()),
            first_seen: at("2030-01-01T10:00:00Z"),
            last_seen: at("2030-01-01T10:00:00Z"),
            generation: 0,
            radius_asked: None,
            connected_unasked: None,
            over_wifi: false,
            found_after_activate: false,
        }
    );

    // Found again at another address, with no name this time: the name it gave is kept.
    let again = store
        .record_infrastructure(
            &found("02:00:00:00:00:21", "192.0.2.22", None, Some("Example GS-8 v2")),
            InfrastructureKind::Switch,
            at("2030-01-02T10:00:00Z"),
        )
        .unwrap();
    assert_eq!(again.id, first.id);
    assert_eq!(again.ip_address.as_deref(), Some("192.0.2.22"));
    assert_eq!(again.name.as_deref(), Some("hall-switch"));
    assert_eq!(again.model.as_deref(), Some("Example GS-8 v2"));
    assert_eq!((again.first_seen, again.last_seen), (at("2030-01-01T10:00:00Z"), at("2030-01-02T10:00:00Z")));

    let access_point = store
        .record_infrastructure(
            &found("02:00:00:00:00:22", "192.0.2.23", None, None),
            InfrastructureKind::AccessPoint,
            at("2030-01-02T10:00:00Z"),
        )
        .unwrap();
    assert_eq!(store.seen_infrastructure().unwrap(), vec![again.clone(), access_point.clone()]);
    assert_eq!(store.seen_infrastructure_item(&access_point.id).unwrap(), Some(access_point));
    assert_eq!(store.seen_infrastructure_item(&InfrastructureId("42".into())).unwrap(), None);
    assert_eq!(store.seen_devices().unwrap(), vec![], "a switch is no device");
}

#[test]
fn a_device_recorded_anew_is_its_next_generation_under_its_id_with_its_hardware_addresses_and_latest_lease() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let old = store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"));
    let old = old.unwrap();
    let laptop = store.record_lease(&lease("02:00:00:00:00:02", "192.0.2.11", None), at("2030-01-01T10:00:00Z"));
    let laptop = laptop.unwrap();

    let new = store.record_device_anew(&old.id, at("2030-01-02T10:00:00Z")).unwrap();

    assert_eq!(
        new,
        SeenDevice {
            first_seen: at("2030-01-02T10:00:00Z"),
            first_leased: None,
            last_seen: at("2030-01-02T10:00:00Z"),
            generation: 1,
            ..old.clone()
        }
    );
    assert_eq!(store.seen_devices().unwrap(), vec![new.clone(), laptop], "one device for its hardware address");
    // Its next lease is the same generation's.
    let told = lease("02:00:00:00:00:01", "192.0.2.12", None);
    let again = store.record_lease(&told, at("2030-01-02T11:00:00Z")).unwrap();
    assert_eq!((again.id, again.generation), (old.id.clone(), 1));
    assert_eq!(again.first_leased, None, "one only told again may be from before it was forgotten");
    let granted = Lease { granted: Some(at("2030-01-02T12:00:00Z").into()), ..told };
    let again = store.record_lease(&granted, at("2030-01-02T12:00:00Z")).unwrap();
    assert_eq!(again.first_leased, Some(at("2030-01-02T12:00:00Z")));
    assert_eq!(store.record_device_anew(&old.id, at("2030-01-03T10:00:00Z")).unwrap().generation, 2);
    assert!(store.record_device_anew(&DeviceId("9".into()), at("2030-01-03T10:00:00Z")).is_err());
}

#[test]
fn a_switch_recorded_anew_is_its_next_generation_under_its_id_with_what_it_last_answered() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let found_at = found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), Some("Example GS-8"));
    let old = store.record_infrastructure(&found_at, InfrastructureKind::Switch, at("2030-01-01T10:00:00Z")).unwrap();
    store.record_radius_request("192.0.2.21", at("2030-01-01T10:30:00Z")).unwrap();

    let new = store.record_infrastructure_anew(&old.id, at("2030-01-02T10:00:00Z")).unwrap();

    assert_eq!(
        new,
        SeenInfrastructure {
            first_seen: at("2030-01-02T10:00:00Z"),
            last_seen: at("2030-01-02T10:00:00Z"),
            radius_asked: Some(at("2030-01-01T10:30:00Z")),
            generation: 1,
            ..old.clone()
        }
    );
    assert_eq!(store.seen_infrastructure().unwrap(), vec![new.clone()]);
    let again = store.record_infrastructure(&found_at, InfrastructureKind::Switch, at("2030-01-03T10:00:00Z"));
    assert_eq!(again.unwrap().generation, 1, "found again, it is the same generation");
}

#[test]
fn the_ids_once_forgotten_are_kept_as_forgotten_in_their_first_generation_in_the_state_and_every_revision() {
    // A store at its ninth migration, whose state and revision kept the forgotten ids as lists (#163).
    let mut older = Connection::open_in_memory().unwrap();
    for migration in &MIGRATIONS[..9] {
        older.execute_batch(migration).unwrap();
    }
    older.pragma_update(None, "user_version", 9).unwrap();
    older
        .execute(
            "INSERT INTO seen_devices (ip_address, hostname, first_seen, last_seen) VALUES ('192.0.2.10', 'tablet', ?1, ?1)",
            ["2030-01-01T10:00:00Z"],
        )
        .unwrap();
    let document = r#"{"activated":true,"forgotten_devices":["1","12"],"forgotten_infrastructure":["3"]}"#;
    older.execute("INSERT INTO state (id, document) VALUES (1, ?1)", [document]).unwrap();
    older
        .execute(
            "INSERT INTO revisions (made_at, account, via, summary, document) VALUES (?1, 'root', 'web', 'Forgot', ?2)",
            ["2030-01-01T10:00:00Z", document],
        )
        .unwrap();
    let older = older.serialize(rusqlite::MAIN_DB).unwrap().to_vec();

    let store = SqliteStore::from_image(&older).unwrap();

    let migrated = r#"{"activated":true,"forgotten_devices":{"1":0,"12":0},"forgotten_infrastructure":{"3":0}}"#;
    assert_eq!(
        stored_rows(&store, "SELECT document FROM state UNION ALL SELECT document FROM revisions"),
        [migrated, migrated]
    );
    let state = store.state().unwrap();
    let ids = |ids: &[&str]| ids.iter().map(|id| (id.to_string(), 0)).collect::<Vec<_>>();
    assert_eq!(state.forgotten_devices.iter().map(|(id, g)| (id.0.clone(), *g)).collect::<Vec<_>>(), ids(&["1", "12"]));
    assert_eq!(
        state.forgotten_infrastructure.iter().map(|(id, g)| (id.0.clone(), *g)).collect::<Vec<_>>(),
        ids(&["3"])
    );
    assert_eq!(store.seen_devices().unwrap()[0].generation, 0);
}

#[test]
fn a_switch_keeps_no_access_group_only_the_black_hole_in_the_state_and_every_revision() {
    // A store at its tenth migration, whose state and revision kept each switch's access group (#179).
    let mut older = Connection::open_in_memory().unwrap();
    for migration in &MIGRATIONS[..10] {
        older.execute_batch(migration).unwrap();
    }
    older.pragma_update(None, "user_version", 10).unwrap();
    let document = r#"{"activated":true,"infrastructure":{"1":{"name":"Hall switch","group":"home","trusted":true},"2":{"name":"Attic AP","group":"black_hole","trusted":false},"3":{"name":"Desk switch","group":"untrusted","trusted":false}}}"#;
    older.execute("INSERT INTO state (id, document) VALUES (1, ?1)", [document]).unwrap();
    older
        .execute(
            "INSERT INTO revisions (made_at, account, via, summary, document) VALUES (?1, 'root', 'web', 'Moved', ?2)",
            ["2030-01-01T10:00:00Z", document],
        )
        .unwrap();
    let older = older.serialize(rusqlite::MAIN_DB).unwrap().to_vec();

    let store = SqliteStore::from_image(&older).unwrap();

    let migrated = r#"{"activated":true,"infrastructure":{"1":{"name":"Hall switch","trusted":true},"2":{"name":"Attic AP","trusted":false,"black_hole":true},"3":{"name":"Desk switch","trusted":false}}}"#;
    assert_eq!(
        stored_rows(&store, "SELECT document FROM state UNION ALL SELECT document FROM revisions"),
        [migrated, migrated]
    );
    let state = store.state().unwrap();
    let holed: Vec<(&str, bool, bool)> =
        state.infrastructure.iter().map(|(id, i)| (id.0.as_str(), i.black_hole, i.trusted)).collect();
    assert_eq!(holed, [("1", false, true), ("2", true, false), ("3", false, false)]);
}

#[test]
fn a_switch_heard_on_a_port_is_kept_with_no_address_and_is_the_same_item_once_it_answers_over_snmp() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let heard = HeardItem { name: Some("hall-switch"), ..HeardItem::default() };

    let first = store
        .record_heard_infrastructure(
            "02:00:00:00:00:41",
            InfrastructureKind::Switch,
            &heard,
            at("2030-01-01T10:00:00Z"),
        )
        .unwrap()
        .expect("a new one");
    let again = store
        .record_heard_infrastructure(
            "02:00:00:00:00:41",
            InfrastructureKind::AccessPoint,
            &HeardItem { name: Some("renamed"), model: Some("GS1900-10HP"), ..HeardItem::default() },
            at("2030-01-01T10:01:00Z"),
        )
        .unwrap();
    let answered = store
        .record_infrastructure(
            &found("02:00:00:00:00:41", "192.0.2.41", Some("GS1900"), None),
            InfrastructureKind::Switch,
            at("2030-01-01T10:02:00Z"),
        )
        .unwrap();

    assert_eq!((first.ip_address, first.name.as_deref(), first.model), (None, Some("hall-switch"), None));
    assert_eq!(again, None, "known already: it keeps its kind");
    let kept = store.seen_infrastructure().unwrap();
    assert_eq!(kept.len(), 1, "one item: {kept:?}");
    assert_eq!(answered.id, first.id);
    assert_eq!(answered.ip_address.as_deref(), Some("192.0.2.41"));
    assert_eq!(answered.name.as_deref(), Some("GS1900"), "what it answers over SNMP wins");
    assert_eq!(answered.model.as_deref(), Some("GS1900-10HP"), "a model it had none of before");
}

#[test]
fn every_switch_found_before_keeps_its_id_and_address_and_the_next_one_gets_a_new_id() {
    // A store at its twelfth migration, whose items had to have an address, and whose last one was
    // forgotten for good: the next id is after it all the same.
    let mut older = Connection::open_in_memory().unwrap();
    for migration in &MIGRATIONS[..12] {
        older.execute_batch(migration).unwrap();
    }
    older.pragma_update(None, "user_version", 12).unwrap();
    for (mac, ip) in [("02:00:00:00:00:21", "192.0.2.21"), ("02:00:00:00:00:22", "192.0.2.22")] {
        older
            .execute(
                "INSERT INTO seen_infrastructure (hardware_address, kind, ip_address, first_seen, last_seen)
                 VALUES (?1, 'switch', ?2, '2030-01-01T10:00:00Z', '2030-01-01T10:00:00Z')",
                [mac, ip],
            )
            .unwrap();
    }
    older.execute("DELETE FROM seen_infrastructure WHERE id = 2", []).unwrap();
    let older = older.serialize(rusqlite::MAIN_DB).unwrap().to_vec();

    let mut store = SqliteStore::from_image(&older).unwrap();
    let heard = store
        .record_heard_infrastructure(
            "02:00:00:00:00:41",
            InfrastructureKind::Switch,
            &HeardItem::default(),
            at("2030-01-02T10:00:00Z"),
        )
        .unwrap()
        .unwrap();

    let kept: Vec<_> = store.seen_infrastructure().unwrap().into_iter().map(|s| (s.id.0, s.ip_address)).collect();
    assert_eq!(kept, [("1".to_string(), Some("192.0.2.21".to_string())), ("3".to_string(), None)]);
    assert_eq!(heard.id.0, "3");
}

#[test]
fn what_was_found_before_the_upgrade_or_before_activate_doesnt_wait_for_trust_and_what_is_found_after_does() {
    // An activated store at its twenty-first migration, with a switch (#487).
    let mut older = Connection::open_in_memory().unwrap();
    for migration in &MIGRATIONS[..21] {
        older.execute_batch(migration).unwrap();
    }
    older.pragma_update(None, "user_version", 21).unwrap();
    older
        .execute_batch(
            r#"INSERT INTO seen_infrastructure (hardware_address, kind, first_seen, last_seen)
               VALUES ('02:00:00:00:00:21', 'switch', '2030-01-01T10:00:00Z', '2030-01-01T10:00:00Z');
               INSERT OR REPLACE INTO state (id, document) VALUES (1, '{"activated":true}');"#,
        )
        .unwrap();
    let mut store = SqliteStore::from_image(&older.serialize(rusqlite::MAIN_DB).unwrap()).unwrap();
    let waits = |store: &SqliteStore| -> Vec<bool> {
        store.seen_infrastructure().unwrap().iter().map(|s| s.found_after_activate).collect()
    };
    let find = |store: &mut SqliteStore, mac: &str, ip_address: &str| {
        let found = found(mac, ip_address, None, None);
        store.record_infrastructure(&found, InfrastructureKind::Switch, at("2030-01-02T10:00:00Z")).unwrap();
    };

    find(&mut store, "02:00:00:00:00:21", "192.0.2.21");
    find(&mut store, "02:00:00:00:00:22", "192.0.2.22");
    assert_eq!(waits(&store), [false, true], "found again, the one from before is as it was");

    let mut fresh = SqliteStore::open_in_memory().unwrap();
    find(&mut fresh, "02:00:00:00:00:21", "192.0.2.21");
    fresh.save_state(&State { activated: true, ..State::default() }).unwrap();
    find(&mut fresh, "02:00:00:00:00:21", "192.0.2.21");
    assert_eq!(waits(&fresh), [false], "found during setup");
}

#[test]
fn when_a_device_first_connected_on_a_switch_that_never_asked_radius_is_kept() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let found = found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), None);
    let switch = store.record_infrastructure(&found, InfrastructureKind::Switch, at("2030-01-01T10:00:00Z")).unwrap();

    store.record_connected_unasked(&switch.id, at("2030-01-01T11:00:00Z")).unwrap();
    store.record_connected_unasked(&switch.id, at("2030-01-01T12:00:00Z")).unwrap();

    let kept = store.seen_infrastructure_item(&switch.id).unwrap().unwrap();
    assert_eq!(kept.connected_unasked, Some(at("2030-01-01T11:00:00Z")), "the first time");
    store.record_infrastructure(&found, InfrastructureKind::Switch, at("2030-01-02T10:00:00Z")).unwrap();
    let found_again = store.seen_infrastructure_item(&switch.id).unwrap().unwrap();
    assert_eq!(found_again.connected_unasked, kept.connected_unasked, "answering again leaves it");
}

#[test]
fn that_a_switch_is_reached_over_wifi_is_kept_for_good() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let found = found("02:00:00:00:00:21", "192.0.2.21", Some("landing-ap"), None);
    let item =
        store.record_infrastructure(&found, InfrastructureKind::AccessPoint, at("2030-01-01T10:00:00Z")).unwrap();
    assert!(!item.over_wifi, "reached by cable until the wiring tells otherwise (#203)");

    store.record_over_wifi(&item.id).unwrap();
    store.record_infrastructure(&found, InfrastructureKind::AccessPoint, at("2030-01-02T10:00:00Z")).unwrap();

    assert!(store.seen_infrastructure_item(&item.id).unwrap().unwrap().over_wifi, "answering again leaves it");
}

#[test]
fn an_access_point_that_asked_for_an_address_is_no_device_once_it_answered_as_one() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let tablet = store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", None), at("2030-01-01T10:00:00Z"));
    let tablet = tablet.unwrap();
    let leased = store
        .record_lease(&lease("02:00:00:00:00:22", "192.0.2.22", Some("attic-ap")), at("2030-01-01T10:00:00Z"))
        .unwrap();
    assert_eq!(store.seen_devices().unwrap(), vec![tablet.clone(), leased.clone()]);

    store
        .record_infrastructure(
            &found("02:00:00:00:00:22", "192.0.2.22", Some("attic-ap"), None),
            InfrastructureKind::AccessPoint,
            at("2030-01-01T11:00:00Z"),
        )
        .unwrap();

    assert_eq!(store.seen_devices().unwrap(), vec![tablet], "only the tablet is a device");
    assert_eq!(store.seen_device(&leased.id).unwrap(), None);
    assert_eq!(store.seen_device_at("192.0.2.22").unwrap(), None);
    // Its next lease is still recorded, as the access point's.
    let again = store
        .record_lease(&lease("02:00:00:00:00:22", "192.0.2.23", Some("attic-ap")), at("2030-01-01T12:00:00Z"))
        .unwrap();
    assert_eq!((again.id, again.ip_address.as_deref()), (leased.id, Some("192.0.2.23")));
    assert_eq!(store.seen_devices().unwrap().len(), 1);
    assert_eq!(
        store.seen_infrastructure().unwrap()[0].ip_address.as_deref(),
        Some("192.0.2.23"),
        "where its lease is now"
    );
}

#[test]
fn the_wizard_starts_at_its_first_step_and_its_place_reads_back_as_saved() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    assert_eq!(store.wizard_place().unwrap(), WizardPlace::default());
    let place = WizardPlace { step: Step::Password, furthest_step: Step::Ready };

    store.save_wizard_place(&place).unwrap();
    store.save_wizard_place(&place).unwrap();

    assert_eq!(store.wizard_place().unwrap(), place);
}

fn root_on_the_web() -> Author {
    Author { account: AccountId::root(), via: Via::Web }
}

/// A revision's when, who and summary: made at `at` by root through the web UI.
fn made(at_text: &str, summary: &str) -> RevisionStatus {
    RevisionStatus {
        made_at: at(at_text),
        made_by: Some(root_on_the_web()),
        summary: summary.into(),
        same_as_now: true,
    }
}

fn activated() -> State {
    let mut state = State { activated: true, wan_port: Some(2), ..State::default() };
    state.devices.insert(
        DeviceId("1".into()),
        DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false, icon: None },
    );
    state
}

#[test]
fn a_fresh_store_has_no_revisions() {
    let store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.revisions().unwrap(), vec![]);
    assert_eq!(store.revision_state(RevisionId(1)).unwrap(), None);
}

#[test]
fn a_saved_revision_is_numbered_from_1_and_its_state_becomes_the_current_state() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let first = activated();
    let mut second = first.clone();
    second.wan_port = Some(4);

    let one = store.save_revision(&first, &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
    assert_eq!(store.state().unwrap(), first);
    let two =
        store.save_revision(&second, &made("2030-01-01T11:00:00Z", "WAN on port 4"), WindowAfter::Unchanged).unwrap();

    assert_eq!(
        one,
        Revision {
            id: RevisionId(1),
            status: RevisionStatus {
                made_at: at("2030-01-01T10:00:00Z"),
                made_by: Some(root_on_the_web()),
                summary: "Activated".into(),
                same_as_now: true,
            },
        }
    );
    assert_eq!(two.id, RevisionId(2));
    let one_now = Revision { status: RevisionStatus { same_as_now: false, ..one.status.clone() }, ..one };
    assert_eq!(store.revisions().unwrap(), vec![one_now, two], "the appliance is no longer as at revision 1");
    assert_eq!(store.state().unwrap(), second);
    assert_eq!(store.revision_state(RevisionId(1)).unwrap(), Some(first), "each revision holds the whole state");
    assert_eq!(store.revision_state(RevisionId(2)).unwrap(), Some(second));
}

#[test]
fn the_latest_revisions_come_newest_first_a_page_at_a_time() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    for summary in ["Activated", "WAN on port 4", "WAN on port 1"] {
        store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", summary), WindowAfter::Unchanged).unwrap();
    }
    let ids = |page: Vec<Revision>| page.into_iter().map(|r| r.id.0).collect::<Vec<_>>();

    assert_eq!(ids(store.latest_revisions(None, 2).unwrap()), [3, 2]);
    assert_eq!(ids(store.latest_revisions(Some(RevisionId(2)), 2).unwrap()), [1], "the page before revision 2");
    assert_eq!(ids(store.latest_revisions(Some(RevisionId(1)), 2).unwrap()), Vec::<u64>::new());
    assert_eq!(ids(store.latest_revisions(None, 10).unwrap()), [3, 2, 1]);
    let newest = &store.latest_revisions(None, 1).unwrap()[0];
    assert_eq!(newest.status, made("2030-01-01T10:00:00Z", "WAN on port 1"), "with when, who and the summary");
}

#[test]
fn a_listed_revision_says_whether_the_appliance_is_as_at_it_now() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let first = activated();
    let mut moved = first.clone();
    moved.wan_port = Some(4);
    store.save_revision(&first, &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
    store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "WAN on port 4"), WindowAfter::Unchanged).unwrap();
    let same = |store: &SqliteStore| {
        store
            .latest_revisions(None, 10)
            .unwrap()
            .into_iter()
            .map(|r| (r.id.0, r.status.same_as_now))
            .collect::<Vec<_>>()
    };
    assert_eq!(same(&store), [(2, true), (1, false)]);

    // Moved back by hand: a new revision, whose state is revision 1's again, as read back from it.
    let back = store.revision_state(RevisionId(1)).unwrap().unwrap();
    store.save_revision(&back, &made("2030-01-01T12:00:00Z", "WAN on port 2"), WindowAfter::Unchanged).unwrap();

    assert_eq!(same(&store), [(3, true), (2, false), (1, true)]);
    assert!(!store.revisions_after(RevisionId(1)).unwrap()[0].status.same_as_now, "every list says it");
}

#[test]
fn the_revisions_after_one_come_oldest_first_however_many_there_are() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    for n in 1..=150 {
        store
            .save_revision(&activated(), &made("2030-01-01T10:00:00Z", &n.to_string()), WindowAfter::Unchanged)
            .unwrap();
    }
    let ids = |list: Vec<Revision>| list.into_iter().map(|r| r.id.0).collect::<Vec<_>>();

    assert_eq!(ids(store.revisions_after(RevisionId(1)).unwrap()), (2..=150).collect::<Vec<_>>());
    assert_eq!(store.revisions_after(RevisionId(149)).unwrap()[0].status.summary, "150");
    assert_eq!(ids(store.revisions_after(RevisionId(150)).unwrap()), Vec::<u64>::new());
}

#[test]
fn a_revision_is_one_row_with_the_whole_state_and_no_session_or_anything_observed() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let seen = store
        .record_lease(&lease("02:00:00:00:4f:21", "192.0.2.77", Some("android-7f3a")), at("2030-01-01T09:30:00Z"))
        .unwrap();
    store.add_session("session-hash-5e1d", &AccountId::root(), None).unwrap();
    let mut state = activated();
    state.devices.insert(
        seen.id,
        DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false, icon: None },
    );

    store
        .save_revision(
            &state,
            &made("2030-01-01T10:00:00Z", "Moved device \"Kitchen tablet\" to Home"),
            WindowAfter::Unchanged,
        )
        .unwrap();

    // The stored row itself, every column of it, read past the store's own methods: they give a
    // revision back as a `State`, which has no place for a session or an observation, so only
    // the row can show that none was kept beside it.
    let stored = stored_rows(&store, "SELECT made_at, account, via, summary, document FROM revisions");
    assert_eq!(stored.len(), 1, "one row");
    let document = stored[0].rsplit('|').next().unwrap();
    assert_eq!(serde_json::from_str::<State>(document).unwrap(), state, "the whole state, as it was saved");
    for observed_or_signed_in in
        ["02:00:00:00:4f:21", "192.0.2.77", "android-7f3a", "2030-01-01T09:30:00Z", "session-hash-5e1d"]
    {
        assert!(
            !stored[0].contains(observed_or_signed_in),
            "{observed_or_signed_in} is in the revision: {}",
            stored[0]
        );
    }
}

/// Each row of `sql`'s answer, its columns joined by `|`.
fn stored_rows(store: &SqliteStore, sql: &str) -> Vec<String> {
    let mut statement = store.db.prepare(sql).unwrap();
    let columns = statement.column_count();
    statement
        .query_map([], |r| (0..columns).map(|i| r.get::<_, String>(i)).collect::<Result<Vec<_>, _>>())
        .unwrap()
        .map(|row| row.unwrap().join("|"))
        .collect()
}

#[test]
fn saving_the_state_alone_is_no_revision() {
    let mut store = SqliteStore::open_in_memory().unwrap();

    store.save_state(&activated()).unwrap();

    assert_eq!(store.revisions().unwrap(), vec![]);
}

#[test]
fn revisions_are_still_there_when_the_file_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let saved = {
        let mut store = SqliteStore::open(&path).unwrap();
        store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap()
    };

    let store = SqliteStore::open(&path).unwrap();

    assert_eq!(store.revisions().unwrap(), vec![saved]);
    assert_eq!(store.state().unwrap(), activated());
}

// ---- the confirm window ----

/// An activated store with revision 1, and a second state that differs from it: the WAN on port 4.
fn with_revision_1() -> (SqliteStore, State) {
    let mut store = SqliteStore::open_in_memory().unwrap();
    store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
    let mut moved = activated();
    moved.wan_port = Some(4);
    (store, moved)
}

#[test]
fn a_pending_revision_is_applied_at_once_and_opens_the_window_which_reverts_to_the_revision_before_it() {
    let (mut store, moved) = with_revision_1();
    assert_eq!(store.window().unwrap(), None, "no window until a revision is pending");

    let pending = store
        .save_revision(
            &moved,
            &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"),
            WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") },
        )
        .unwrap();

    assert_eq!(pending.id, RevisionId(2));
    assert_eq!(store.state().unwrap(), moved);
    assert_eq!(
        store.window().unwrap(),
        Some(Window { reverts_to: RevisionId(1), deadline: at("2030-01-01T11:01:30Z") })
    );
}

#[test]
fn a_confirmed_window_is_gone_and_its_revision_stays_the_current_state() {
    let (mut store, moved) = with_revision_1();
    let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
    store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();

    store.close_window().unwrap();

    assert_eq!(store.window().unwrap(), None);
    assert_eq!(store.state().unwrap(), moved);
    assert_eq!(store.revisions().unwrap().len(), 2);
}

#[test]
fn a_revert_by_the_appliance_is_a_revision_of_its_own_with_no_author_and_it_closes_the_window() {
    let (mut store, moved) = with_revision_1();
    let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
    store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();
    let by_itself = RevisionStatus {
        made_at: at("2030-01-01T11:01:30Z"),
        made_by: None,
        summary: "Reverted revision 2: nobody confirmed it".into(),
        same_as_now: true,
    };

    let revert = store.save_revision(&activated(), &by_itself, WindowAfter::Closed).unwrap();

    assert_eq!(revert, Revision { id: RevisionId(3), status: by_itself });
    assert_eq!(store.revisions().unwrap()[2], revert, "it reads back with no author");
    assert_eq!(store.state().unwrap(), activated());
    assert_eq!(store.window().unwrap(), None);
}

#[test]
fn a_pending_revision_saved_while_the_window_is_open_joins_it_and_restarts_its_deadline() {
    let (mut store, moved) = with_revision_1();
    let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
    store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();
    let mut moved_again = moved.clone();
    moved_again.wan_port = Some(3);

    let joined = store
        .save_revision(
            &moved_again,
            &made("2030-01-01T11:01:00Z", "Set the WAN to port 3"),
            WindowAfter::Pending { deadline: at("2030-01-01T11:02:30Z") },
        )
        .unwrap();

    assert_eq!(joined.id, RevisionId(3));
    assert_eq!(store.state().unwrap(), moved_again);
    assert_eq!(
        store.window().unwrap(),
        Some(Window { reverts_to: RevisionId(1), deadline: at("2030-01-01T11:02:30Z") }),
        "it still reverts to the last confirmed revision"
    );
}

#[test]
fn the_windows_deadline_can_move() {
    let (mut store, moved) = with_revision_1();
    let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
    store.save_revision(&moved, &made("2030-01-01T11:00:00Z", "Set the WAN to port 4"), pending).unwrap();

    store.move_deadline(at("2030-01-01T09:01:30Z")).unwrap();

    assert_eq!(store.window().unwrap().map(|w| w.deadline), Some(at("2030-01-01T09:01:30Z")));
}

#[test]
fn an_open_window_is_still_there_when_the_file_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let mut store = SqliteStore::open(&path).unwrap();
        store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
        let pending = WindowAfter::Pending { deadline: at("2030-01-01T11:01:30Z") };
        store.save_revision(&activated(), &made("2030-01-01T11:00:00Z", "Rolled back to revision 1"), pending).unwrap();
    }

    let store = SqliteStore::open(&path).unwrap();

    assert_eq!(
        store.window().unwrap(),
        Some(Window { reverts_to: RevisionId(1), deadline: at("2030-01-01T11:01:30Z") })
    );
}

#[test]
fn revisions_saved_before_reverts_existed_keep_their_numbers_and_the_next_follows_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        // A store as the core before this one left it: three migrations, and two revisions.
        let db = Connection::open(&path).unwrap();
        for migration in &MIGRATIONS[..3] {
            db.execute_batch(migration).unwrap();
        }
        db.pragma_update(None, "user_version", 3).unwrap();
        for summary in ["Activated", "Set the WAN to port 4"] {
            db.execute(
                "INSERT INTO revisions (made_at, account, via, summary, document) VALUES (?1, 'root', 'web', ?2, ?3)",
                params!["2030-01-01T10:00:00Z", summary, serde_json::to_string(&activated()).unwrap()],
            )
            .unwrap();
        }
    }

    let mut store = SqliteStore::open(&path).unwrap();
    let next = store
        .save_revision(&activated(), &made("2030-01-01T11:00:00Z", "Rolled back to revision 1"), WindowAfter::Unchanged)
        .unwrap();

    let summaries: Vec<_> = store.revisions().unwrap().into_iter().map(|r| (r.id, r.status.summary)).collect();
    assert_eq!(
        summaries,
        [
            (RevisionId(1), "Activated".to_string()),
            (RevisionId(2), "Set the WAN to port 4".to_string()),
            (RevisionId(3), "Rolled back to revision 1".to_string())
        ]
    );
    assert_eq!(next.id, RevisionId(3));
    assert_eq!(store.revisions().unwrap()[0].status.made_by, Some(root_on_the_web()));
}

#[test]
fn a_session_is_found_by_its_token_hash_and_only_by_it() {
    let mut store = SqliteStore::open_in_memory().unwrap();

    store.add_session("hash-1", &AccountId::root(), None).unwrap();

    assert_eq!(store.session_account("hash-1").unwrap(), Some(AccountId::root()));
    assert_eq!(store.session_account("hash-2").unwrap(), None);
}

#[test]
fn a_session_tells_the_device_it_was_started_on_if_any() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    store.add_session("on-the-phone", &AccountId::root(), Some(&DeviceId("1".into()))).unwrap();
    store.add_session("on-no-device", &AccountId::root(), None).unwrap();

    assert_eq!(store.session_device("on-the-phone").unwrap(), Some(DeviceId("1".into())));
    assert_eq!(store.session_device("on-no-device").unwrap(), None);
    assert_eq!(store.session_device("no-session").unwrap(), None);
}

#[test]
fn the_state_setup_left_is_there_while_activates_window_is_open_and_not_once_it_is_confirmed() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let setup = State { driving_setup: Some(DeviceId("1".into())), ..State::default() };
    store.save_state(&setup).unwrap();
    assert_eq!(store.setup_snapshot().unwrap(), None, "before Activate");
    let activated = State { activated: true, driving_setup: None, ..setup.clone() };

    store
        .save_revision(
            &activated,
            &made("2030-01-01T11:00:00Z", "Activated"),
            WindowAfter::Activation { deadline: at("2030-01-01T11:01:30Z") },
        )
        .unwrap();

    assert_eq!(store.setup_snapshot().unwrap(), Some(setup));
    assert!(store.window().unwrap().unwrap().activates());
    store.close_window().unwrap();
    assert_eq!(store.setup_snapshot().unwrap(), None, "confirmed");
}

#[test]
fn ending_the_sessions_started_on_a_device_ends_those_alone() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let (tablet, laptop) = (DeviceId("1".into()), DeviceId("2".into()));
    store.add_session("on-the-tablet", &AccountId::root(), Some(&tablet)).unwrap();
    store.add_session("on-the-tablet-too", &AccountId::root(), Some(&tablet)).unwrap();
    store.add_session("on-the-laptop", &AccountId::root(), Some(&laptop)).unwrap();
    store.add_session("on-no-device", &AccountId::root(), None).unwrap();

    store.end_sessions_on(&tablet).unwrap();

    let signed_in = |hash| store.session_account(hash).unwrap().is_some();
    assert!(!signed_in("on-the-tablet") && !signed_in("on-the-tablet-too"));
    assert!(signed_in("on-the-laptop") && signed_in("on-no-device"));
}

#[test]
fn everything_is_still_there_when_the_file_is_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deeper/store.sqlite");
    let mut state = State::default();
    let seen = {
        let mut store = SqliteStore::open(&path).unwrap();
        let seen = store
            .record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T10:00:00Z"))
            .unwrap();
        state.devices.insert(
            seen.id.clone(),
            DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::untrusted(), paused: false, icon: None },
        );
        store.save_state(&state).unwrap();
        store.save_wizard_place(&WizardPlace { step: Step::Ready, furthest_step: Step::Ready }).unwrap();
        store.add_session("hash-1", &AccountId::root(), None).unwrap();
        let switch = found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), None);
        store.record_infrastructure(&switch, InfrastructureKind::Switch, at("2030-01-01T10:00:00Z")).unwrap();
        seen
    };

    let store = SqliteStore::open(&path).unwrap();

    assert_eq!(store.state().unwrap(), state);
    assert_eq!(store.seen_devices().unwrap(), vec![seen]);
    assert_eq!(store.wizard_place().unwrap().step, Step::Ready);
    assert_eq!(store.session_account("hash-1").unwrap(), Some(AccountId::root()));
    assert_eq!(store.seen_infrastructure().unwrap().len(), 1);
}

#[test]
fn the_highest_number_an_owners_own_group_had_is_kept_whatever_states_come_after() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let with = |numbers: &[u32]| {
        let mut state = activated();
        for n in numbers {
            let spec = crate::state::GroupSpecPatch { name: Some(format!("Group {n}")), ..Default::default() };
            state.groups.insert(GroupId::own(*n), spec.created(&GroupId::own(*n)).unwrap());
        }
        state
    };
    assert_eq!(store.last_own_group().unwrap(), 0, "none was ever made");

    store.save_state(&with(&[1])).unwrap();
    store.save_revision(&with(&[1, 2]), &made("2030-01-01T10:00:00Z", "Created"), WindowAfter::Unchanged).unwrap();
    // Group 2 deleted, and then a rollback to before group 1 was made.
    store.save_revision(&with(&[1]), &made("2030-01-01T10:01:00Z", "Deleted"), WindowAfter::Unchanged).unwrap();
    store.save_revision(&activated(), &made("2030-01-01T10:02:00Z", "Rolled back"), WindowAfter::Unchanged).unwrap();

    assert_eq!(store.last_own_group().unwrap(), 2);
    assert_eq!(store.state().unwrap().next_own_group(store.last_own_group().unwrap()), 3);
    let reopened = SqliteStore::from_image(&store.image().unwrap()).unwrap();
    assert_eq!(reopened.last_own_group().unwrap(), 2, "the configuration file keeps it");
}

// ---- a power cut (#280) ----

use crate::store::power_cut::Disk;

/// A store in the file `store.sqlite` on `disk`, with the tablet's lease and revision 1.
fn on_a_card(disk: &Disk) -> SqliteStore {
    let mut store = SqliteStore::open_on(disk, "store.sqlite").unwrap();
    store.record_lease(&lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet")), at("2030-01-01T09:00:00Z")).unwrap();
    store.save_revision(&activated(), &made("2030-01-01T10:00:00Z", "Activated"), WindowAfter::Unchanged).unwrap();
    store
}

#[test]
fn a_revision_answered_as_saved_is_there_after_the_power_is_cut() {
    let disk = Disk::new();
    let mut store = on_a_card(&disk);
    let mut second = activated();
    second.wan_port = Some(4);

    store.save_revision(&second, &made("2030-01-01T11:00:00Z", "WAN on port 4"), WindowAfter::Unchanged).unwrap();
    let after = disk.after_power_cut();

    let store = SqliteStore::open_on(&after, "store.sqlite").unwrap();
    assert_eq!(store.revisions().unwrap().len(), 2);
    assert_eq!(store.state().unwrap(), second);
    assert_eq!(store.seen_devices().unwrap().len(), 1, "the lease heard before it is there too");
}

#[test]
fn lease_renewals_with_nothing_new_write_once_an_hour_and_sync_nothing() {
    let disk = Disk::new();
    let mut store = on_a_card(&disk);
    let mut renewed = lease("02:00:00:00:00:01", "192.0.2.10", Some("tablet"));
    renewed.client = Some(DhcpClient { vendor_class: None, parameter_request_list: vec![1, 3, 6] });
    store.record_lease(&renewed, at("2030-01-01T11:00:00Z")).unwrap();
    let (synced, written) = (disk.syncs(), disk.writes());

    let minutes = |from: i64, until: i64| (from..until).map(jiff::SignedDuration::from_mins);
    for later in minutes(1, 60) {
        store.record_lease(&renewed, at("2030-01-01T11:00:00Z") + later).unwrap();
    }

    assert_eq!(disk.writes(), written, "an hour of renewals wrote nothing");
    assert_eq!(store.seen_devices().unwrap()[0].last_seen, at("2030-01-01T11:59:00Z"), "each is told");
    assert_eq!(store.seen_device_at("192.0.2.10").unwrap().unwrap().last_seen, at("2030-01-01T11:59:00Z"));
    store.record_lease(&renewed, at("2030-01-01T12:00:00Z")).unwrap();
    let hourly = disk.writes();
    assert!(hourly > written, "the time is written an hour later");
    for later in minutes(61, 120) {
        store.record_lease(&renewed, at("2030-01-01T11:00:00Z") + later).unwrap();
    }
    assert_eq!(disk.writes(), hourly);
    assert_eq!(disk.syncs(), synced, "two hours of renewals synced nothing");
    let after = SqliteStore::open_on(&disk.after_power_cut(), "store.sqlite").unwrap();
    assert_eq!(after.revisions().unwrap().len(), 1, "a power cut after them leaves the store whole");
}

#[test]
fn a_lease_that_says_anything_new_is_written_at_once() {
    let told = |vendor_class: &str| {
        Some(DhcpClient { vendor_class: Some(vendor_class.into()), parameter_request_list: vec![1, 3] })
    };
    let tablet = |ip: &str, hostname: &str, client: Option<DhcpClient>| Lease {
        client,
        ..lease("02:00:00:00:00:01", ip, Some(hostname))
    };
    let disk = Disk::new();
    let mut store = on_a_card(&disk);
    let renewed = [
        tablet("192.0.2.11", "tablet", None),
        tablet("192.0.2.11", "new-tablet", None),
        tablet("192.0.2.11", "new-tablet", told("android-dhcp-14")),
        tablet("192.0.2.11", "new-tablet", told("android-dhcp-15")),
    ];

    for (minute, renewed) in (1..).zip(renewed) {
        let written = disk.writes();
        let at = at("2030-01-01T09:00:00Z") + jiff::SignedDuration::from_mins(minute);
        let seen = store.record_lease(&renewed, at).unwrap();
        assert!(disk.writes() > written, "{renewed:?}");
        assert_eq!(seen.last_seen, at);
        assert_eq!(seen.hostname, renewed.hostname);
    }
    // Nor does a clock that was set back leave the later time.
    let earlier = at("2030-01-01T08:00:00Z");
    let seen = store.record_lease(&tablet("192.0.2.11", "new-tablet", None), earlier).unwrap();
    assert_eq!(seen.last_seen, earlier);
    assert_eq!(seen.told.vendor_class.as_deref(), Some("android-dhcp-15"));
}

#[test]
fn what_a_switch_does_again_and_again_is_written_once() {
    let disk = Disk::new();
    let mut store = on_a_card(&disk);
    let at = at("2030-01-01T10:00:00Z");
    let item = found("02:00:00:00:00:21", "192.0.2.21", Some("hall-switch"), Some("Example GS-8"));
    let switch = store.record_infrastructure(&item, InfrastructureKind::Switch, at).unwrap();
    let heard = |store: &mut SqliteStore, minute: i64| {
        let at = at + jiff::SignedDuration::from_mins(minute);
        let item = HeardItem { ip_address: Some("192.0.2.21"), name: Some("hall-switch"), model: None };
        store.record_heard_infrastructure("02:00:00:00:00:21", InfrastructureKind::Switch, &item, at).unwrap();
        store.record_radius_request("192.0.2.21", at).unwrap();
        store.record_connected_unasked(&switch.id, at).unwrap();
        store.record_over_wifi(&switch.id).unwrap();
        disk.writes()
    };

    let once = heard(&mut store, 1);
    let again = heard(&mut store, 2);

    assert_eq!(again, once);
    let kept = store.seen_infrastructure_item(&switch.id).unwrap().unwrap();
    let first = Some(at + jiff::SignedDuration::from_mins(1));
    assert_eq!((kept.radius_asked, kept.connected_unasked, kept.over_wifi), (first, first, true));
}

#[test]
fn what_the_box_heard_before_a_revision_is_on_the_disk_with_it() {
    let disk = Disk::new();
    let mut store = on_a_card(&disk);
    store.record_lease(&lease("02:00:00:00:00:02", "192.0.2.11", Some("laptop")), at("2030-01-01T11:00:00Z")).unwrap();
    let synced = disk.syncs();

    store.save_revision(&activated(), &made("2030-01-01T11:01:00Z", "Laptop named"), WindowAfter::Unchanged).unwrap();

    assert!(disk.syncs() > synced, "the revision synced");
    let after = SqliteStore::open_on(&disk.after_power_cut(), "store.sqlite").unwrap();
    assert_eq!(after.seen_devices().unwrap().len(), 2, "the laptop's lease came before it");
}

#[test]
fn a_file_stores_image_opens_in_memory_as_a_configuration_files_does() {
    let disk = Disk::new();
    let mut store = on_a_card(&disk);

    let image = store.image().unwrap();

    let restored = SqliteStore::from_image(&image).unwrap();
    assert_eq!(restored.revisions().unwrap().len(), 1);
    assert_eq!(restored.state().unwrap(), activated());
}

#[test]
fn what_is_kept_of_a_plugin_reads_back_and_a_removal_marks_it_with_its_revision() {
    let mut store = SqliteStore::open_in_memory().unwrap();
    let (example, other): (PluginId, PluginId) = ("example".parse().unwrap(), "other".parse().unwrap());
    let kept = KeptPlugin {
        version: Some("1.1.0".parse().unwrap()),
        failed: "1.2.0".parse().ok(),
        filter: Some(crate::name_lists::KeptFilter {
            said: wrenway_plugin::Filter { groups: "groups".into(), ..Default::default() },
            before: vec![wrenway_plugin::NameList { urls: vec!["https://example.com/list.txt".into()] }],
        }),
        erase: false,
    };
    store.keep_plugin(&example, &kept).unwrap();
    assert_eq!(store.kept_plugins().unwrap(), [(example.clone(), kept.clone())].into());

    let removed = [example.clone(), other.clone()];
    let removing = made("2030-01-01T10:00:00Z", "Removed plugins");
    store.save_revision_removing(&activated(), &removing, WindowAfter::Unchanged, &removed).unwrap();

    let marked = [
        (example.clone(), KeptPlugin { erase: true, ..kept }),
        (other.clone(), KeptPlugin { erase: true, ..KeptPlugin::default() }),
    ];
    assert_eq!(store.kept_plugins().unwrap(), marked.clone().into());
    // Any other change leaves the marks as they are.
    let later = made("2030-01-01T11:00:00Z", "Named a device");
    store.save_revision(&activated(), &later, WindowAfter::Unchanged).unwrap();
    assert_eq!(store.kept_plugins().unwrap(), marked.into());
    store.forget_plugin(&example).unwrap();
    assert_eq!(store.kept_plugins().unwrap().keys().collect::<Vec<_>>(), [&other]);
}

#[test]
fn the_plugins_numbers_only_grow() {
    let mut store = SqliteStore::open_in_memory().unwrap();

    assert_eq!(store.plugin_index_serial().unwrap(), 0);
    store.save_plugin_index_serial(7).unwrap();
    assert_eq!(store.plugin_index_serial().unwrap(), 7);

    assert_eq!(store.next_plugin_area(0).unwrap(), 1);
    assert_eq!(store.next_plugin_area(0).unwrap(), 2);
    assert_eq!(store.next_plugin_area(40).unwrap(), 41, "the HAL knows a higher one than this store");
    assert_eq!(store.next_plugin_area(2).unwrap(), 42);
}
