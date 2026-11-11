//! PROTOTYPE tests: the core against the mock HAL, in-process and over a real Varlink socket.

use std::{sync::Arc, time::Duration};

use hal_mock::Mock;
use jiff::{Timestamp, ToSpan, tz::TimeZone};
use wrenway_core::*;
use wrenway_hal::*;
use wrenway_hal_varlink::{HalDispatch, VarlinkHal, serve};

fn cfg(store: Option<std::path::PathBuf>) -> Config {
    Config {
        tz_name: "America/New_York".into(),
        confirm_window: Duration::from_secs(90),
        store_path: store,
        hal_dir: std::env::temp_dir().join("wrenway-test-no-plugins"),
        requirements: requirements(),
    }
}
fn always_on(group: &str) -> Schedule {
    let days = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].map(String::from).to_vec();
    Schedule {
        name: "always".into(),
        groups: vec![group.into()],
        blocks: vec![Block { days, start: "00:00".into(), end: "00:00".into() }],
        active: true,
    }
}

#[tokio::test]
async fn primitive_hooks_take_whole_areas_and_only_changed_areas_are_pushed() {
    let mock = Arc::new(Mock::new());
    let core = Core::new(mock.clone(), cfg(None));
    core.connect().await.unwrap();
    let c = mock.converged();
    assert_eq!(c.calls.len(), 6, "every area converged at connect: {:?}", c.calls);
    assert_eq!(c.firewall.unwrap().groups.len(), 4);

    mock.forget_calls();
    core.apply("test", "allow", false, |s| {
        s.group_mut("tablets")?.may_reach.push("visitors".into());
        Ok(())
    })
    .await
    .unwrap();
    let c = mock.converged();
    assert_eq!(c.calls, vec!["Firewall1.Apply"]);
    let tablets = c.firewall.unwrap().groups.into_iter().find(|g| g.group == "tablets").unwrap();
    assert_eq!(tablets.may_reach, vec!["visitors"], "the whole area, not a delta");
}

#[test]
fn base_schedules_end_at_the_right_instant_across_a_dst_change() {
    // A block Saturday 22:00 to Sunday 06:00 in New York, over the night DST ends (2026-11-01).
    let s = Schedule {
        name: "nights".into(),
        groups: vec!["tablets".into()],
        blocks: vec![Block { days: vec!["sat".into()], start: "22:00".into(), end: "06:00".into() }],
        active: true,
    };
    let tz = TimeZone::get("America/New_York").unwrap();
    let mut d = DesiredState::activated();
    d.schedules.push(s);
    let now: Timestamp = "2026-11-01T05:00:00Z".parse().unwrap(); // 01:00 EDT
    let a = areas(&d, now, &tz, "America/New_York", false);
    let e = &a.internet_off.entries[0];
    assert_eq!(e.group, "tablets");
    // 06:00 EST is 11:00Z; a fixed -04:00 offset would wrongly say 10:00Z.
    assert_eq!(e.until.unwrap().to_string(), "2026-11-01T11:00:00Z");
    // Outside the block, nothing is off.
    let later: Timestamp = "2026-11-01T12:00:00Z".parse().unwrap();
    assert!(areas(&d, later, &tz, "America/New_York", false).internet_off.entries.is_empty());
}

#[tokio::test]
async fn core_base_implementation_calls_internet_off_for_a_running_block() {
    let mock = Arc::new(Mock::new());
    let core = Core::new(mock.clone(), cfg(None));
    core.connect().await.unwrap();
    core.apply("test", "schedule", false, |s| {
        s.schedules.push(always_on("tablets"));
        Ok(())
    })
    .await
    .unwrap();
    let c = mock.converged();
    let off = c.internet_off.unwrap().entries;
    assert_eq!(off.len(), 1);
    assert_eq!(off[0].group, "tablets");
    assert!(off[0].until.is_some(), "internet off for G *until T*");
    assert!(c.schedules.is_none(), "the mock didn't take schedules over");
}

#[tokio::test]
async fn a_hal_that_takes_schedules_over_gets_the_schedules_and_no_internet_off_entries() {
    let mock = Arc::new(Mock::new().taking_over_schedules());
    let core = Core::new(mock.clone(), cfg(None));
    let info = core.connect().await.unwrap();
    assert!(info.interfaces.contains(&iface::SCHEDULES1.to_string()));
    core.apply("test", "schedule", false, |s| {
        s.schedules.push(always_on("tablets"));
        Ok(())
    })
    .await
    .unwrap();
    let c = mock.converged();
    assert_eq!(c.schedules.unwrap().schedules[0].name, "always");
    assert!(c.internet_off.unwrap().entries.is_empty());
}

#[tokio::test]
async fn a_hal_too_old_for_a_required_interface_is_refused_by_name() {
    let old: Vec<&str> = iface::PRIMITIVES.iter().copied().filter(|i| *i != iface::INTERNET_OFF1).collect();
    let mock = Arc::new(Mock::new().offering(&old));
    let core = Core::new(mock.clone(), cfg(None));
    match core.connect().await {
        Err(CoreError::Refused(Refused::MissingInterface { needed, .. })) => {
            assert_eq!(needed, iface::INTERNET_OFF1)
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(mock.converged().calls.is_empty(), "nothing is pushed to a refused HAL");
}

#[tokio::test]
async fn a_risky_change_is_pending_until_confirmed() {
    let mock = Arc::new(Mock::new());
    let core = Core::new(mock.clone(), cfg(None));
    core.connect().await.unwrap();
    core.apply("test", "management", true, |s| {
        s.group_mut("tablets")?.management = true;
        Ok(())
    })
    .await
    .unwrap();
    assert!(core.status().await.contains("PENDING"));
    assert!(matches!(core.apply("test", "x", false, |_| Ok(())).await, Err(CoreError::PendingExists(2))));
    core.confirm().await.unwrap();
    core.tick_at(Timestamp::now() + 1.hour()).await;
    assert!(core.history().await.contains("#2   confirmed"));
}

#[tokio::test]
async fn an_unconfirmed_risky_change_reverts_and_the_revert_is_a_revision() {
    let mock = Arc::new(Mock::new());
    let core = Core::new(mock.clone(), cfg(None));
    core.connect().await.unwrap();
    core.apply("test", "management", true, |s| {
        s.group_mut("tablets")?.management = true;
        Ok(())
    })
    .await
    .unwrap();
    let fw = |m: &Mock| m.converged().firewall.unwrap().groups.into_iter().find(|g| g.group == "tablets").unwrap();
    assert!(fw(&mock).management, "applied to the running state at once");
    core.tick_at(Timestamp::now() + 91.seconds()).await;
    assert!(!fw(&mock).management, "reverted after the window");
    let h = core.history().await;
    assert!(h.contains("#2   reverted") && h.contains("#3   confirmed"), "{h}");
}

#[tokio::test]
async fn a_restarted_core_boots_from_the_last_confirmed_revision() {
    let store = std::env::temp_dir().join(format!("wrenway-test-store-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&store);
    {
        let core = Core::new(Arc::new(Mock::new()), cfg(Some(store.clone())));
        core.connect().await.unwrap();
        core.apply("test", "management", true, |s| {
            s.group_mut("tablets")?.management = true;
            Ok(())
        })
        .await
        .unwrap();
    } // the core "crashes" during its confirm window
    let mock = Arc::new(Mock::new());
    let core = Core::new(mock.clone(), cfg(Some(store.clone())));
    core.connect().await.unwrap();
    let tablets = mock.converged().firewall.unwrap().groups.into_iter().find(|g| g.group == "tablets").unwrap();
    assert!(!tablets.management);
    assert!(core.history().await.contains("#2   reverted"));
    let _ = std::fs::remove_file(&store);
}

/// The same mock behind a real socket: the core's VarlinkHal can't tell the difference. Then the
/// HAL "crashes", a new one starts, and the core re-applies every area without losing the window.
#[tokio::test]
async fn over_varlink_a_crashed_hal_gets_every_area_back_and_the_window_survives() {
    let local = tokio::task::LocalSet::new();
    local
        .run_until(async {
            let path = std::env::temp_dir().join(format!("wrenway-test-{}.sock", std::process::id()));
            let start = |m: Arc<Mock>| {
                let p = path.clone();
                tokio::task::spawn_local(async move {
                    let d = HalDispatch { product: "hal-mock".into(), hal: m };
                    let _ = serve(Arc::new(d), &p).await;
                })
            };
            let first = Arc::new(Mock::new());
            let server = start(first.clone());
            tokio::time::sleep(Duration::from_millis(100)).await;

            let core = Core::new(Arc::new(VarlinkHal::new(&path)), cfg(None));
            assert_eq!(core.connect().await.unwrap().product, "hal-mock");
            assert_eq!(first.converged().calls.len(), 6);
            core.apply("test", "management", true, |s| {
                s.group_mut("tablets")?.management = true;
                Ok(())
            })
            .await
            .unwrap();
            let left_before = core.status().await;

            server.abort(); // the HAL crashes
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(core.hal().counters().read().await.is_err(), "the core notices");

            let second = Arc::new(Mock::new()); // a fresh HAL process, knowing nothing
            let _server = start(second.clone());
            tokio::time::sleep(Duration::from_millis(100)).await;
            core.connect().await.unwrap(); // what supervise() does on reconnect

            let c = second.converged();
            assert_eq!(c.calls.len(), 6, "every area re-applied: {:?}", c.calls);
            let tablets = c.firewall.unwrap().groups.into_iter().find(|g| g.group == "tablets").unwrap();
            assert!(tablets.management, "from the running (pending) revision");
            assert!(core.status().await.contains("PENDING"), "the window is still running:\n{left_before}");
            let _ = std::fs::remove_file(&path);
        })
        .await;
}
