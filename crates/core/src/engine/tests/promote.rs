//! The engine's tests: promoting a device out of Untrusted.

use super::*;

/// The rate limits area as the HAL gets it: Untrusted throttled to a megabit each way, with these
/// hardware addresses in it.
pub(super) fn throttled(untrusted: &[&str]) -> RateLimits {
    RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: untrusted.iter().map(|d| d.to_string()).collect(),
            download_kbps: Some(1000),
            upload_kbps: Some(1000),
        }],
    }
}

/// The areas the HAL was handed since the calls were last cleared, without the clock's readings.
pub(super) fn handed(mock: &MockHal) -> Vec<Call> {
    mock.calls().into_iter().filter(|call| *call != Call::Now).collect()
}

#[tokio::test]
pub(super) async fn a_device_in_untrusted_is_throttled_and_once_promoted_the_hal_routes_it_in_its_new_group_unthrottled()
 {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:01"])));
    mock.clear_calls();

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    // Its new group's rules first, then the DHCP server serves it from Home's subnet. The networks
    // area stays as it is: every group has its subnet whoever is in it.
    assert_eq!(
        handed(&mock),
        vec![
            Call::ApplyReachability(activated_area(routed(&["02:00:00:00:00:01"], &[], &[]), &[])),
            Call::ApplyRateLimits(throttled(&[])),
            Call::ApplyRadius(answered(&engine, &["02:00:00:00:00:01"], &[], &[])),
            Call::ApplyDhcp(served_from(&["02:00:00:00:00:01"], &[], &[])),
        ]
    );
    assert_eq!(summaries(&engine), ["Activated", "Moved device \"tablet\" to Home"]);
}

#[tokio::test]
pub(super) async fn the_same_move_takes_a_device_between_any_two_groups_and_back_into_untrusteds_throttle() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let mac = "02:00:00:00:00:01";

    engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None).await.unwrap();
    assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[mac], &[]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    engine.update_device(&tablet, &move_to(GroupId::black_hole()), root_on_the_web(), None).await.unwrap();
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &[mac])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[], &[mac]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[mac])));
}

#[tokio::test]
pub(super) async fn a_promotion_survives_a_restart_of_the_core_and_the_hal_that_connects_gets_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let tablet = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        tablet
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(mock.reachability().unwrap().groups, routed(&["02:00:00:00:00:01"], &[], &[]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));
}
