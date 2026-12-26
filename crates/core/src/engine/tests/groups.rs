//! The engine's tests: access groups.

use super::*;

pub(super) fn rename_group(name: &str) -> GroupSpecPatch {
    GroupSpecPatch { name: Some(name.into()), ..Default::default() }
}

#[tokio::test]
pub(super) async fn the_built_in_groups_are_listed_and_each_is_read_by_its_id() {
    let (engine, _mock) = connected_engine().await;

    let names: Vec<_> = engine.groups().unwrap().into_iter().map(|g| g.spec.name).collect();

    assert_eq!(names, ["Home", "Visitors", "Untrusted", "Black hole"]);
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().spec.name, "Untrusted");
    let Err(Error::Refused(refusal)) = engine.group(&GroupId("garage".into())) else { panic!("garage was found") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    assert_eq!(refusal.message(), "There is no access group garage.");
}

#[tokio::test]
pub(super) async fn home_renamed_keeps_its_new_name_and_it_is_announced() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let renamed = engine.update_group(&GroupId::home(), &rename_group("Family"), None, None).await.unwrap();

    assert_eq!(renamed.spec.name, "Family");
    assert_eq!(engine.group(&GroupId::home()).unwrap(), renamed);
    assert_eq!(live.try_recv().unwrap(), Changed::Group(renamed));
    assert_eq!(mock.calls(), vec![], "a name changes nothing at the HAL");
}

#[tokio::test]
pub(super) async fn a_fixed_group_keeps_its_name_and_nothing_is_announced() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    let err = engine.update_group(&GroupId::visitors(), &rename_group("Guests"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "fixed_group"));
    assert_eq!(engine.group(&GroupId::visitors()).unwrap().spec.name, "Visitors");
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
pub(super) async fn renaming_a_group_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_group(&GroupId("garage".into()), &rename_group("Garage"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
}

#[tokio::test]
pub(super) async fn a_group_name_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), None, None).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());

    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
}

#[tokio::test]
pub(super) async fn a_built_in_group_can_not_be_deleted() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    for id in GroupId::built_in() {
        let name = engine.group(&id).unwrap().spec.name;
        let refusal = refused(engine.delete_group(&id, &GroupId::home(), None, None).await);
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "built_in"), "for {id}");
        assert_eq!(refusal.message(), format!("{name} is built in: it can't be deleted."));
    }
    let refusal = refused(engine.delete_group(&GroupId("garage".into()), &GroupId::untrusted(), None, None).await);
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    assert_eq!(engine.groups().unwrap().len(), 4);
    assert!(live.try_recv().is_err(), "nothing was announced");
}

// ---- access groups an owner creates ----

pub(super) fn named(name: &str) -> GroupSpecPatch {
    GroupSpecPatch { name: Some(name.into()), ..Default::default() }
}

/// The access group `id` as the HAL was last handed it in the reachability area.
fn routed_group(mock: &MockHal, id: &str) -> Option<AccessGroup> {
    mock.reachability()?.groups.into_iter().find(|g| g.id == id)
}

#[tokio::test]
pub(super) async fn a_new_group_gets_the_next_id_a_subnet_and_a_vlan_of_its_own_and_a_household_groups_rules() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let mut live = engine.subscribe();

    let kids = engine.create_group(&named(" Kids "), root_on_the_web()).await.unwrap();

    assert_eq!((kids.id.0.as_str(), kids.spec.name.as_str()), ("1", "Kids"));
    assert!(!kids.spec.management && !kids.spec.paused && !kids.status.built_in && !kids.status.fixed);
    let others: Vec<_> = engine.groups().unwrap().into_iter().filter(|g| g.id != kids.id).collect();
    let subnet = kids.spec.subnet.expect("a subnet picked for it");
    assert!(others.iter().all(|g| !g.spec.subnet.unwrap().overlaps(&subnet)), "{subnet} is its own");
    assert_eq!(kids.spec.vlan, Some(50), "the lowest multiple of 10 no other group has");
    let ids: Vec<String> = engine.groups().unwrap().into_iter().map(|g| g.id.0).collect();
    assert_eq!(ids, ["home", "1", "visitors", "untrusted", "black_hole"], "offered after Home");
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    // Every group, so that clients list it in its place.
    assert!(announced.contains(&Changed::Groups(engine.groups().unwrap())), "{announced:?}");
    assert_eq!(summaries(&engine).last().unwrap(), "Created access group \"Kids\"");
    // At the HAL: it reaches its own devices and the internet, not the management, with no throttle.
    let routed = AccessGroup {
        id: "1".into(),
        devices: vec![],
        reaches: vec!["1".into()],
        internet: true,
        management: false,
        captive: false,
        sites: false,
    };
    assert_eq!(routed_group(&mock, "1"), Some(routed));
    let networks = mock.networks().unwrap();
    assert!(networks.groups.iter().any(|g| g.id == "1" && g.vlan == Some(50)), "{networks:?}");

    engine.update_device(&tablet, &move_to(kids.id.clone()), root_on_the_web(), None).await.unwrap();

    assert_eq!(routed_group(&mock, "1").unwrap().devices, ["02:00:00:00:00:01"]);
    assert!(mock.rate_limits().unwrap().groups.iter().all(|g| g.devices.is_empty()), "no throttle");
    let dhcp = mock.dhcp().unwrap();
    assert!(dhcp.groups.iter().any(|g| g.id == "1" && g.devices == ["02:00:00:00:00:01"]), "{dhcp:?}");
}

#[tokio::test]
pub(super) async fn a_group_needs_a_name_of_its_own() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();

    for name in ["kids", "Visitors"] {
        let refusal = refused(engine.create_group(&named(name), root_on_the_web()).await);
        assert_eq!(
            (refusal.code(), refusal.message()),
            ("name_taken", format!("There is an access group called \"{name}\" already.").as_str())
        );
    }
    let refusal = refused(engine.create_group(&GroupSpecPatch::default(), root_on_the_web()).await);
    assert_eq!(refusal.code(), "invalid_name");
    let refusal = refused(engine.update_group(&GroupId::home(), &rename_group("KIDS"), root_on_the_web(), None).await);
    assert_eq!(refusal.code(), "name_taken");
    assert_eq!(engine.groups().unwrap().len(), 5);
}

#[tokio::test]
pub(super) async fn an_owners_group_is_renamed_paused_and_given_management_access_as_home_is() {
    let (engine, mock, _tablet) = activated_with_a_tablet().await;
    let kids = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();

    engine.update_group(&kids.id, &rename_group("Children"), root_on_the_web(), None).await.unwrap();
    let paused = engine.update_group(&kids.id, &pause_group(true), root_on_the_web(), None).await.unwrap();
    let management = GroupSpecPatch { management: Some(true), ..Default::default() };
    engine.update_group(&kids.id, &management, root_on_the_web(), None).await.unwrap();

    assert_eq!((paused.spec.name.as_str(), paused.status.access), ("Children", Access::Paused));
    assert!(engine.confirm_window().unwrap().is_some(), "management access turned on is risky");
    let routed = routed_group(&mock, "1").unwrap();
    assert!(routed.management && routed.reaches.contains(&"infrastructure".to_string()), "{routed:?}");
}

/// A change to which groups a group may connect to.
fn connects_to(groups: &[&str]) -> GroupSpecPatch {
    let reaches = groups.iter().map(|id| GroupId(id.to_string())).collect();
    GroupSpecPatch { reaches: Some(reaches), ..Default::default() }
}

#[tokio::test]
pub(super) async fn home_connects_to_a_new_group_until_the_owner_says_otherwise_and_a_deleted_one_is_nowhere() {
    let (engine, mock, _tablet) = activated_with_a_tablet().await;
    let reaches = |id: &str| routed_group(&mock, id).unwrap().reaches;
    let things = engine.create_group(&named("Things"), root_on_the_web()).await.unwrap();
    assert_eq!(reaches("home"), ["home", "1", "untrusted", "visitors", "infrastructure"]);
    assert_eq!(reaches("1"), ["1"], "and it to nobody");

    engine.update_group(&GroupId::visitors(), &connects_to(&["1"]), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &connects_to(&["visitors"]), root_on_the_web(), None).await.unwrap();

    assert_eq!(reaches("home"), ["home", "visitors", "infrastructure"]);
    assert_eq!((reaches("visitors"), reaches("1")), (vec!["1".to_string()], vec!["1".to_string()]));
    assert!(engine.confirm_window().unwrap().is_none(), "it cuts nobody off from the router");
    assert_eq!(
        summaries(&engine)[summaries(&engine).len() - 2..],
        [
            "Let access group \"Visitors\" connect to Things",
            "Stopped access group \"Home\" connecting to Things, Untrusted"
        ]
    );

    engine.delete_group(&things.id, &GroupId::untrusted(), root_on_the_web(), None).await.unwrap();

    assert!(reaches("visitors").is_empty());
    assert!(engine.group(&GroupId::visitors()).unwrap().spec.reaches.is_empty());
}

#[tokio::test]
pub(super) async fn a_group_connects_to_no_group_that_isnt_there_nor_to_the_black_hole() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;

    for (group, code) in
        [("garage", "no_such_group"), ("infrastructure", "no_such_group"), ("black_hole", "black_hole")]
    {
        let changed = engine.update_group(&GroupId::home(), &connects_to(&[group]), root_on_the_web(), None).await;
        assert_eq!(refused(changed).code(), code, "for {group}");
        let new = GroupSpecPatch { reaches: connects_to(&[group]).reaches, ..named("Things") };
        assert_eq!(refused(engine.create_group(&new, root_on_the_web()).await).code(), code, "for {group}");
    }
}

#[tokio::test]
pub(super) async fn deleting_a_group_moves_its_devices_where_the_owner_said_and_drops_it_from_its_schedules() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let kids = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();
    engine.update_device(&tablet, &move_to(kids.id.clone()), root_on_the_web(), None).await.unwrap();
    engine
        .create_schedule(&every_day("Bedtime", std::slice::from_ref(&kids.id), "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let both = every_day("Dinner", &[GroupId::home(), kids.id.clone()], "18:00", "19:00");
    engine.create_schedule(&both, root_on_the_web()).await.unwrap();
    let before = engine.revisions().unwrap().last().unwrap().id;

    engine.delete_group(&kids.id, &GroupId::visitors(), root_on_the_web(), None).await.unwrap();

    assert_eq!(refused(engine.group(&kids.id)).code(), "no_such_group");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::visitors());
    let schedules: Vec<_> = engine.schedules().unwrap().into_iter().map(|s| (s.spec.name, s.spec.groups)).collect();
    assert_eq!(schedules, [("Dinner".to_string(), vec![GroupId::home()])]);
    assert_eq!(
        summaries(&engine).last().unwrap(),
        "Deleted access group \"Kids\", moved its device to Visitors and deleted schedule \"Bedtime\", which covered only it"
    );
    assert_eq!(routed_group(&mock, "1"), None, "gone from the HAL");
    assert_eq!(routed_group(&mock, "visitors").unwrap().devices, ["02:00:00:00:00:01"]);

    // A rollback brings it back, with its device and its schedules.
    engine.roll_back(before, root_on_the_web(), None).await.unwrap();

    assert_eq!(engine.group(&kids.id).unwrap().spec, kids.spec);
    assert_eq!(engine.device(&tablet).unwrap().spec.group, kids.id);
    assert_eq!(engine.schedules().unwrap().len(), 2);
    assert_eq!(routed_group(&mock, "1").unwrap().devices, ["02:00:00:00:00:01"]);
}

#[tokio::test]
pub(super) async fn a_deleted_groups_devices_go_to_untrusted_unless_told_and_never_to_it_or_nowhere() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let kids = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();
    engine.update_device(&tablet, &move_to(kids.id.clone()), root_on_the_web(), None).await.unwrap();

    for (to, code) in [(kids.id.clone(), "same_group"), (GroupId("garage".into()), "no_such_group")] {
        let refusal = refused(engine.delete_group(&kids.id, &to, root_on_the_web(), None).await);
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, code), "to {to}");
    }
    let changeset = changeset(serde_json::json!([{ "op": "delete_group", "id": "1" }]));
    engine.apply(&changeset, root_on_the_web(), None).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    assert_eq!(summaries(&engine).last().unwrap(), "Deleted access group \"Kids\" and moved its device to Untrusted");
}

#[tokio::test]
pub(super) async fn a_deleted_groups_id_is_never_used_again_not_even_after_a_rollback() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    let activated = RevisionId(1);
    let first = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();
    engine.delete_group(&first.id, &GroupId::untrusted(), root_on_the_web(), None).await.unwrap();

    let second = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();
    engine.roll_back(activated, root_on_the_web(), None).await.unwrap();
    let third = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();

    assert_eq!([first.id.0, second.id.0, third.id.0], ["1", "2", "3"]);
}

#[tokio::test]
pub(super) async fn deleting_a_group_with_management_access_is_risky() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    let spec = GroupSpecPatch { management: Some(true), ..named("Office") };
    let office = engine.create_group(&spec, root_on_the_web()).await.unwrap();
    let window = engine.confirm_window().unwrap().expect("created with management access: risky");
    engine.confirm(window.id, window.id, root_on_the_web()).await.unwrap();

    engine.delete_group(&office.id, &GroupId::untrusted(), root_on_the_web(), None).await.unwrap();

    assert!(engine.confirm_window().unwrap().is_some());
}

#[tokio::test]
pub(super) async fn the_device_you_use_is_never_moved_where_it_is_cut_off_by_deleting_its_group() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let spec = GroupSpecPatch { management: Some(true), ..named("Office") };
    let office = engine.create_group(&spec, root_on_the_web()).await.unwrap();
    engine.update_device(&tablet, &move_to(office.id.clone()), root_on_the_web(), None).await.unwrap();
    let window = engine.confirm_window().unwrap().unwrap();
    engine.confirm(window.id, window.status.revisions.last().unwrap().id, root_on_the_web()).await.unwrap();

    let refusal =
        refused(engine.delete_group(&office.id, &GroupId::untrusted(), root_on_the_web(), Some(&tablet)).await);
    assert_eq!(refusal.code(), "cuts_your_own_access");

    engine.delete_group(&office.id, &GroupId::home(), root_on_the_web(), Some(&tablet)).await.unwrap();
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
}

#[tokio::test]
pub(super) async fn a_preview_shows_a_group_created_and_one_deleted() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    let kids = engine.create_group(&named("Kids"), root_on_the_web()).await.unwrap();

    let changeset = changeset(serde_json::json!([
        { "op": "delete_group", "id": "1" },
        { "op": "create_group", "spec": { "name": "Guests" } },
    ]));
    let preview = engine.preview(&changeset, None).await.unwrap();

    let groups: Vec<_> = preview
        .status
        .diff
        .iter()
        .filter_map(|d| match d {
            Difference::Groups { id, before, after } => Some((
                id.0.clone(),
                before.as_ref().map(|g| g.spec.name.clone()),
                after.as_ref().map(|g| g.spec.name.clone()),
            )),
            _ => None,
        })
        .collect();
    // Home changes too: it may connect to every group.
    let home = ("home".into(), Some("Home".into()), Some("Home".into()));
    assert_eq!(groups, [home, ("1".into(), Some("Kids".into()), None), ("2".into(), None, Some("Guests".into()))]);
    assert_eq!(
        preview.status.summary.as_deref(),
        Some("Deleted access group \"Kids\"; Created access group \"Guests\"")
    );
    assert_eq!(engine.group(&kids.id).unwrap(), kids, "nothing changed");
}
