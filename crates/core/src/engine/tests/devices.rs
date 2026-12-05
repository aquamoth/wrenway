//! The engine's tests: a device on the network, or not.

use super::*;

pub(super) fn presence(mac: &str, online: bool) -> Observation {
    Observation::presence(if online { Presence::online(mac, None) } else { Presence::offline(mac) })
}

pub(super) fn online(engine: &Engine) -> Vec<bool> {
    engine.devices().unwrap().into_iter().map(|d| d.status.online).collect()
}

#[tokio::test]
pub(super) async fn a_device_is_offline_until_the_hal_sees_it_and_each_change_is_announced() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    assert_eq!(online(&engine), [false], "a lease alone says nothing about it");
    mock.clear_calls();
    let mut live = engine.subscribe();

    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("the device was announced") };
    assert!(device.status.online);
    assert_eq!(engine.devices().unwrap(), [device]);

    engine.observed(presence("02:00:00:00:00:01", false)).await.unwrap();
    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("the device was announced") };
    assert!(!device.status.online);
    assert_eq!(online(&engine), [false]);
    assert_eq!(mock.calls(), vec![], "nothing the HAL is handed depends on it");
}

#[tokio::test]
pub(super) async fn a_report_that_changes_nothing_is_not_announced() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    let mut live = engine.subscribe();

    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    engine.observed(presence("02:00:00:00:00:09", false)).await.unwrap();

    assert!(live.try_recv().is_err(), "nothing was announced");
}

/// What the core logs while `f` runs, one line per event, without colours or times:
/// `WARN wrenway_core::engine: …`. The engine's tests run on one thread, so the log of this
/// thread is the engine's.
pub(super) async fn logged<F: Future>(f: F) -> (F::Output, String) {
    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::TRACE)
        .finish();
    let output = {
        let _guard = tracing::subscriber::set_default(subscriber);
        f.await
    };
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    (output, text)
}

pub(super) fn drift(area: &str, repaired: bool) -> Observation {
    Observation::drift(Drift {
        area: area.into(),
        detail: "a rule was added to the inet table by nft (pid 4242)".into(),
        seen: Time("2030-01-01T10:00:00Z".parse().unwrap()),
        repaired,
    })
}

#[tokio::test]
pub(super) async fn drift_the_hal_repaired_is_logged_as_a_warning_and_nothing_else_happens() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let state = engine.store().state().unwrap();
    mock.clear_calls();
    let mut live = engine.subscribe();

    let (handled, log) = logged(engine.observed(drift("reachability", true))).await;

    handled.unwrap();
    let line = log.lines().find(|l| l.contains("drift")).expect("the drift is logged");
    assert!(line.trim_start().starts_with("WARN"), "{line}");
    assert!(line.contains("reachability"), "{line}");
    assert!(line.contains("a rule was added to the inet table by nft (pid 4242)"), "{line}");
    assert!(line.contains("2030-01-01T10:00:00Z"), "{line}");
    assert_eq!(engine.store().state().unwrap(), state, "nothing is stored");
    assert!(live.try_recv().is_err(), "nothing is announced");
    assert_eq!(mock.calls(), vec![], "the HAL is asked nothing and handed nothing");
}

#[tokio::test]
pub(super) async fn drift_the_hal_could_not_repair_is_logged_as_an_error() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let (handled, log) = logged(engine.observed(drift("standing", false))).await;

    handled.unwrap();
    let line = log.lines().find(|l| l.contains("drift")).expect("the drift is logged");
    assert!(line.trim_start().starts_with("ERROR"), "{line}");
    assert!(line.contains("standing"), "{line}");
    assert!(live.try_recv().is_err(), "nothing is announced");
    assert_eq!(mock.calls(), vec![], "the HAL is asked nothing and handed nothing");
}

#[tokio::test]
pub(super) async fn a_device_the_hal_sees_before_its_lease_is_online_once_it_appears() {
    let (engine, _mock) = connected_engine().await;

    engine.observed(presence("02:00:00:00:00:0A", true)).await.unwrap();
    engine.observed(lease("02:00:00:00:00:0a", "tablet")).await.unwrap();

    assert_eq!(online(&engine), [true]);
}

#[tokio::test]
pub(super) async fn when_the_hal_goes_away_every_device_is_offline_until_a_hal_sees_it_again() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    let mut live = engine.subscribe();

    engine.disconnected().await;
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let devices: Vec<_> =
        announced.iter().filter_map(|c| if let Changed::Device(d) = c { Some(d) } else { None }).collect();
    assert_eq!(devices.len(), 1, "the device was announced: {announced:?}");
    assert!(!devices[0].status.online, "nobody sees it now");

    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    assert_eq!(online(&engine), [false], "what the last HAL saw is forgotten");
    engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
    assert_eq!(online(&engine), [true]);
}

// ---- a device's access group ----

pub(super) fn move_to(group: GroupId) -> DeviceSpecPatch {
    DeviceSpecPatch { group: Some(group), ..Default::default() }
}

#[tokio::test]
pub(super) async fn a_device_moved_to_another_group_is_there_and_it_is_announced() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    let moved = engine.update_device(&id, &move_to(GroupId::visitors()), None, None).await.unwrap();

    assert_eq!(moved.spec.group, GroupId::visitors());
    assert_eq!(moved.spec.name, "tablet");
    assert_eq!(engine.device(&id).unwrap(), moved);
    assert_eq!(live.try_recv().unwrap(), Changed::Device(moved));
}

#[tokio::test]
pub(super) async fn before_activate_a_device_moved_out_of_untrusted_stays_in_the_setup_group() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    let [tablet, laptop] = [0, 1].map(|i| engine.devices().unwrap()[i].id.clone());
    let handed = mock.calls();

    engine.update_device(&tablet, &move_to(GroupId::home()), None, None).await.unwrap();
    engine.update_device(&laptop, &move_to(GroupId::visitors()), None, None).await.unwrap();

    assert_eq!(mock.calls(), handed, "nothing is routed until Activate, so the HAL is handed nothing new");
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:01", "02:00:00:00:00:02"])));
}

#[tokio::test]
pub(super) async fn names_and_groups_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let id = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
        engine.update_device(&id, &move_to(GroupId::black_hole()), None, None).await.unwrap();
        id
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());

    let spec = engine.device(&id).unwrap().spec;
    assert_eq!((spec.name.as_str(), spec.group), ("Kitchen tablet", GroupId::black_hole()));
}

#[tokio::test]
pub(super) async fn a_group_that_does_not_exist_is_refused_and_nothing_changes() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    let err = engine.update_device(&id, &move_to(GroupId("garage".into())), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_group"));
    assert_eq!(engine.device(&id).unwrap().spec.group, GroupId::untrusted());
    assert!(live.try_recv().is_err(), "nothing was announced");
}
