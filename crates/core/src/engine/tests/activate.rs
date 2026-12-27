//! The engine's tests: activate.

use super::*;

pub(super) const PASSWORD: &str = "otter-maple-canyon-ember-417";

pub(super) fn root_on_the_web() -> Option<Author> {
    Some(Author { account: AccountId::root(), via: Via::Web })
}

pub(super) async fn engine_with_password() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = connected_engine().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    (engine, mock)
}

pub(super) fn refusal(result: Result<Revision, Error>) -> Refusal {
    match result {
        Err(Error::Refused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
pub(super) async fn the_device_that_saves_the_password_drives_setup_in_home_and_only_setup_is_announced() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    let tablet = DeviceId("1".into());
    let mut live = engine.subscribe();

    engine.save_password(PASSWORD, None, Some(&tablet)).await.unwrap();

    let Ok(Changed::Setup(setup)) = live.try_recv() else { panic!("setup is announced") };
    assert_eq!((setup.status.password_saved, setup.status.driven_by), (true, Some(tablet.clone())));
    assert!(live.try_recv().is_err(), "and nothing else: the tablet was in Home already, as every device found");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
}

#[tokio::test]
pub(super) async fn activate_is_refused_before_the_admin_password_exists_and_nothing_changes() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    mock.clear_calls();

    let refused = refusal(engine.activate(root_on_the_web()).await);

    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "needs_password"));
    assert_eq!(refused.message(), "Activate needs the admin password: save it first.");
    assert!(!engine.setup().unwrap().status.activated);
    assert_eq!(engine.revisions().unwrap(), vec![]);
    assert_eq!(mock.calls(), vec![], "the HAL was handed nothing");
}

#[tokio::test]
pub(super) async fn activate_with_no_wan_and_no_internet_makes_revision_1_by_the_hals_clock() {
    let (engine, mock) = engine_with_password().await;
    mock.set_time("2031-06-07T08:09:10Z".parse().unwrap());

    let revision = engine.activate(root_on_the_web()).await.unwrap();

    let expected = Revision {
        id: RevisionId(1),
        status: RevisionStatus {
            made_at: "2031-06-07T08:09:10Z".parse().unwrap(),
            made_by: Some(Author { account: AccountId::root(), via: Via::Web }),
            summary: "Activated".into(),
            same_as_now: true,
        },
    };
    assert_eq!(revision, expected);
    assert_eq!(engine.revisions().unwrap(), vec![expected]);
    assert!(engine.setup().unwrap().status.activated);
    assert_eq!(engine.wans().unwrap()[0].spec.port, None, "no WAN");
    assert_eq!(wan_port(&mock), None);
}

#[tokio::test]
pub(super) async fn activate_is_refused_to_a_request_from_nobody_signed_in() {
    let (engine, _mock) = engine_with_password().await;

    let refused = refusal(engine.activate(None).await);

    assert_eq!((refused.kind, refused.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert!(!engine.setup().unwrap().status.activated);
}

#[tokio::test]
pub(super) async fn devices_placed_on_the_devices_step_are_routed_by_their_groups_from_activate_and_the_black_hole_stays_black_holed()
 {
    let (engine, mock) = engine_with_password().await;
    let macs =
        ["02:00:00:00:00:01", "02:00:00:00:00:02", "02:00:00:00:00:03", "02:00:00:00:00:04", "02:00:00:00:00:05"];
    for (n, mac) in macs.iter().enumerate() {
        engine.observed(lease(mac, &format!("device-{n}"))).await.unwrap();
    }
    let ids: Vec<_> = engine.devices().unwrap().into_iter().map(|d| d.id).collect();
    engine.update_setup(&SetupSpecPatch { step: Some(Step::Devices) }).unwrap();

    // On the Devices step: one in each group, one moved away and back to Untrusted, and the last
    // left where it was found, in Home.
    engine.update_device(&ids[0], &move_to(GroupId::home()), None, None).await.unwrap();
    engine.update_device(&ids[1], &move_to(GroupId::visitors()), None, None).await.unwrap();
    engine.update_device(&ids[2], &move_to(GroupId::home()), None, None).await.unwrap();
    engine.update_device(&ids[2], &move_to(GroupId::untrusted()), None, None).await.unwrap();
    engine.update_device(&ids[3], &move_to(GroupId::black_hole()), None, None).await.unwrap();
    assert_eq!(mock.reachability(), Some(in_setup(&macs)), "before Activate");

    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(
        mock.reachability(),
        Some(activated_area(routed(&[macs[0], macs[4]], &[macs[1]], &[macs[2]]), &[macs[3]]))
    );
}

#[tokio::test]
pub(super) async fn from_activate_on_every_port_but_the_wan_is_served_whether_the_hal_has_listened_there_or_not() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), Vec::<u32>::new(), "before Activate");

    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(dhcp_ports(&mock), vec![2, 3, 4]);
}

#[tokio::test]
pub(super) async fn after_activate_a_device_moved_to_another_group_is_routed_there_at_once() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    engine.activate(root_on_the_web()).await.unwrap();

    engine.update_device(&id, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    assert_eq!(mock.reachability(), Some(activated_area(routed(&["02:00:00:00:00:01"], &[], &[]), &[])));

    engine.update_device(&id, &move_to(GroupId::black_hole()), root_on_the_web(), None).await.unwrap();
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &["02:00:00:00:00:01"])));
}

#[tokio::test]
pub(super) async fn after_activate_a_new_device_lands_in_untrusted_and_is_routed_as_untrusted() {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    assert_eq!(engine.devices().unwrap()[0].spec.group, GroupId::untrusted());
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &["02:00:00:00:00:01"]), &[])));
}

#[tokio::test]
pub(super) async fn nothing_saved_before_activate_is_a_revision() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();

    engine.update_setup(&SetupSpecPatch { step: Some(Step::Password) }).unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
    engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(3), None, None).await.unwrap();
    engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", None, None, None).await.unwrap();
    assert_eq!(engine.revisions().unwrap(), vec![]);

    engine.activate(root_on_the_web()).await.unwrap();

    let ids: Vec<_> = engine.revisions().unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![RevisionId(1)], "history starts at Activate");
    assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet", "what was saved before stays");
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(3));
}

// ---- every change after Activate is a revision ----

pub(super) fn summaries(engine: &Engine) -> Vec<String> {
    engine.revisions().unwrap().into_iter().map(|r| r.status.summary).collect()
}

/// An activated appliance with one device, `tablet`, found after Activate, so in Untrusted, and that
/// device's id.
pub(super) async fn activated_with_a_tablet() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock) = engine_with_password().await;
    the_wan_is_port_1(&engine).await;
    engine.activate(root_on_the_web()).await.unwrap();
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    (engine, mock, id)
}

#[tokio::test]
pub(super) async fn after_activate_each_rename_is_a_revision_by_the_hals_clock_with_who_made_it_and_what_changed() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    mock.set_time("2031-06-07T08:09:10Z".parse().unwrap());

    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();

    let revisions = engine.revisions().unwrap();
    assert_eq!(
        summaries(&engine),
        ["Activated", "Renamed device \"tablet\" to \"Kitchen tablet\"", "Renamed access group \"Home\" to \"Family\""]
    );
    let renamed = &revisions[1];
    assert_eq!(renamed.id, RevisionId(2));
    assert_eq!(renamed.status.made_at, "2031-06-07T08:09:10Z".parse().unwrap());
    assert_eq!(renamed.status.made_by, Some(Author { account: AccountId::root(), via: Via::Web }));
}

#[tokio::test]
pub(super) async fn after_activate_a_move_the_wan_and_a_new_password_are_revisions_too() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    let both =
        DeviceSpecPatch { name: Some("Kitchen tablet".into()), group: Some(GroupId::visitors()), ..Default::default() };
    engine.update_device(&tablet, &both, root_on_the_web(), None).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web(), None).await.unwrap();
    // The WAN is a risky change: it is confirmed before the next change is made.
    engine.confirm(RevisionId(4), RevisionId(4), root_on_the_web()).await.unwrap();
    engine
        .change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", Some(PASSWORD), root_on_the_web(), None)
        .await
        .unwrap();

    assert_eq!(
        summaries(&engine),
        [
            "Activated",
            "Moved device \"tablet\" to Home",
            "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Visitors",
            "Set the WAN to port 4",
            "Changed the password of root",
        ]
    );
}

/// The revisions announced to `live` so far, by their summaries.
pub(super) fn announced_revisions(live: &mut broadcast::Receiver<Changed>) -> Vec<(RevisionId, String)> {
    std::iter::from_fn(|| live.try_recv().ok())
        .filter_map(|changed| match changed {
            Changed::Revision(revision) => Some((revision.id, revision.status.summary)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
pub(super) async fn activate_and_each_change_after_it_announce_their_revision_to_live_subscribers() {
    let (engine, _mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    engine.activate(root_on_the_web()).await.unwrap();
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();

    assert_eq!(
        announced_revisions(&mut live),
        [
            (RevisionId(1), "Activated".into()),
            (RevisionId(2), "Renamed device \"tablet\" to \"Kitchen tablet\"".into()),
            (RevisionId(3), "Renamed access group \"Home\" to \"Family\"".into()),
        ],
        "a change that changes nothing makes no revision to announce"
    );
}

#[tokio::test]
pub(super) async fn the_latest_revisions_come_newest_first_a_hundred_at_a_time() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    for n in 2..=101 {
        engine.update_device(&tablet, &rename(&format!("tablet {n}")), root_on_the_web(), None).await.unwrap();
    }
    let ids = |page: Vec<Revision>| page.into_iter().map(|r| r.id.0).collect::<Vec<_>>();

    let newest = engine.latest_revisions(None).unwrap();
    assert_eq!(ids(newest.clone()), (2..=101).rev().collect::<Vec<_>>());
    assert_eq!(newest[0].status.summary, "Renamed device \"tablet 100\" to \"tablet 101\"");
    assert_eq!(ids(engine.latest_revisions(Some(RevisionId(2))).unwrap()), [1], "the page before");
}

#[tokio::test]
pub(super) async fn before_activate_a_change_announces_no_revision() {
    let (engine, _mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

    assert_eq!(announced_revisions(&mut live), []);
}

#[tokio::test]
pub(super) async fn after_activate_signing_in_and_what_the_appliance_observes_make_no_revision() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    let mut live = engine.subscribe();

    engine.sign_in(&AccountId::root(), PASSWORD, None).await.unwrap();
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(announced_revisions(&mut live), []);
}

#[tokio::test]
pub(super) async fn after_activate_a_change_that_changes_nothing_makes_no_revision() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;

    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &rename_group("Home"), root_on_the_web(), None).await.unwrap();

    assert_eq!(summaries(&engine), ["Activated"]);
}

#[tokio::test]
pub(super) async fn after_activate_a_change_from_nobody_signed_in_is_refused_and_nothing_changes() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let mut live = engine.subscribe();

    let Err(Error::Refused(refusal)) = engine.update_device(&tablet, &rename("Kitchen tablet"), None, None).await
    else {
        panic!("a change from nobody was made")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    assert_eq!(summaries(&engine), ["Activated"]);
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
pub(super) async fn after_activate_a_change_while_no_hal_is_connected_is_refused_since_nothing_can_stamp_it() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    engine.disconnected().await;

    let Err(Error::Refused(refusal)) =
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await
    else {
        panic!("the change was made")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_hal"));
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
    assert_eq!(summaries(&engine), ["Activated"]);
}

#[tokio::test]
pub(super) async fn while_no_hal_is_connected_a_change_is_checked_first_and_one_that_changes_nothing_is_answered() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    engine.disconnected().await;

    let unchanged =
        engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    let Err(Error::Refused(missing)) =
        engine.update_device(&DeviceId("7".into()), &rename("Kitchen tablet"), root_on_the_web(), None).await
    else {
        panic!("device 7 was changed")
    };
    let Err(Error::Refused(empty)) =
        engine.update_group(&GroupId::home(), &rename_group(" "), root_on_the_web(), None).await
    else {
        panic!("the empty name was taken")
    };

    assert_eq!(unchanged.spec.name, "tablet");
    assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_device"));
    assert_eq!((empty.kind, empty.code()), (RefusalKind::Invalid, "invalid_name"));
    assert_eq!(summaries(&engine), ["Activated"]);
}

#[tokio::test]
pub(super) async fn after_activate_renames_survive_a_restart_of_the_core_as_the_current_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let tablet = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
        tablet
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());

    assert_eq!(engine.device(&tablet).unwrap().spec.name, "Kitchen tablet");
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    assert_eq!(engine.revisions().unwrap().len(), 3);
}

/// An activated engine with the tablet, on a store on `disk`, whose power can be cut (#280).
async fn activated_on(disk: &crate::store::power_cut::Disk) -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let engine = Engine::new(SqliteStore::open_on(disk, "store.sqlite").unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    engine.activate(root_on_the_web()).await.unwrap();
    (engine, mock, tablet)
}

#[tokio::test]
pub(super) async fn a_change_answered_as_saved_is_there_after_the_power_is_cut() {
    let disk = crate::store::power_cut::Disk::new();
    let (engine, _mock, tablet) = activated_on(&disk).await;

    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    let after = disk.after_power_cut();

    let engine = Engine::new(SqliteStore::open_on(&after, "store.sqlite").unwrap());
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "Kitchen tablet");
    assert_eq!(engine.revisions().unwrap().len(), 2);
}

#[tokio::test]
pub(super) async fn lease_renewals_alone_cost_the_store_no_synced_write_each() {
    let disk = crate::store::power_cut::Disk::new();
    let (engine, mock, tablet) = activated_on(&disk).await;
    let synced = disk.syncs();
    let start: jiff::Timestamp = "2031-01-01T00:00:00Z".parse().unwrap();

    for minute in 0..30 {
        mock.set_time(start + jiff::SignedDuration::from_mins(minute));
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    }

    assert_eq!(disk.syncs(), synced);
    assert_eq!(
        engine.device(&tablet).unwrap().status.last_seen,
        "2031-01-01T00:29:00Z".parse().unwrap(),
        "each was kept"
    );
}
