use super::*;

use wrenway_hal::{
    AccessGroup, ClockReading, Dhcp, GroupRateLimit, InternetOff, InternetOffGroup, Lease, Presence, RateLimits,
    Reachability, Time, Upstream, UpstreamLease,
    mock::{Call, MockHal},
};

use crate::{
    refusal::RefusalKind,
    resources::{Access, Difference, PreviewStatus, RevisionId, RevisionStatus, Via, WanLease},
    state::{DeviceSpec, GroupId, Step},
    store::SqliteStore,
};

/// The box's ports, as a HAL names them when it connects.
const BOX: &[u32] = &[1, 2, 3, 4];

async fn connected_engine() -> (Arc<Engine>, Arc<MockHal>) {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    (engine, mock)
}

fn lease(mac: &str, hostname: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: "192.0.2.10".into(),
        hostname: Some(hostname.into()),
    })
}

fn rename(name: &str) -> DeviceSpecPatch {
    DeviceSpecPatch { name: Some(name.into()), ..Default::default() }
}

/// The built-in groups that route, each with these hardware addresses in it, as the HAL gets
/// them: Home reaches itself, the management and the internet; Visitors and Untrusted only the
/// internet.
fn routed(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
    let group = |id: &str, devices: &[&str], reaches: &[&str], management| AccessGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
        internet: true,
        management,
        captive: false,
    };
    vec![
        group("home", home, &["home"], true),
        group("visitors", visitors, &[], false),
        group("untrusted", untrusted, &[], false),
    ]
}

/// The reachability area before Activate, with nobody driving setup: these addresses in the
/// setup group, which is captive, reaches the management and nothing else, and is the default
/// group; nobody routed and nobody black-holed.
fn in_setup(setup: &[&str]) -> Reachability {
    let mut groups = routed(&[], &[], &[]);
    groups.push(AccessGroup {
        id: "setup".into(),
        devices: setup.iter().map(|d| d.to_string()).collect(),
        reaches: vec![],
        internet: false,
        management: true,
        captive: true,
    });
    Reachability { groups, default_group: "setup".into(), black_hole: vec![], paused: vec![] }
}

/// The reachability area from Activate on: these groups (see [`routed`]), these addresses
/// black-holed, nobody paused, and Untrusted the default group.
fn activated_area(groups: Vec<AccessGroup>, black_hole: &[&str]) -> Reachability {
    Reachability {
        groups,
        default_group: "untrusted".into(),
        black_hole: black_hole.iter().map(|a| a.to_string()).collect(),
        paused: vec![],
    }
}

#[tokio::test]
async fn a_hal_that_connects_is_handed_every_area() {
    let (engine, first) = connected_engine().await;
    // Before Activate, no port is served until the HAL has listened on it.
    let no_port = Dhcp::default();
    let networks = first.networks().expect("the HAL was handed the networks");
    assert_eq!(
        first.calls(),
        vec![
            Call::Now,
            Call::ApplyAlarm(Alarm::default()),
            Call::ApplyNetworks(networks.clone()),
            Call::ApplyReachability(in_setup(&[])),
            Call::ApplyRateLimits(throttled(&[])),
            Call::ApplyInternetOff(InternetOff::default()),
            Call::ApplyDhcp(no_port.clone()),
        ]
    );
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.disconnected().await;

    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(
        second.calls(),
        vec![
            Call::Now,
            Call::ApplyAlarm(Alarm::default()),
            Call::ApplyNetworks(networks.clone()),
            Call::ApplyReachability(in_setup(&["02:00:00:00:00:01"])),
            Call::ApplyRateLimits(throttled(&[])),
            Call::ApplyInternetOff(InternetOff::default()),
            Call::ApplyDhcp(no_port),
        ]
    );
}

#[tokio::test]
async fn a_new_device_lands_in_untrusted_first_seen_by_the_hals_clock() {
    let (engine, mock) = connected_engine().await;
    let hal_time: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
    mock.set_time(hal_time);

    mock.clear_calls();
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].spec.name, "tablet");
    assert_eq!(devices[0].spec.group, GroupId::untrusted());
    assert_eq!(devices[0].status.first_seen, hal_time);
    assert_eq!(devices[0].status.last_seen, hal_time);
    assert_eq!(mock.calls()[0], Call::Now, "the core asked the HAL for the time");
}

#[tokio::test]
async fn a_device_is_found_at_its_leased_address_also_written_as_ipv4_mapped_ipv6() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = Some(engine.devices().unwrap()[0].id.clone());

    assert_eq!(engine.device_at("192.0.2.10".parse().unwrap()).unwrap(), tablet);
    // As an IPv4 caller of a listener on IPv6 shows.
    assert_eq!(engine.device_at("::ffff:192.0.2.10".parse().unwrap()).unwrap(), tablet);
    assert_eq!(engine.device_at("::ffff:192.0.2.11".parse().unwrap()).unwrap(), None);
}

#[tokio::test]
async fn before_activate_a_new_device_is_in_the_setup_group_at_the_hal() {
    let (engine, mock) = connected_engine().await;

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:01"])));
}

#[tokio::test]
async fn a_new_device_is_announced_to_live_subscribers() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
    assert_eq!(device, engine.devices().unwrap()[0]);
}

#[tokio::test]
async fn a_device_seen_again_is_announced_but_the_hal_is_handed_nothing_new() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    mock.set_time("2031-01-01T00:00:00Z".parse().unwrap());
    mock.clear_calls();
    let mut live = engine.subscribe();

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::Now], "the core asked the time, and handed over nothing");
    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
    assert_eq!(device.status.last_seen, "2031-01-01T00:00:00Z".parse().unwrap());
}

#[tokio::test]
async fn a_new_device_is_announced_even_when_the_hal_fails_to_take_the_area() {
    let (engine, mock) = connected_engine().await;
    mock.set_failing(true);
    let mut live = engine.subscribe();

    let result = engine.observed(lease("02:00:00:00:00:01", "tablet")).await;

    assert!(matches!(result, Err(Error::Hal(HalError::Failed(_)))), "{result:?}");
    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
    assert_eq!(device.spec.name, "tablet");
}

#[tokio::test]
async fn a_device_renamed_to_the_name_it_shows_keeps_it_when_its_hostname_changes() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();

    engine.update_device(&id, &rename("tablet"), None, None).await.unwrap();
    engine.observed(lease("02:00:00:00:00:01", "android-7f3a")).await.unwrap();

    assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
}

#[tokio::test]
async fn a_renamed_device_keeps_its_new_name_and_it_is_announced() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    let renamed = engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();

    assert_eq!(renamed.spec.name, "Kitchen tablet");
    assert_eq!(engine.device(&id).unwrap(), renamed);
    assert_eq!(live.try_recv().unwrap(), Changed::Device(renamed));
}

#[tokio::test]
async fn a_rename_changes_nothing_at_the_hal() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    mock.clear_calls();

    engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();

    assert_eq!(mock.calls(), vec![]);
}

#[tokio::test]
async fn a_rename_is_saved_while_no_hal_is_connected_and_handed_over_when_one_connects() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    engine.disconnected().await;

    engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
    let later = MockHal::new();
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet");
    assert_eq!(later.reachability(), Some(in_setup(&["02:00:00:00:00:01"])));
}

#[tokio::test]
async fn renaming_a_device_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_device(&DeviceId("7".into()), &rename("Kitchen tablet"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!(refusal.kind, RefusalKind::NotFound);
    assert_eq!(refusal.code(), "no_such_device");
}

#[tokio::test]
async fn an_empty_name_is_refused_and_nothing_changes() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    let err = engine.update_device(&id, &rename(" "), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!(refusal.kind, RefusalKind::Invalid);
    assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
    assert!(live.try_recv().is_err(), "nothing was announced");
}

// ---- a device on the network, or not ----

fn presence(mac: &str, online: bool) -> Observation {
    Observation::presence(Presence { hardware_address: mac.into(), online })
}

fn online(engine: &Engine) -> Vec<bool> {
    engine.devices().unwrap().into_iter().map(|d| d.status.online).collect()
}

#[tokio::test]
async fn a_device_is_offline_until_the_hal_sees_it_and_each_change_is_announced() {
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
async fn a_report_that_changes_nothing_is_not_announced() {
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
async fn logged<F: Future>(f: F) -> (F::Output, String) {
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

fn drift(area: &str, repaired: bool) -> Observation {
    Observation::drift(Drift {
        area: area.into(),
        detail: "a rule was added to the inet table by nft (pid 4242)".into(),
        seen: Time("2030-01-01T10:00:00Z".parse().unwrap()),
        repaired,
    })
}

#[tokio::test]
async fn drift_the_hal_repaired_is_logged_as_a_warning_and_nothing_else_happens() {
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
async fn drift_the_hal_could_not_repair_is_logged_as_an_error() {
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
async fn a_device_the_hal_sees_before_its_lease_is_online_once_it_appears() {
    let (engine, _mock) = connected_engine().await;

    engine.observed(presence("02:00:00:00:00:0A", true)).await.unwrap();
    engine.observed(lease("02:00:00:00:00:0a", "tablet")).await.unwrap();

    assert_eq!(online(&engine), [true]);
}

#[tokio::test]
async fn when_the_hal_goes_away_every_device_is_offline_until_a_hal_sees_it_again() {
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

fn move_to(group: GroupId) -> DeviceSpecPatch {
    DeviceSpecPatch { group: Some(group), ..Default::default() }
}

#[tokio::test]
async fn a_device_moved_to_another_group_is_there_and_it_is_announced() {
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
async fn before_activate_a_device_moved_out_of_untrusted_stays_in_the_setup_group() {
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
async fn names_and_groups_survive_a_restart_of_the_core() {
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
async fn a_group_that_does_not_exist_is_refused_and_nothing_changes() {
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

// ---- access groups ----

fn rename_group(name: &str) -> GroupSpecPatch {
    GroupSpecPatch { name: Some(name.into()), ..Default::default() }
}

#[tokio::test]
async fn the_built_in_groups_are_listed_and_each_is_read_by_its_id() {
    let (engine, _mock) = connected_engine().await;

    let names: Vec<_> = engine.groups().unwrap().into_iter().map(|g| g.spec.name).collect();

    assert_eq!(names, ["Home", "Visitors", "Untrusted", "Black hole"]);
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().spec.name, "Untrusted");
    let Err(Error::Refused(refusal)) = engine.group(&GroupId("garage".into())) else { panic!("garage was found") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    assert_eq!(refusal.message(), "There is no access group garage.");
}

#[tokio::test]
async fn home_renamed_keeps_its_new_name_and_it_is_announced() {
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
async fn a_fixed_group_keeps_its_name_and_nothing_is_announced() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    let err = engine.update_group(&GroupId::visitors(), &rename_group("Guests"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "fixed_group"));
    assert_eq!(engine.group(&GroupId::visitors()).unwrap().spec.name, "Visitors");
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
async fn renaming_a_group_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_group(&GroupId("garage".into()), &rename_group("Garage"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
}

#[tokio::test]
async fn a_group_name_survives_a_restart_of_the_core() {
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
async fn a_built_in_group_can_not_be_deleted() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    for id in GroupId::built_in() {
        let name = engine.group(&id).unwrap().spec.name;
        let Err(Error::Refused(refusal)) = engine.delete_group(&id) else { panic!("{id} was deleted") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "built_in"), "for {id}");
        assert_eq!(refusal.message(), format!("{name} is built in: it can't be deleted."));
    }
    let Err(Error::Refused(refusal)) = engine.delete_group(&GroupId("garage".into())) else {
        panic!("garage was deleted")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    assert_eq!(engine.groups().unwrap().len(), 4);
    assert!(live.try_recv().is_err(), "nothing was announced");
}

// ---- the WAN ----

fn at(minute: u32) -> Time {
    Time(format!("2030-01-01T10:{minute:02}:00Z").parse().unwrap())
}

/// Port `port` has a lease, obtained at minute `obtained` by the HAL's clock, that first
/// reached the internet at minute `reached`, if it has, with the internet up now or not.
fn upstream(port: u32, obtained: u32, reached: Option<u32>, internet: bool) -> Observation {
    Observation::upstream(Upstream {
        port,
        lease: Some(UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: at(obtained),
            internet,
            reached_internet: reached.map(at),
        }),
        listened: true,
    })
}

/// The cable on `port` was pulled.
fn unplugged(port: u32) -> Observation {
    Observation::upstream(Upstream { port, lease: None, listened: false })
}

/// The HAL has listened on `port` long enough, and nothing there hands out addresses.
fn quiet(port: u32) -> Observation {
    Observation::upstream(Upstream { port, lease: None, listened: true })
}

/// The HAL has listened on every port of the box.
async fn listened_on_every_port(engine: &Engine) {
    for port in BOX {
        engine.observed(quiet(*port)).await.unwrap();
    }
}

fn wan_port(mock: &MockHal) -> Option<u32> {
    mock.networks().expect("the HAL was handed the networks").wan
}

#[tokio::test]
async fn until_a_hal_connects_and_while_it_is_away_the_wan_is_being_checked() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    assert!(engine.wans().unwrap()[0].status.checking, "no HAL has connected yet");

    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    assert!(!engine.wans().unwrap()[0].status.checking);

    let mut live = engine.subscribe();
    engine.disconnected().await;
    let wan = &engine.wans().unwrap()[0];
    assert!(wan.status.checking, "the HAL went away");
    assert_eq!((wan.spec.port, &wan.status.lease, wan.status.internet), (None, &None, false));
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");
}

#[tokio::test]
async fn with_no_lease_on_any_port_the_hal_is_handed_no_wan() {
    let (engine, mock) = connected_engine().await;

    assert_eq!(wan_port(&mock), None);
    let wans = engine.wans().unwrap();
    assert_eq!(wans.len(), 1, "wans is a collection with one item");
    assert_eq!(wans[0].spec.port, None);
    assert_eq!(wans[0].status.lease, None);
    assert!(!wans[0].status.internet);
    assert!(!wans[0].status.checking);
}

#[tokio::test]
async fn a_port_with_a_lease_but_no_internet_is_the_wan() {
    let (engine, mock) = connected_engine().await;

    engine.observed(upstream(2, 0, None, false)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(2));
    let wan = &engine.wans().unwrap()[0];
    assert_eq!(wan.spec.port, Some(2));
    assert_eq!(
        wan.status.lease,
        Some(WanLease { address: "198.51.100.102".into(), gateway: Some("198.51.100.1".into()) })
    );
    assert!(!wan.status.internet);
}

#[tokio::test]
async fn the_hals_times_pick_the_wan_whatever_order_the_reports_arrive_in() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();

    // As after a restart: port 2 reached the internet first, but port 1 is reported first.
    engine.observed(upstream(1, 0, Some(9), true)).await.unwrap();
    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(2));
    assert_eq!(mock.calls().iter().filter(|c| **c == Call::Now).count(), 0, "the core stamped nothing");
}

#[tokio::test]
async fn the_internet_arriving_on_another_port_moves_the_wan_and_a_dropped_line_does_not() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(1, 0, None, false)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(1), "the first port that got a lease");

    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(2), "the first to reach the internet, at once");
    assert!(engine.wans().unwrap()[0].status.internet);

    // The modem's line drops: the cable is where it was, so the WAN stays, without internet.
    engine.observed(upstream(2, 5, Some(6), false)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(2));
    assert!(!engine.wans().unwrap()[0].status.internet);
}

#[tokio::test]
async fn moving_the_cable_to_another_port_moves_the_wan() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();

    engine.observed(unplugged(1)).await.unwrap();
    assert_eq!(wan_port(&mock), None);
    assert_eq!(engine.wans().unwrap()[0].status.lease, None);

    engine.observed(upstream(2, 3, Some(3), true)).await.unwrap();
    assert_eq!(wan_port(&mock), Some(2));
}

#[tokio::test]
async fn a_change_to_the_wan_is_announced_and_a_report_that_changes_nothing_is_not() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    engine.observed(upstream(2, 0, None, false)).await.unwrap();
    let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
    assert_eq!(wan, engine.wans().unwrap()[0]);

    engine.observed(upstream(2, 0, None, false)).await.unwrap();
    assert!(live.try_recv().is_err(), "nothing was announced");

    engine.observed(upstream(2, 0, Some(1), true)).await.unwrap();
    let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
    assert!(wan.status.internet);
}

#[tokio::test]
async fn a_hal_that_connects_again_runs_the_check_again() {
    let (engine, _first) = connected_engine().await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    engine.disconnected().await;

    // While the cable moves, no HAL is there to see it; the next HAL reports what is there now.
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();
    assert_eq!(wan_port(&second), None, "what the first HAL saw is forgotten");
    engine.observed(upstream(2, 5, Some(5), true)).await.unwrap();

    assert_eq!(wan_port(&second), Some(2));
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(2));
}

// ---- the WAN, set by hand ----

fn by_hand(port: u32) -> WanSpecPatch {
    WanSpecPatch { port: Some(port) }
}

#[tokio::test]
async fn the_owner_can_make_a_port_with_no_lease_the_wan() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    let mut live = engine.subscribe();

    let wan = engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4));
    assert_eq!(wan.spec.port, Some(4));
    assert_eq!((&wan.status.lease, wan.status.internet), (&None, false), "port 4 has no lease");
    assert_eq!(engine.wans().unwrap()[0], wan);
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan));
}

#[tokio::test]
async fn a_hand_choice_is_not_overridden_by_a_later_lease_on_another_port() {
    let (engine, mock) = connected_engine().await;
    engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();

    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4));
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4));
}

#[tokio::test]
async fn choosing_the_port_the_appliance_picked_keeps_it_when_another_port_reaches_the_internet() {
    let (engine, mock) = connected_engine().await;
    engine.observed(upstream(1, 0, None, false)).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(1), None).await.unwrap();

    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(1));
}

#[tokio::test]
async fn a_hand_choice_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4), "known before any HAL connects");
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4));
}

#[tokio::test]
async fn a_port_the_box_does_not_have_is_refused_and_nothing_changes() {
    let (engine, mock) = connected_engine().await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let err = engine.update_wan(&WanId::first(), &by_hand(9), None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_port"));
    assert_eq!(engine.wans().unwrap()[0].spec.port, None);
    assert_eq!(mock.calls(), vec![]);
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
async fn while_no_hal_is_connected_the_wan_is_not_set_by_hand() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

    let err = engine.update_wan(&WanId::first(), &by_hand(2), None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "ports_unknown"));
}

#[tokio::test]
async fn setting_a_wan_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_wan(&WanId("2".into()), &by_hand(2), None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_wan"));
}

// ---- DHCP, and other routers on the ports ----

fn dhcp_ports(mock: &MockHal) -> Vec<u32> {
    mock.dhcp().expect("the HAL was handed DHCP").ports
}

#[tokio::test]
async fn with_nothing_upstream_the_dhcp_server_serves_every_port_of_the_box_once_the_hal_has_listened_there() {
    let (engine, mock) = connected_engine().await;
    assert_eq!(dhcp_ports(&mock), Vec::<u32>::new(), "nothing listened on yet");

    engine.observed(quiet(3)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![3]);
    listened_on_every_port(&engine).await;

    assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
    assert_eq!(engine.wans().unwrap()[0].status.ports, vec![1, 2, 3, 4]);
}

#[tokio::test]
async fn another_router_on_a_port_that_is_not_the_wan_is_named_and_that_port_gets_no_dhcp() {
    let (engine, mock) = connected_engine().await;
    listened_on_every_port(&engine).await;
    // The modem on port 2 reaches the internet; an old router left on port 3 hands out
    // addresses too.
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
    let mut live = engine.subscribe();
    engine.observed(upstream(3, 1, None, false)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(2));
    assert_eq!(dhcp_ports(&mock), vec![1, 4]);
    let wan = &engine.wans().unwrap()[0];
    assert_eq!(wan.status.other_routers, vec![3]);
    assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");

    // The old router is taken away, and a device plugged in in its place.
    engine.observed(quiet(3)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
    assert_eq!(engine.wans().unwrap()[0].status.other_routers, Vec::<u32>::new());
}

#[tokio::test]
async fn a_wan_set_by_hand_gets_no_dhcp_even_with_no_lease_and_the_modem_elsewhere_is_another_router() {
    let (engine, mock) = connected_engine().await;
    listened_on_every_port(&engine).await;
    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();

    assert_eq!(dhcp_ports(&mock), vec![1, 3]);
    assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
}

#[tokio::test]
async fn before_activate_a_port_whose_link_went_down_is_served_again_once_the_hal_has_listened_there_again() {
    let (engine, mock) = connected_engine().await;
    listened_on_every_port(&engine).await;

    engine.observed(unplugged(2)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
    engine.observed(quiet(2)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
}

// ---- Activate ----

const PASSWORD: &str = "otter-maple-canyon-ember-417";

fn root_on_the_web() -> Option<Author> {
    Some(Author { account: AccountId::root(), via: Via::Web })
}

async fn engine_with_password() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = connected_engine().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    (engine, mock)
}

fn refusal(result: Result<Revision, Error>) -> Refusal {
    match result {
        Err(Error::Refused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn the_device_that_saves_the_password_is_announced_in_home_with_setup_and_another_device_is_not() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    let tablet = DeviceId("1".into());
    let mut live = engine.subscribe();

    engine.save_password(PASSWORD, None, Some(&tablet)).await.unwrap();

    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("the tablet is announced") };
    assert_eq!((device.id, device.spec.group), (tablet.clone(), GroupId::home()));
    let Ok(Changed::Setup(setup)) = live.try_recv() else { panic!("then setup") };
    assert_eq!((setup.status.password_saved, setup.status.driven_by), (true, Some(tablet)));
    assert!(live.try_recv().is_err(), "and nothing else");
}

#[tokio::test]
async fn activate_is_refused_before_the_admin_password_exists_and_nothing_changes() {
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
async fn activate_with_no_wan_and_no_internet_makes_revision_1_by_the_hals_clock() {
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
async fn activate_is_refused_to_a_request_from_nobody_signed_in() {
    let (engine, _mock) = engine_with_password().await;

    let refused = refusal(engine.activate(None).await);

    assert_eq!((refused.kind, refused.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert!(!engine.setup().unwrap().status.activated);
}

#[tokio::test]
async fn devices_placed_on_the_devices_step_are_routed_by_their_groups_from_activate_and_the_black_hole_stays_black_holed()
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
    // left where it landed.
    engine.update_device(&ids[0], &move_to(GroupId::home()), None, None).await.unwrap();
    engine.update_device(&ids[1], &move_to(GroupId::visitors()), None, None).await.unwrap();
    engine.update_device(&ids[2], &move_to(GroupId::home()), None, None).await.unwrap();
    engine.update_device(&ids[2], &move_to(GroupId::untrusted()), None, None).await.unwrap();
    engine.update_device(&ids[3], &move_to(GroupId::black_hole()), None, None).await.unwrap();
    assert_eq!(mock.reachability(), Some(in_setup(&macs)), "before Activate");

    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(
        mock.reachability(),
        Some(activated_area(routed(&[macs[0]], &[macs[1]], &[macs[2], macs[4]]), &[macs[3]]))
    );
}

#[tokio::test]
async fn from_activate_on_every_port_but_the_wan_is_served_whether_the_hal_has_listened_there_or_not() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
    assert_eq!(dhcp_ports(&mock), Vec::<u32>::new(), "before Activate");

    engine.activate(root_on_the_web()).await.unwrap();

    assert_eq!(dhcp_ports(&mock), vec![2, 3, 4]);
}

#[tokio::test]
async fn after_activate_a_device_moved_to_another_group_is_routed_there_at_once() {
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
async fn after_activate_a_new_device_lands_in_untrusted_and_is_routed_as_untrusted() {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    assert_eq!(engine.devices().unwrap()[0].spec.group, GroupId::untrusted());
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &["02:00:00:00:00:01"]), &[])));
}

#[tokio::test]
async fn nothing_saved_before_activate_is_a_revision() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();

    engine.update_setup(&SetupSpecPatch { step: Some(Step::Password) }).unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
    engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(3), None).await.unwrap();
    engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", None).await.unwrap();
    assert_eq!(engine.revisions().unwrap(), vec![]);

    engine.activate(root_on_the_web()).await.unwrap();

    let ids: Vec<_> = engine.revisions().unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![RevisionId(1)], "history starts at Activate");
    assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet", "what was saved before stays");
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(3));
}

// ---- every change after Activate is a revision ----

fn summaries(engine: &Engine) -> Vec<String> {
    engine.revisions().unwrap().into_iter().map(|r| r.status.summary).collect()
}

/// An activated appliance with one device, `tablet`, in Untrusted, and that device's id.
async fn activated_with_a_tablet() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    engine.activate(root_on_the_web()).await.unwrap();
    (engine, mock, id)
}

#[tokio::test]
async fn after_activate_each_rename_is_a_revision_by_the_hals_clock_with_who_made_it_and_what_changed() {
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
async fn after_activate_a_move_the_wan_and_a_new_password_are_revisions_too() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    let both =
        DeviceSpecPatch { name: Some("Kitchen tablet".into()), group: Some(GroupId::visitors()), ..Default::default() };
    engine.update_device(&tablet, &both, root_on_the_web(), None).await.unwrap();
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();
    // The WAN is a risky change: it is confirmed before the next change is made.
    engine.confirm(RevisionId(4), root_on_the_web()).await.unwrap();
    engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", root_on_the_web()).await.unwrap();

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
fn announced_revisions(live: &mut broadcast::Receiver<Changed>) -> Vec<(RevisionId, String)> {
    std::iter::from_fn(|| live.try_recv().ok())
        .filter_map(|changed| match changed {
            Changed::Revision(revision) => Some((revision.id, revision.status.summary)),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn activate_and_each_change_after_it_announce_their_revision_to_live_subscribers() {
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
async fn the_latest_revisions_come_newest_first_a_hundred_at_a_time() {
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
async fn before_activate_a_change_announces_no_revision() {
    let (engine, _mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    let mut live = engine.subscribe();

    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

    assert_eq!(announced_revisions(&mut live), []);
}

#[tokio::test]
async fn after_activate_signing_in_and_what_the_appliance_observes_make_no_revision() {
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
async fn after_activate_a_change_that_changes_nothing_makes_no_revision() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;

    engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &rename_group("Home"), root_on_the_web(), None).await.unwrap();

    assert_eq!(summaries(&engine), ["Activated"]);
}

#[tokio::test]
async fn after_activate_a_change_from_nobody_signed_in_is_refused_and_nothing_changes() {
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
async fn after_activate_a_change_while_no_hal_is_connected_is_refused_since_nothing_can_stamp_it() {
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
async fn while_no_hal_is_connected_a_change_is_checked_first_and_one_that_changes_nothing_is_answered() {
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
async fn after_activate_renames_survive_a_restart_of_the_core_as_the_current_state() {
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

// ---- pauses ----

fn pause_group(paused: bool) -> GroupSpecPatch {
    GroupSpecPatch { paused: Some(paused), ..Default::default() }
}

fn pause_device(paused: bool) -> DeviceSpecPatch {
    DeviceSpecPatch { paused: Some(paused), ..Default::default() }
}

#[tokio::test]
async fn pausing_a_group_pauses_its_devices_at_the_hal_is_announced_and_is_a_revision_and_so_is_a_resume() {
    let (engine, mock, _tablet) = activated_with_a_tablet().await;
    let before = mock.reachability();
    let mut live = engine.subscribe();

    let paused = engine.update_group(&GroupId::untrusted(), &pause_group(true), root_on_the_web(), None).await.unwrap();

    assert_eq!(paused.status.access, Access::Paused);
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Group(paused)), "the group was announced: {announced:?}");
    assert_eq!(
        mock.reachability(),
        Some(Reachability {
            paused: vec!["02:00:00:00:00:01".into()],
            ..activated_area(routed(&[], &[], &["02:00:00:00:00:01"]), &[])
        })
    );

    let resumed =
        engine.update_group(&GroupId::untrusted(), &pause_group(false), root_on_the_web(), None).await.unwrap();

    assert_eq!(resumed.status.access, Access::Free);
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Group(resumed)), "the group was announced: {announced:?}");
    assert_eq!(mock.reachability(), before, "the earlier reachability, back");
    assert_eq!(
        summaries(&engine),
        ["Activated", "Paused access group \"Untrusted\"", "Resumed access group \"Untrusted\""]
    );
}

#[tokio::test]
async fn pausing_a_device_pauses_only_that_device_at_the_hal_and_is_a_revision() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();

    let paused = engine.update_device(&tablet, &pause_device(true), root_on_the_web(), None).await.unwrap();

    assert!(paused.spec.paused);
    assert_eq!(paused.spec.group, GroupId::untrusted(), "it stays in its group");
    assert_eq!(
        mock.reachability(),
        Some(Reachability {
            paused: vec!["02:00:00:00:00:01".into()],
            ..activated_area(routed(&[], &[], &["02:00:00:00:00:01", "02:00:00:00:00:02"]), &[])
        })
    );
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().status.access, Access::Free, "its group is untouched");
    assert_eq!(summaries(&engine), ["Activated", "Paused device \"tablet\""]);
}

#[tokio::test]
async fn pauses_survive_a_restart_of_the_core_and_a_hal_that_connects_is_handed_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let (tablet, before) = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        engine.update_device(&tablet, &pause_device(true), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::untrusted(), &pause_group(true), root_on_the_web(), None).await.unwrap();
        (tablet, mock.reachability())
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert!(engine.device(&tablet).unwrap().spec.paused);
    assert_eq!(engine.group(&GroupId::untrusted()).unwrap().status.access, Access::Paused);
    assert_eq!(mock.reachability(), before);
    assert_eq!(before.unwrap().paused, ["02:00:00:00:00:01", "02:00:00:00:00:02"]);
}

#[tokio::test]
async fn activate_runs_once_and_the_wizard_is_gone_after_it() {
    let (engine, _mock) = engine_with_password().await;
    engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    let again = refusal(engine.activate(root_on_the_web()).await);
    let Err(Error::Refused(moved)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Check) }) else {
        panic!("the wizard moved after Activate")
    };

    assert_eq!((again.kind, again.code()), (RefusalKind::Conflict, "activated"));
    assert_eq!(engine.revisions().unwrap().len(), 1);
    assert_eq!((moved.kind, moved.code()), (RefusalKind::Invalid, "activated"));
    assert_eq!(engine.setup().unwrap().spec.step, Step::Ready);
}

#[tokio::test]
async fn after_activate_a_lease_on_another_port_does_not_move_the_wan() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(upstream(1, 0, None, false)).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    // Before Activate this would make port 2 the WAN at once.
    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), Some(1));
    assert_eq!(engine.wans().unwrap()[0].spec.port, Some(1));
    assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
    assert_eq!(dhcp_ports(&mock), vec![3, 4], "another router on port 2 gets no DHCP");
}

#[tokio::test]
async fn activated_with_no_wan_a_lease_later_makes_no_wan_by_itself() {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();

    engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

    assert_eq!(wan_port(&mock), None, "a travel router on a LAN port never becomes the WAN");
    assert_eq!(engine.wans().unwrap()[0].spec.port, None);
}

#[tokio::test]
async fn after_a_restart_the_appliance_is_still_activated_and_the_hal_is_handed_the_same_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let first = MockHal::new();
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
        engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    assert!(engine.setup().unwrap().status.activated, "known before any HAL connects");
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    let areas = |mock: &MockHal| (mock.networks(), mock.reachability(), mock.dhcp());
    assert_eq!(areas(&second), areas(&first));
    assert_eq!(wan_port(&second), Some(1), "the WAN, before any port reports");
    assert_eq!(engine.revisions().unwrap().len(), 1);
}

// ---- the LAN subnet ----

/// The LAN subnet the HAL was last handed, with the networks area.
fn lan(mock: &MockHal) -> state::LanSubnet {
    let networks = mock.networks().expect("the HAL was handed the networks");
    let address: std::net::Ipv4Addr = networks.lan_address.parse().expect("an IPv4 address");
    let mask = u32::MAX << (32 - u32::from(networks.lan_prefix));
    state::LanSubnet { network: (u32::from(address) & mask).into(), prefix: networks.lan_prefix }
}

/// Port `port` got a lease from upstream at host 20 of `lan`, with host 1 as its gateway: the
/// network upstream is the LAN's own.
fn upstream_in(port: u32, lan: state::LanSubnet) -> Observation {
    let [a, b, c, _] = lan.network.octets();
    Observation::upstream(Upstream {
        port,
        lease: Some(UpstreamLease {
            address: format!("{a}.{b}.{c}.20"),
            gateway: Some(format!("{a}.{b}.{c}.1")),
            obtained: at(0),
            internet: true,
            reached_internet: Some(at(0)),
        }),
        listened: true,
    })
}

#[tokio::test]
async fn the_first_hal_is_handed_a_random_192_168_x_0_24_with_the_appliance_on_its_first_address() {
    let (engine, mock) = connected_engine().await;

    let lan = lan(&mock);
    let [a, b, c, d] = lan.network.octets();
    assert_eq!(([a, b, d], lan.prefix), ([192, 168, 0], 24));
    assert!(!lan_pick::SKIPPED.contains(&c), "{lan} is a range home routers ship with");
    assert_eq!(mock.networks().unwrap().lan_address, format!("192.168.{c}.1"));
    assert_eq!(engine.store().state().unwrap().lan, Some(lan), "it is in the store");
}

#[tokio::test]
async fn before_activate_an_upstream_lease_in_the_lan_subnet_makes_the_appliance_pick_another_and_hand_it_over() {
    let (engine, mock) = connected_engine().await;
    let first = lan(&mock);

    engine.observed(upstream_in(2, first)).await.unwrap();

    let second = lan(&mock);
    let [a, b, c, _] = first.network.octets();
    assert!(!second.contains(std::net::Ipv4Addr::new(a, b, c, 20)), "{second} has the upstream lease in it");
    assert_eq!(engine.store().state().unwrap().lan, Some(second), "the new subnet is in the store");
    assert_eq!(wan_port(&mock), Some(2), "the lease upstream is the WAN's, as before");
}

#[tokio::test]
async fn an_upstream_lease_elsewhere_leaves_the_lan_subnet_as_it_is() {
    let (engine, mock) = connected_engine().await;
    let first = lan(&mock);

    engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

    assert_eq!(lan(&mock), first);
}

#[tokio::test]
async fn after_activate_the_lan_subnet_stays_when_an_upstream_lease_lands_in_it() {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();
    let fixed = lan(&mock);

    engine.observed(upstream_in(2, fixed)).await.unwrap();

    assert_eq!(lan(&mock), fixed);
    assert_eq!(engine.store().state().unwrap().lan, Some(fixed));
}

#[tokio::test]
async fn the_lan_subnet_survives_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let first = MockHal::new();
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
        // A clash moves it first, so the subnet that survives is the second one picked.
        engine.observed(upstream_in(2, lan(&first))).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let second = MockHal::new();
    engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(lan(&second), lan(&first));
}

#[tokio::test]
async fn while_no_hal_is_connected_activate_is_refused() {
    let (engine, _mock) = engine_with_password().await;
    engine.disconnected().await;

    let refused = refusal(engine.activate(root_on_the_web()).await);

    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "no_hal"));
    assert!(!engine.setup().unwrap().status.activated);
}

#[tokio::test]
async fn activate_holds_even_when_the_hal_fails_to_take_it_and_a_hal_that_connects_gets_it() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    mock.set_failing(true);

    engine.activate(root_on_the_web()).await.unwrap();
    engine.disconnected().await;
    let later = MockHal::new();
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert!(engine.setup().unwrap().status.activated);
    assert_eq!(later.reachability().unwrap().groups, routed(&[], &[], &["02:00:00:00:00:01"]));
}

// ---- schedules ----
//
// The mock's clock tells UTC. 2030-01-07 is a Monday.

fn time(text: &str) -> state::TimeOfDay {
    state::TimeOfDay::try_from(text.to_string()).unwrap()
}

/// A schedule on `groups`, every day from `start` to `end`.
fn every_day(name: &str, groups: &[GroupId], start: &str, end: &str) -> ScheduleSpec {
    use state::Day::*;
    let days = vec![Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday];
    let block = state::BlockSpec { days, start: time(start), end: time(end) };
    ScheduleSpec { name: name.into(), groups: groups.to_vec(), blocks: vec![block], active: true }
}

fn utc(text: &str) -> jiff::Timestamp {
    text.parse().unwrap()
}

/// The HAL's clock reaches `at`, and says so: its alarm went off, or it jumped.
async fn clock_at(engine: &Engine, mock: &MockHal, at: &str) {
    mock.set_time(utc(at));
    engine.observed(Observation::clock(ClockReading::new(utc(at), jiff::SignedDuration::from_hours(1)))).await.unwrap();
}

/// An activated appliance whose HAL's clock stands at `at`.
async fn activated_at(at: &str) -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = engine_with_password().await;
    engine.activate(root_on_the_web()).await.unwrap();
    clock_at(&engine, &mock, at).await;
    (engine, mock)
}

fn off(groups: &[(&str, &str)]) -> Option<InternetOff> {
    let groups = groups.iter().map(|(id, until)| InternetOffGroup { id: (*id).into(), until: Some(Time(utc(until))) });
    Some(InternetOff { groups: groups.collect() })
}

fn wakes_at(at: &str) -> Option<Alarm> {
    Some(Alarm { wake_at: Some(Time(utc(at))) })
}

fn one() -> ScheduleId {
    ScheduleId("1".into())
}

/// When a block starts and ends, by UTC.
fn times(block: &Option<crate::resources::Block>) -> Option<(String, String)> {
    block.as_ref().map(|b| (b.start.0.timestamp().to_string(), b.end.0.timestamp().to_string()))
}

fn from_to(start: &str, end: &str) -> Option<(String, String)> {
    Some((start.into(), end.into()))
}

#[tokio::test]
async fn a_new_schedule_is_a_revision_and_the_hal_is_woken_when_its_next_block_starts() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    let mut live = engine.subscribe();

    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    let schedule = engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

    assert_eq!(schedule.id, one());
    assert_eq!(schedule.spec, bedtime);
    assert_eq!(times(&schedule.status.running), None);
    assert_eq!(times(&schedule.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    assert_eq!(engine.schedules().unwrap(), std::slice::from_ref(&schedule));
    assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Bedtime\""]);
    assert_eq!(mock.internet_off(), off(&[]), "nothing runs yet");
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
    let home = engine.group(&GroupId::home()).unwrap();
    assert_eq!(times(&home.status.next_block), times(&schedule.status.next));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
    assert!(announced.contains(&Changed::Group(home)), "{announced:?}");
}

#[tokio::test]
async fn while_a_block_runs_its_groups_internet_is_off_and_the_management_stays_reachable() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;

    let both = every_day("Bedtime", &[GroupId::home(), GroupId::visitors()], "21:00", "07:00");
    let schedule = engine.create_schedule(&both, root_on_the_web()).await.unwrap();

    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z"), ("visitors", "2030-01-08T07:00:00Z")]));
    assert_eq!(
        mock.reachability(),
        Some(activated_area(routed(&[], &[], &[]), &[])),
        "reachability, management included, is untouched"
    );
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T07:00:00Z"), "woken when it ends");
    assert_eq!(times(&schedule.status.running), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    let home = engine.group(&GroupId::home()).unwrap().status;
    assert_eq!(home.access, crate::resources::Access::Limited);
    assert_eq!(times(&home.limited_by), times(&schedule.status.running));
    let untrusted = engine.group(&GroupId::untrusted()).unwrap().status;
    assert_eq!(untrusted.access, crate::resources::Access::Free);
}

#[tokio::test]
async fn when_the_hals_alarm_goes_off_at_the_end_of_a_block_the_internet_is_back_on_and_clients_hear_it() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let mut live = engine.subscribe();

    clock_at(&engine, &mock, "2030-01-08T07:00:00Z").await;

    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"), "the next start");
    assert_eq!(engine.group(&GroupId::home()).unwrap().status.access, crate::resources::Access::Free);
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Group(engine.group(&GroupId::home()).unwrap())), "{announced:?}");
    assert!(announced.contains(&Changed::Schedule(engine.schedule(&one()).unwrap())), "{announced:?}");
    assert_eq!(summaries(&engine).len(), 2, "a block ending is no revision: nobody changed anything");

    clock_at(&engine, &mock, "2030-01-08T21:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]));
}

#[tokio::test]
async fn the_hal_is_handed_the_next_alarm_after_each_one_goes_off_even_when_it_is_the_same_time() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    mock.clear_calls();

    // A reading that changes nothing (the clock jumped a minute): the HAL may have dropped its
    // alarm, so it gets it again.
    clock_at(&engine, &mock, "2030-01-07T12:01:00Z").await;

    assert_eq!(mock.calls(), vec![Call::ApplyAlarm(Alarm { wake_at: Some(Time(utc("2030-01-07T21:00:00Z"))) })]);
}

#[tokio::test]
async fn a_clock_that_jumps_into_a_block_turns_the_internet_off_and_one_that_jumps_back_out_turns_it_on() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();

    clock_at(&engine, &mock, "2030-01-10T02:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-10T07:00:00Z")]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-10T07:00:00Z"));

    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
}

#[tokio::test]
async fn a_deactivated_schedule_turns_nothing_off_until_it_is_activated_again() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let deactivate = ScheduleSpecPatch { active: Some(false), ..Default::default() };
    let activate = ScheduleSpecPatch { active: Some(true), ..Default::default() };

    let off_now = engine.update_schedule(&one(), &deactivate, root_on_the_web()).await.unwrap();
    assert!(!off_now.spec.active);
    assert_eq!((times(&off_now.status.running), times(&off_now.status.next)), (None, None));
    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), Some(Alarm { wake_at: None }));
    clock_at(&engine, &mock, "2030-01-08T22:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]), "not the next night either");

    engine.update_schedule(&one(), &activate, root_on_the_web()).await.unwrap();
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]));
    assert_eq!(
        summaries(&engine)[1..],
        ["Created schedule \"Bedtime\"", "Deactivated schedule \"Bedtime\"", "Activated schedule \"Bedtime\""]
    );
}

#[tokio::test]
async fn a_schedule_is_changed_whole_field_by_field_and_a_change_that_changes_nothing_makes_no_revision() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();

    let earlier = ScheduleSpecPatch {
        blocks: Some(every_day("", &[], "11:00", "13:00").blocks),
        groups: Some(vec![GroupId::untrusted()]),
        ..Default::default()
    };
    let changed = engine.update_schedule(&one(), &earlier, root_on_the_web()).await.unwrap();
    let same = ScheduleSpecPatch { name: Some("Bedtime".into()), ..Default::default() };
    engine.update_schedule(&one(), &same, root_on_the_web()).await.unwrap();

    assert_eq!(changed.spec.groups, vec![GroupId::untrusted()]);
    assert_eq!(times(&changed.status.running), from_to("2030-01-07T11:00:00Z", "2030-01-07T13:00:00Z"));
    assert_eq!(mock.internet_off(), off(&[("untrusted", "2030-01-07T13:00:00Z")]));
    assert_eq!(
        summaries(&engine)[1..],
        [
            "Created schedule \"Bedtime\"",
            "Set schedule \"Bedtime\" to cover Untrusted and set it to 11:00–13:00 every day"
        ]
    );
}

#[tokio::test]
async fn a_schedule_that_can_not_be_made_is_refused_and_nothing_changes() {
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let nobody = every_day("Bedtime", &[], "21:00", "07:00");
    let Err(Error::Refused(refusal)) = engine.create_schedule(&nobody, root_on_the_web()).await else {
        panic!("a schedule with no group was made")
    };
    let Err(Error::Refused(missing)) =
        engine.update_schedule(&ScheduleId("7".into()), &ScheduleSpecPatch::default(), root_on_the_web()).await
    else {
        panic!("schedule 7 was changed")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_groups"));
    assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_schedule"));
    assert_eq!(missing.message(), "There is no schedule 7.");
    assert_eq!(engine.schedules().unwrap(), []);
    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(mock.calls(), vec![], "the HAL was asked nothing");
    assert!(live.try_recv().is_err(), "nothing was announced");
}

#[tokio::test]
async fn after_activate_a_schedule_from_nobody_signed_in_is_refused() {
    let (engine, _mock) = activated_at("2030-01-07T12:00:00Z").await;

    let Err(Error::Refused(refusal)) =
        engine.create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), None).await
    else {
        panic!("a schedule from nobody was made")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert_eq!(engine.schedules().unwrap(), []);
}

#[tokio::test]
async fn a_deleted_schedule_turns_nothing_off_any_more_and_clients_hear_every_schedule_without_it() {
    let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();
    let homework = engine
        .create_schedule(&every_day("Homework", &[GroupId::visitors()], "16:00", "18:00"), root_on_the_web())
        .await
        .unwrap();
    let mut live = engine.subscribe();

    engine.delete_schedule(&one(), root_on_the_web()).await.unwrap();

    assert_eq!(engine.schedules().unwrap(), std::slice::from_ref(&homework));
    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T16:00:00Z"));
    assert_eq!(summaries(&engine).last().unwrap(), "Deleted schedule \"Bedtime\"");
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Schedules(vec![homework])), "{announced:?}");
    let Err(Error::Refused(gone)) = engine.delete_schedule(&one(), root_on_the_web()).await else {
        panic!("deleted twice")
    };
    assert_eq!(gone.code(), "no_such_schedule");
}

#[tokio::test]
async fn schedules_survive_a_restart_and_a_block_that_runs_is_handed_to_the_hal_as_it_connects() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        mock.set_time(utc("2030-01-07T12:00:00Z"));
        engine.connected(mock, BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    assert_eq!(engine.schedules().unwrap().len(), 1, "known before any HAL connects");
    let later = MockHal::new();
    later.set_time(utc("2030-01-07T23:30:00Z"));
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(later.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));
    assert_eq!(later.alarm(), wakes_at("2030-01-08T07:00:00Z"));
    let running = engine.schedule(&one()).unwrap().status.running;
    assert_eq!(times(&running), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

#[tokio::test]
async fn blocks_follow_the_time_zone_saved_with_the_admin_password() {
    let (engine, mock) = connected_engine().await;
    mock.set_time(utc("2030-01-07T12:00:00Z"));
    engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
    engine.activate(root_on_the_web()).await.unwrap();

    engine
        .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
        .await
        .unwrap();

    // 21:00 in New York is 02:00 UTC in winter.
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
}

#[tokio::test]
async fn a_restore_that_brings_another_time_zone_tells_the_time_in_it_at_once() {
    // A router in New York with a bedtime at 21:00, its configuration downloaded.
    let (there, there_hal) = connected_engine().await;
    there_hal.set_time(utc("2030-01-07T12:00:00Z"));
    there.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
    there.activate(root_on_the_web()).await.unwrap();
    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    there.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    let (_, file) = there.configuration(PASSWORD).await.unwrap();
    // This router tells the time in UTC.
    let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;

    let restored = engine.restore(file, PASSWORD, None, true, root_on_the_web(), None).await.unwrap();
    let Restored::InHistory(window) = restored else { panic!("restored as a revision") };
    engine.confirm(window.id, root_on_the_web()).await.unwrap();

    // With no new reading of the HAL's clock: 21:00 in New York is 02:00 UTC in winter.
    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
}

#[tokio::test]
async fn until_the_admin_password_is_saved_the_time_is_told_in_utc_and_then_in_the_zone_saved_with_it() {
    let (engine, mock) = connected_engine().await;
    mock.set_time(utc("2030-01-07T12:00:00Z"));
    engine.create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), None).await.unwrap();
    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00+00:00[UTC]");
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
    let mut live = engine.subscribe();

    engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();

    let next = engine.schedule(&one()).unwrap().status.next.unwrap();
    assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let schedule = engine.schedule(&one()).unwrap();
    assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
}

#[tokio::test]
async fn the_time_zone_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let later = MockHal::new();
    later.set_time(utc("2030-01-08T03:00:00Z"));
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    // 22:00 in New York: in the block, which ends at 07:00 there, 12:00 UTC.
    assert_eq!(later.internet_off(), off(&[("home", "2030-01-08T12:00:00Z")]));
    let running = engine.schedule(&one()).unwrap().status.running.unwrap();
    assert_eq!(running.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
}

#[tokio::test]
async fn a_time_zone_the_appliance_does_not_know_is_refused_and_no_password_is_saved() {
    let (engine, _mock) = connected_engine().await;

    let Err(Error::Refused(refusal)) = engine.save_password(PASSWORD, Some("Atlantis/Lost"), None).await else {
        panic!("saved")
    };

    assert_eq!(refusal.code(), "unknown_time_zone");
    assert!(!engine.password_saved().unwrap());
}

// ---- overrides: skip, delay, end ----

/// Makes an override of `kind` on the block of schedule 1 that starts at `block` as scheduled.
async fn override_one(engine: &Engine, kind: state::OverrideKind, block: &str) -> Result<Schedule, Error> {
    engine.override_block(&one(), kind, utc(block), root_on_the_web()).await
}

/// An activated appliance whose HAL's clock stands at `at`, with Bedtime on Home every night from
/// 21:00 to 07:00.
async fn bedtime_at(at: &str) -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = activated_at(at).await;
    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
    (engine, mock)
}

#[tokio::test]
async fn skipping_the_next_block_is_a_revision_and_the_internet_stays_on_through_it_until_the_block_after_it() {
    let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    let mut live = engine.subscribe();

    let schedule = override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();

    assert_eq!(times(&schedule.status.next), from_to("2030-01-08T21:00:00Z", "2030-01-09T07:00:00Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"));
    assert_eq!(summaries(&engine).last().unwrap(), "Skipped schedule \"Bedtime\" on Mon 7 Jan at 21:00");
    let home = engine.group(&GroupId::home()).unwrap();
    assert_eq!(times(&home.status.next_block), times(&schedule.status.next));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
    assert!(announced.contains(&Changed::Group(home)), "{announced:?}");

    clock_at(&engine, &mock, "2030-01-07T22:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]), "on through the skipped block");
    clock_at(&engine, &mock, "2030-01-08T21:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]), "the block after it runs");
}

#[tokio::test]
async fn ending_the_running_block_turns_the_internet_back_on_at_once() {
    let (engine, mock) = bedtime_at("2030-01-07T22:10:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));

    let schedule = override_one(&engine, state::OverrideKind::End, "2030-01-07T21:00:00Z").await.unwrap();

    assert_eq!(mock.internet_off(), off(&[]));
    assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"));
    assert_eq!(times(&schedule.status.running), None);
    assert_eq!(engine.group(&GroupId::home()).unwrap().status.access, crate::resources::Access::Free);
    assert_eq!(summaries(&engine).last().unwrap(), "Ended schedule \"Bedtime\" early, on Mon 7 Jan at 22:10");
}

#[tokio::test]
async fn a_delayed_block_turns_the_internet_off_30_minutes_later_when_the_hals_alarm_goes_off() {
    let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;

    let schedule = override_one(&engine, state::OverrideKind::Delay, "2030-01-07T21:00:00Z").await.unwrap();

    assert_eq!(times(&schedule.status.next), from_to("2030-01-07T21:30:00Z", "2030-01-08T07:00:00Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:30:00Z"));
    clock_at(&engine, &mock, "2030-01-07T21:00:00Z").await;
    assert_eq!(mock.internet_off(), off(&[]), "not at 21:00");
    clock_at(&engine, &mock, "2030-01-07T21:30:00Z").await;
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));
}

#[tokio::test]
async fn an_override_that_can_not_be_made_is_refused_and_nothing_changes() {
    let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    mock.clear_calls();
    let mut live = engine.subscribe();

    let Err(Error::Refused(refusal)) = override_one(&engine, state::OverrideKind::End, "2030-01-07T21:00:00Z").await
    else {
        panic!("a block that hasn't started was ended")
    };
    let Err(Error::Refused(nobody)) =
        engine.override_block(&one(), state::OverrideKind::Skip, utc("2030-01-07T21:00:00Z"), None).await
    else {
        panic!("nobody signed in skipped a block")
    };

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "block_not_running"));
    assert_eq!(nobody.code(), "not_signed_in");
    assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Bedtime\""]);
    assert_eq!(handed(&mock), vec![], "the HAL was handed nothing");
    assert!(live.try_recv().is_err(), "nothing was announced");
    let next = engine.schedule(&one()).unwrap().status.next;
    assert_eq!(times(&next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

#[tokio::test]
async fn overrides_survive_a_restart_of_the_core() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        mock.set_time(utc("2030-01-07T20:00:00Z"));
        engine.connected(mock, BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
        override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();
    }

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let later = MockHal::new();
    later.set_time(utc("2030-01-07T22:00:00Z"));
    engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(later.internet_off(), off(&[]), "still skipped");
    assert_eq!(later.alarm(), wakes_at("2030-01-08T21:00:00Z"));
}

#[tokio::test]
async fn a_schedule_deleted_and_made_again_under_its_id_has_none_of_its_overrides() {
    let (engine, _mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();

    engine.delete_schedule(&one(), root_on_the_web()).await.unwrap();
    let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
    let again = engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

    assert_eq!(again.id, one());
    assert_eq!(times(&again.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

#[tokio::test]
async fn a_block_moved_to_another_start_and_back_has_none_of_its_overrides() {
    let (engine, _mock) = bedtime_at("2030-01-07T20:00:00Z").await;
    override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();
    let starting = |start: &str| ScheduleSpecPatch {
        blocks: Some(every_day("", &[], start, "07:00").blocks),
        ..Default::default()
    };

    engine.update_schedule(&one(), &starting("22:00"), root_on_the_web()).await.unwrap();
    let back = engine.update_schedule(&one(), &starting("21:00"), root_on_the_web()).await.unwrap();

    assert_eq!(times(&back.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
}

// ---- promoting a device out of Untrusted ----

/// The rate limits area as the HAL gets it: Untrusted throttled to a megabit each way, with these
/// hardware addresses in it.
fn throttled(untrusted: &[&str]) -> RateLimits {
    RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: untrusted.iter().map(|d| d.to_string()).collect(),
            download_kbps: 1000,
            upload_kbps: 1000,
        }],
    }
}

/// The areas the HAL was handed since the calls were last cleared, without the clock's readings.
fn handed(mock: &MockHal) -> Vec<Call> {
    mock.calls().into_iter().filter(|call| *call != Call::Now).collect()
}

#[tokio::test]
async fn a_device_in_untrusted_is_throttled_and_once_promoted_the_hal_routes_it_in_its_new_group_unthrottled() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:01"])));
    mock.clear_calls();

    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    // Every access group shares the one network so far, so the networks and DHCP areas stay as
    // they are: only who is in which group changes.
    assert_eq!(
        handed(&mock),
        vec![
            Call::ApplyReachability(activated_area(routed(&["02:00:00:00:00:01"], &[], &[]), &[])),
            Call::ApplyRateLimits(throttled(&[])),
        ]
    );
    assert_eq!(summaries(&engine), ["Activated", "Moved device \"tablet\" to Home"]);
}

#[tokio::test]
async fn the_same_move_takes_a_device_between_any_two_groups_and_back_into_untrusteds_throttle() {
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
async fn a_promotion_survives_a_restart_of_the_core_and_the_hal_that_connects_gets_it() {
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

// ---- rollback and the confirm window ----
//
// The mock's clock stands at 12:00 on 2030-01-07, so a risky change made then is pending until
// 12:01:30.

const TABLET: &str = "02:00:00:00:00:01";

/// An activated appliance with three revisions: 1, Activate, with the tablet in Untrusted; 2, the
/// tablet moved to Home; 3, Home renamed "Family". The HAL's clock stands at 12:00 on 2030-01-07.
async fn with_three_revisions() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
    clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
    (engine, mock, tablet)
}

#[tokio::test]
async fn rolling_back_hands_the_hal_that_revisions_state_in_every_area_and_is_a_new_revision_pending_for_90_seconds() {
    let (engine, mock, tablet) = with_three_revisions().await;
    mock.clear_calls();

    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    assert_eq!(
        handed(&mock),
        vec![
            Call::ApplyAlarm(Alarm { wake_at: Some(Time(utc("2030-01-07T12:01:30Z"))) }),
            Call::ApplyReachability(activated_area(routed(&[], &[], &[TABLET]), &[])),
            Call::ApplyRateLimits(throttled(&[TABLET])),
        ]
    );
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
    let rollback = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(
        (rollback.id, rollback.status.made_at, rollback.status.summary.as_str()),
        (RevisionId(4), utc("2030-01-07T12:00:00Z"), "Rolled back to revision 1")
    );
    assert_eq!(rollback.status.made_by, root_on_the_web());
    assert_eq!(window.id, RevisionId(4), "the window is named by the first revision in it");
    assert_eq!(window.status.revisions, vec![rollback]);
    assert_eq!(window.status.reverts_to, RevisionId(3));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
    assert_eq!(engine.confirm_window().unwrap(), Some(window));
}

#[tokio::test]
async fn a_confirmed_rollback_stays_past_its_deadline_and_rolling_back_from_it_undoes_it() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    engine.confirm(window.id, root_on_the_web()).await.unwrap();

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(mock.alarm(), Some(Alarm::default()), "nothing to wake the core for");
    clock_at(&engine, &mock, "2030-01-07T12:05:00Z").await;
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted(), "it stays");
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 1");

    // Undo the rollback: roll back to the revision before it.
    let undo = engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();
    engine.confirm(undo.id, root_on_the_web()).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));
    assert_eq!(summaries(&engine)[3..], ["Rolled back to revision 1", "Rolled back to revision 3"]);
}

#[tokio::test]
async fn with_no_confirm_the_rollback_reverts_when_the_hals_clock_reaches_its_deadline_as_a_revision_of_its_own() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let confirmed = (mock.reachability(), mock.rate_limits());
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let mut live = engine.subscribe();

    clock_at(&engine, &mock, "2030-01-07T12:01:29Z").await;
    assert!(engine.confirm_window().unwrap().is_some(), "a second before, it is still open");

    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!((mock.reachability(), mock.rate_limits()), confirmed, "the HAL has revision 3's state again");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    let revert = engine.revisions().unwrap().pop().unwrap();
    let by_itself = RevisionStatus {
        made_at: utc("2030-01-07T12:01:30Z"),
        made_by: None,
        summary: "Reverted revision 4: nobody confirmed it".into(),
        same_as_now: true,
    };
    assert_eq!(revert, Revision { id: RevisionId(5), status: by_itself });
    let notice = RevertNotice {
        status: RevertNoticeStatus {
            summary: "Rolled back to revision 1".into(),
            reverted_at: utc("2030-01-07T12:01:30Z"),
        },
    };
    assert_eq!(engine.revert_notice(), Some(notice.clone()), "every client is to see it");
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    for heard in [
        Changed::Revision(revert),
        Changed::RevertNotice(Some(notice)),
        Changed::ConfirmWindow(None),
        Changed::Device(engine.device(&tablet).unwrap()),
        Changed::Group(engine.group(&GroupId::home()).unwrap()),
    ] {
        assert!(announced.contains(&heard), "{heard:?} wasn't announced: {announced:?}");
    }
}

#[tokio::test]
async fn a_clock_that_jumps_forward_past_the_deadline_reverts_at_once_and_one_that_jumps_back_leaves_no_more_than_90_seconds()
 {
    let (engine, mock, _tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    // An hour back, as NTP may set a clock that ran fast: the window doesn't get an hour longer.
    clock_at(&engine, &mock, "2030-01-07T11:00:00Z").await;

    let window = engine.confirm_window().unwrap().expect("still open");
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T11:01:30Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T11:01:30Z"));

    // A day forward: past the deadline at once.
    clock_at(&engine, &mock, "2030-01-08T11:00:00Z").await;

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
}

/// The calls of `mock` that handed it the reachability area.
fn reachability_handed(mock: &MockHal) -> Vec<Reachability> {
    mock.calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::ApplyReachability(area) => Some(area),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn a_change_pending_when_the_core_stops_is_reverted_when_it_starts_and_the_hal_is_never_handed_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let tablet = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.observed(lease(TABLET, "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        mock.set_time(utc("2030-01-07T12:00:00Z"));
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        tablet
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    // Well within the 90 seconds: it is reverted all the same.
    mock.set_time(utc("2030-01-07T12:00:10Z"));
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(
        reachability_handed(&mock),
        [activated_area(routed(&[TABLET], &[], &[]), &[])],
        "only revision 2's state, the confirmed one"
    );
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    let revert = engine.revisions().unwrap().pop().unwrap();
    let by_itself = RevisionStatus {
        made_at: utc("2030-01-07T12:00:10Z"),
        made_by: None,
        summary: "Reverted revision 3: the appliance restarted before it was confirmed".into(),
        same_as_now: true,
    };
    assert_eq!(revert, Revision { id: RevisionId(4), status: by_itself });
}

#[tokio::test]
async fn the_revert_notice_stays_across_restarts_until_it_is_dismissed_and_then_every_client_hears_it_gone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let started = || async {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        engine.erases(factory_reset::Files::beside(&path));
        let mock = MockHal::new();
        mock.set_time(utc("2030-01-07T12:00:10Z"));
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine
    };
    {
        let engine = started().await;
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();
        assert_eq!(engine.revert_notice(), None, "nothing reverted yet");
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    }
    // The core started again before anyone confirmed it: reverted, and noted.
    let engine = started().await;
    let reverted = engine.revert_notice().expect("noted");
    assert_eq!(reverted.status.summary, "Rolled back to revision 1");
    assert_eq!(reverted.status.reverted_at, utc("2030-01-07T12:00:10Z"));
    drop(engine);

    let engine = started().await;
    assert_eq!(engine.revert_notice(), Some(reverted), "it stays until it is dismissed");
    let mut live = engine.subscribe();
    engine.dismiss_revert_notice().unwrap();

    assert_eq!(engine.revert_notice(), None);
    assert_eq!(live.try_recv().ok(), Some(Changed::RevertNotice(None)));
    engine.dismiss_revert_notice().unwrap();
    assert!(live.try_recv().is_err(), "dismissed again, nothing changes");
    drop(engine);
    assert_eq!(started().await.revert_notice(), None, "and it doesn't come back");
}

#[tokio::test]
async fn changes_pending_together_when_the_core_stops_are_reverted_together_when_it_starts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let tablet = {
        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.observed(lease(TABLET, "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
        tablet
    };

    let engine = Engine::new(SqliteStore::open(&path).unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(engine.confirm_window().unwrap(), None);
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
    assert_eq!(
        summaries(&engine)[5..],
        ["Reverted revisions 3 to 5: the appliance restarted before they were confirmed"]
    );
    let reverted = summaries(&engine)[2..5].join(", ");
    assert_eq!(engine.revert_notice().unwrap().status.summary, reverted, "the summary of each, oldest first");
}

#[tokio::test]
async fn when_the_hal_reconnects_it_is_handed_the_running_revision_and_the_window_keeps_its_time() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let pending = (mock.reachability(), mock.rate_limits());
    engine.disconnected().await;

    let again = MockHal::new();
    again.set_time(utc("2030-01-07T12:00:40Z"));
    engine.connected(again.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!((again.reachability(), again.rate_limits()), pending, "the pending revision is the running one");
    assert_eq!(again.alarm(), wakes_at("2030-01-07T12:01:30Z"));
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 1");
    clock_at(&engine, &again, "2030-01-07T12:01:30Z").await;
    assert_eq!(engine.confirm_window().unwrap(), None, "reverted on time");
    assert_eq!(again.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
}

#[tokio::test]
async fn while_no_hal_is_connected_a_confirm_is_refused_and_a_window_that_ran_out_meanwhile_reverts_when_one_connects()
{
    let (engine, _mock, _tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    engine.disconnected().await;

    let Err(Error::Refused(refused)) = engine.confirm(window.id, root_on_the_web()).await else {
        panic!("confirmed with no HAL")
    };

    assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "no_hal"));
    assert!(engine.confirm_window().unwrap().is_some(), "it keeps running");
    let again = MockHal::new();
    again.set_time(utc("2030-01-07T12:05:00Z"));
    engine.connected(again.clone(), BOX.to_vec()).await.unwrap();
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
    assert_eq!(reachability_handed(&again), [activated_area(routed(&[TABLET], &[], &[]), &[])]);
}

#[tokio::test]
async fn a_confirm_names_the_window_it_confirms_and_one_that_is_not_open_is_refused() {
    let (engine, _mock, _tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

    let Err(Error::Refused(other)) = engine.confirm(RevisionId(3), root_on_the_web()).await else {
        panic!("confirmed a window that isn't open")
    };
    let Err(Error::Refused(nobody)) = engine.confirm(window.id, None).await else { panic!("confirmed by nobody") };
    engine.confirm(window.id, root_on_the_web()).await.unwrap();
    let Err(Error::Refused(again)) = engine.confirm(window.id, root_on_the_web()).await else {
        panic!("confirmed twice")
    };

    assert_eq!((other.kind, other.code()), (RefusalKind::NotFound, "not_pending"));
    assert_eq!((nobody.kind, nobody.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
    assert_eq!(again.message(), "No change is pending in window 4: it was confirmed or reverted.");
}

#[tokio::test]
async fn a_rollback_to_a_revision_there_is_not_or_to_the_state_it_is_in_is_refused_and_nothing_changes() {
    let (engine, _mock, _tablet) = with_three_revisions().await;

    let Err(Error::Refused(missing)) = engine.roll_back(RevisionId(9), root_on_the_web(), None).await else {
        panic!("rolled back to revision 9")
    };
    let Err(Error::Refused(there)) = engine.roll_back(RevisionId(3), root_on_the_web(), None).await else {
        panic!("rolled back to where it is")
    };

    assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_revision"));
    assert_eq!((there.kind, there.code()), (RefusalKind::Invalid, "already_there"));
    assert_eq!(there.message(), "Nothing would change: the router is already set up as at revision 3.");
    assert_eq!(summaries(&engine).len(), 3);
    assert_eq!(engine.confirm_window().unwrap(), None);
}

#[tokio::test]
async fn a_change_undone_by_hand_leaves_the_appliance_as_at_the_revision_before_it_which_is_listed_so() {
    let (engine, _mock, tablet) = with_three_revisions().await;
    let same = |engine: &Engine| {
        engine.latest_revisions(None).unwrap().into_iter().map(|r| (r.id.0, r.status.same_as_now)).collect::<Vec<_>>()
    };
    assert_eq!(same(&engine), [(3, true), (2, false), (1, false)]);

    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
    engine.update_device(&tablet, &rename("tablet"), root_on_the_web(), None).await.unwrap();

    assert_eq!(same(&engine), [(5, true), (4, false), (3, true), (2, false), (1, false)]);
    let Err(Error::Refused(there)) = engine.roll_back(RevisionId(3), root_on_the_web(), None).await else {
        panic!("rolled back to where it is")
    };
    assert_eq!(there.message(), "Nothing would change: the router is already set up as at revision 3.");
}

#[tokio::test]
async fn after_activate_the_wan_set_by_hand_and_a_groups_management_access_go_through_the_window() {
    let (engine, mock, _tablet) = with_three_revisions().await;

    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();

    assert_eq!(wan_port(&mock), Some(4), "applied at once");
    let window = engine.confirm_window().unwrap().expect("pending");
    assert_eq!(window.status.revisions[0].status.summary, "Set the WAN to port 4");
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert_eq!(wan_port(&mock), None, "reverted: activated with no WAN");

    let off = GroupSpecPatch { management: Some(false), ..Default::default() };
    engine.update_group(&GroupId::home(), &off, root_on_the_web(), None).await.unwrap();

    assert!(!mock.reachability().unwrap().groups[0].management, "applied at once");
    let window = engine.confirm_window().unwrap().expect("pending");
    assert_eq!(window.status.revisions[0].status.summary, "Turned off management access for access group \"Family\"");
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:03:00Z"));
    clock_at(&engine, &mock, "2030-01-07T12:03:00Z").await;
    assert!(mock.reachability().unwrap().groups[0].management, "reverted");
    assert!(engine.group(&GroupId::home()).unwrap().spec.management);
}

#[tokio::test]
async fn a_change_made_while_a_change_is_pending_is_applied_at_once_and_joins_the_window_restarting_its_90_seconds() {
    let (engine, mock, tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    let mut live = engine.subscribe();
    mock.set_time(utc("2030-01-07T12:01:00Z"));

    // Not risky by itself, and from another client: it joins all the same.
    let other = Some(Author { account: AccountId::root(), via: Via::Cli });
    let renamed = engine.update_device(&tablet, &rename("Kitchen tablet"), other, None).await.unwrap();

    assert_eq!(renamed.spec.name, "Kitchen tablet", "applied at once");
    let window = engine.confirm_window().unwrap().expect("still open");
    let pending: Vec<_> = window.status.revisions.iter().map(|r| (r.id, r.status.summary.as_str())).collect();
    assert_eq!(
        pending,
        [
            (RevisionId(4), "Rolled back to revision 1"),
            (RevisionId(5), "Renamed device \"tablet\" to \"Kitchen tablet\"")
        ]
    );
    assert_eq!(window.id, RevisionId(4), "the same window");
    assert_eq!(window.status.reverts_to, RevisionId(3));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:30Z"), "90 seconds from the rename");
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:02:30Z"));
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(announced.contains(&Changed::ConfirmWindow(Some(window))), "{announced:?}");

    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert!(engine.confirm_window().unwrap().is_some(), "the first deadline is no longer the one");
}

#[tokio::test]
async fn a_rollback_made_while_a_change_is_pending_answers_the_window_it_joined_and_its_confirm_keeps_every_change_in_it()
 {
    let (engine, mock, tablet) = with_three_revisions().await;
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();
    mock.set_time(utc("2030-01-07T12:00:30Z"));

    let window = engine.roll_back(RevisionId(2), root_on_the_web(), None).await.unwrap();

    let pending: Vec<_> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
    assert_eq!(pending, ["Set the WAN to port 4", "Rolled back to revision 2"]);
    assert_eq!((window.id, window.status.reverts_to), (RevisionId(4), RevisionId(3)));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:00Z"));

    engine.confirm(window.id, root_on_the_web()).await.unwrap();

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(mock.alarm(), Some(Alarm::default()), "nothing to wake the core for");
    clock_at(&engine, &mock, "2030-01-07T12:10:00Z").await;
    assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 2", "nothing reverted");
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home", "the rollback stays");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(wan_port(&mock), None, "revision 2 had no WAN: the rollback set none");
}

#[tokio::test]
async fn a_schedule_made_and_overridden_while_a_change_is_pending_joins_the_window_and_reverts_with_it() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    let before = mock.internet_off();
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:00:20Z"));
    engine.create_schedule(&every_day("Lunch", &[GroupId::home()], "11:00", "13:00"), root_on_the_web()).await.unwrap();
    assert_eq!(mock.internet_off(), off(&[("home", "2030-01-07T13:00:00Z")]), "applied at once");
    mock.set_time(utc("2030-01-07T12:00:40Z"));

    engine
        .override_block(&one(), state::OverrideKind::End, utc("2030-01-07T11:00:00Z"), root_on_the_web())
        .await
        .unwrap();

    assert_eq!(mock.internet_off(), off(&[]), "applied at once");
    let window = engine.confirm_window().unwrap().expect("still open");
    let pending: Vec<_> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
    assert_eq!(
        pending,
        [
            "Rolled back to revision 1",
            "Created schedule \"Lunch\"",
            "Ended schedule \"Lunch\" early, on Mon 7 Jan at 12:00"
        ]
    );
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:10Z"));
    assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:02:10Z"));

    clock_at(&engine, &mock, "2030-01-07T12:02:10Z").await;

    assert_eq!(engine.schedules().unwrap(), vec![]);
    assert_eq!(mock.internet_off(), before);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 to 6: nobody confirmed them");
}

#[tokio::test]
async fn a_window_that_gathers_more_changes_than_a_page_of_revisions_holds_them_all_under_its_id() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let first = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    for n in 1..=REVISIONS_PER_PAGE {
        engine.update_device(&tablet, &rename(&format!("tablet {n}")), root_on_the_web(), None).await.unwrap();
    }

    let window = engine.confirm_window().unwrap().expect("still open");

    assert_eq!(window.id, first.id);
    assert_eq!(window.status.revisions.len(), REVISIONS_PER_PAGE + 1);
    assert_eq!(window.status.revisions[0].status.summary, "Rolled back to revision 1");
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 to 104: nobody confirmed them");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
}

#[tokio::test]
async fn a_change_that_comes_after_the_deadline_by_the_hals_clock_is_refused_and_the_window_reverts_first() {
    let (engine, mock, tablet) = with_three_revisions().await;
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    // The deadline passes, and the HAL's reading of it hasn't reached the core yet.
    mock.set_time(utc("2030-01-07T12:01:31Z"));

    let Err(Error::Refused(late)) =
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await
    else {
        panic!("a change restarted a window that had run out")
    };

    assert_eq!((late.kind, late.code()), (RefusalKind::Conflict, "reverted"));
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine)[3..], ["Rolled back to revision 1", "Reverted revision 4: nobody confirmed it"]);
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]), "the HAL has revision 3's state");
    assert_eq!(mock.alarm(), Some(Alarm::default()));
}

#[tokio::test]
async fn with_no_confirm_every_change_in_the_window_reverts_together_as_one_revision() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let confirmed = (mock.reachability(), mock.rate_limits());
    engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:01:00Z"));
    engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

    clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;

    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!((mock.reachability(), mock.rate_limits()), confirmed, "the HAL has revision 3's state again");
    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    let revert = engine.revisions().unwrap().pop().unwrap();
    let by_itself = RevisionStatus {
        made_at: utc("2030-01-07T12:02:30Z"),
        made_by: None,
        summary: "Reverted revisions 4 and 5: nobody confirmed them".into(),
        same_as_now: true,
    };
    assert_eq!(revert, Revision { id: RevisionId(6), status: by_itself });
}

#[tokio::test]
async fn a_confirm_that_comes_after_the_deadline_by_the_hals_clock_is_refused_and_the_change_reverts() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    // The deadline passes, and the HAL's reading of it hasn't reached the core yet.
    mock.set_time(utc("2030-01-07T12:01:31Z"));

    let Err(Error::Refused(late)) = engine.confirm(window.id, root_on_the_web()).await else {
        panic!("confirmed after the deadline")
    };

    assert_eq!((late.kind, late.code()), (RefusalKind::NotFound, "not_pending"));
    assert_eq!(engine.confirm_window().unwrap(), None);
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
}

#[tokio::test]
async fn rolling_back_across_the_wan_and_a_schedule_hands_the_hal_every_area_as_it_was() {
    let (engine, mock, _tablet) = with_three_revisions().await;
    let before = (mock.networks(), mock.dhcp(), mock.internet_off(), mock.reachability(), mock.rate_limits());
    engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();
    engine.confirm(RevisionId(4), root_on_the_web()).await.unwrap();
    engine.create_schedule(&every_day("Lunch", &[GroupId::home()], "11:00", "13:00"), root_on_the_web()).await.unwrap();
    engine
        .update_device(&engine.devices().unwrap()[0].id, &move_to(GroupId::visitors()), root_on_the_web(), None)
        .await
        .unwrap();
    assert_ne!(
        (mock.networks(), mock.dhcp(), mock.internet_off()),
        (before.0.clone(), before.1.clone(), before.2.clone())
    );

    let window = engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();
    engine.confirm(window.id, root_on_the_web()).await.unwrap();

    assert_eq!((mock.networks(), mock.dhcp(), mock.internet_off(), mock.reachability(), mock.rate_limits()), before);
    assert_eq!(engine.schedules().unwrap(), vec![]);
}

// ---- changesets: several operations at once, and their preview ----

/// A changeset of these operations, written as a client writes them, with no preview behind it.
fn changeset(operations: serde_json::Value) -> ChangesetSpec {
    serde_json::from_value(serde_json::json!({ "operations": operations })).unwrap()
}

/// Everything announced so far.
fn drained(live: &mut broadcast::Receiver<Changed>) -> Vec<Changed> {
    std::iter::from_fn(|| live.try_recv().ok()).collect()
}

#[tokio::test]
async fn a_single_write_and_a_changeset_of_it_hand_over_and_announce_the_same() {
    let moved = serde_json::json!([
        { "op": "update_device", "id": "1", "spec": { "group": "visitors", "paused": true } },
    ]);
    let (single, single_hal, tablet) = activated_with_a_tablet().await;
    let (set, set_hal, _) = activated_with_a_tablet().await;
    let (mut single_live, mut set_live) = (single.subscribe(), set.subscribe());
    single_hal.clear_calls();
    set_hal.clear_calls();

    let patch = DeviceSpecPatch { group: Some(GroupId::visitors()), paused: Some(true), ..Default::default() };
    single.update_device(&tablet, &patch, root_on_the_web(), None).await.unwrap();
    set.apply(&changeset(moved), root_on_the_web(), None).await.unwrap();

    assert_eq!(single_hal.calls(), set_hal.calls());
    let announced = drained(&mut single_live);
    assert!(announced.iter().any(|c| matches!(c, Changed::Device(_))), "{announced:?}");
    assert_eq!(announced, drained(&mut set_live));
}

#[tokio::test]
async fn a_changeset_applies_every_operation_at_once_as_one_revision_and_the_hal_gets_them_all() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let mut live = engine.subscribe();

    let applied = engine
        .apply(
            &changeset(serde_json::json!([
                { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet", "group": "home" } },
                { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
                { "op": "create_schedule", "spec": every_day("Lunch", &[GroupId::home()], "11:00", "13:00") },
            ])),
            root_on_the_web(),
            None,
        )
        .await
        .unwrap();

    let summary = "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; \
                       Paused access group \"Visitors\"; Created schedule \"Lunch\"";
    assert_eq!(summaries(&engine), ["Activated", summary]);
    let revision = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(applied.status.revision, Some(revision.clone()));
    assert_eq!(applied.status.pending, None, "nothing in it is risky");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "Kitchen tablet");
    assert!(engine.group(&GroupId::visitors()).unwrap().spec.paused);
    assert_eq!(engine.schedule(&one()).unwrap().spec.name, "Lunch");
    assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));
    let heard: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    for item in [
        Changed::Revision(revision),
        Changed::Device(engine.device(&tablet).unwrap()),
        Changed::Group(engine.group(&GroupId::visitors()).unwrap()),
        Changed::Schedule(engine.schedule(&one()).unwrap()),
    ] {
        assert!(heard.contains(&item), "{item:?} wasn't announced: {heard:?}");
    }
}

#[tokio::test]
async fn a_changeset_with_one_operation_that_can_not_be_made_makes_none_of_them_and_says_which() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    mock.clear_calls();

    let some_impossible = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
        { "op": "update_group", "id": "home", "spec": { "paused": true } },
        { "op": "update_device", "id": tablet, "spec": { "group": "garage" } },
    ]));

    let refusal = refused(engine.apply(&some_impossible, root_on_the_web(), None).await);

    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_group"));
    assert_eq!(refusal.message(), "Operation 3: There is no access group garage.");
    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    assert!(!engine.group(&GroupId::home()).unwrap().spec.paused);
    assert_eq!(handed(&mock), [], "the HAL was handed nothing");
}

#[tokio::test]
async fn a_changeset_that_changes_nothing_makes_no_revision() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let nothing = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "group": "untrusted", "paused": false } },
        { "op": "update_group", "id": "home", "spec": { "name": "Home" } },
        { "op": "update_wan", "id": "1", "spec": {} },
    ]));

    let applied = engine.apply(&nothing, root_on_the_web(), None).await.unwrap();

    assert_eq!(applied.status, AppliedStatus { revision: None, pending: None });
    assert_eq!(summaries(&engine), ["Activated"]);
    let preview = engine.preview(&nothing, None).await.unwrap();
    assert_eq!(
        preview.status,
        PreviewStatus { summary: None, diff: vec![], warnings: vec![], risky: false, joins: None }
    );
}

#[tokio::test]
async fn a_preview_answers_what_would_change_and_the_revision_it_was_made_against_and_changes_nothing() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    let device = engine.device(&tablet).unwrap();
    let home = engine.group(&GroupId::home()).unwrap();
    mock.clear_calls();
    let mut live = engine.subscribe();
    let wanted = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet", "group": "home" } },
        { "op": "create_schedule", "spec": every_day("Lunch", &[GroupId::home()], "11:00", "13:00") },
    ]));

    let preview = engine.preview(&wanted, None).await.unwrap();

    assert_eq!(preview.spec, ChangesetSpec { base: Some(RevisionId(1)), ..wanted });
    let status = preview.status;
    assert_eq!(
        status.summary.as_deref(),
        Some("Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; Created schedule \"Lunch\"")
    );
    assert_eq!((status.warnings, status.risky), (vec![], false));
    let [
        Difference::Devices { id: device_id, before: device_before, after: device_after },
        Difference::Groups { id: group_id, before: group_before, after: group_after },
        Difference::Schedules { id: schedule_id, before: None, after: Some(schedule) },
    ] = &status.diff[..]
    else {
        panic!("not the diff: {:?}", status.diff)
    };
    assert_eq!((device_id, device_before), (&tablet, &device));
    let renamed = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false };
    assert_eq!(device_after, &Device { spec: renamed, ..device.clone() });
    // Home is no different as people set it, but the schedule covers it now: its next block.
    assert_eq!((group_id, group_before), (&GroupId::home(), &home));
    assert_eq!(times(&group_after.status.next_block), from_to("2030-01-01T11:00:00Z", "2030-01-01T13:00:00Z"));
    assert_eq!((schedule_id, schedule.spec.name.as_str()), (&one(), "Lunch"));
    assert_eq!(engine.device(&tablet).unwrap(), device, "nothing changed");
    assert_eq!(engine.schedules().unwrap(), vec![]);
    assert_eq!(summaries(&engine), ["Activated"]);
    assert_eq!(handed(&mock), [], "the HAL was handed nothing");
    assert!(live.try_recv().is_err(), "nobody heard of anything");
}

/// The changeset of these operations as a preview of them now hands it back, ready to apply.
async fn previewed(engine: &Engine, operations: serde_json::Value) -> ChangesetSpec {
    engine.preview(&changeset(operations), None).await.unwrap().spec
}

fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> Refusal {
    match result {
        Err(Error::Refused(refusal)) => refusal,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn applying_a_previewed_changeset_is_refused_once_something_it_touches_changed_and_not_for_anything_else() {
    let (engine, _mock, tablet) = activated_with_a_tablet().await;
    let rename =
        previewed(&engine, serde_json::json!([{ "op": "update_device", "id": tablet, "spec": { "name": "Kitchen" } }]))
            .await;
    let pause_home =
        previewed(&engine, serde_json::json!([{ "op": "update_group", "id": "home", "spec": { "paused": true } }]))
            .await;

    // Meanwhile another client moves the tablet: the rename touches it, pausing Home doesn't.
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

    let stale = refused(engine.apply(&rename, root_on_the_web(), None).await);
    assert_eq!((stale.kind, stale.code()), (RefusalKind::Conflict, "changed_since_preview"));
    assert_eq!(stale.message(), "Device 1 changed since this changeset was previewed at revision 1: preview it again.");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    let again = refused(engine.preview(&rename, None).await);
    assert_eq!(again.code(), "changed_since_preview", "a preview of it says so too");
    engine.apply(&pause_home, root_on_the_web(), None).await.unwrap();
    assert!(engine.group(&GroupId::home()).unwrap().spec.paused);
    assert_eq!(summaries(&engine), ["Activated", "Moved device \"tablet\" to Home", "Paused access group \"Home\""]);
}

#[tokio::test]
async fn of_two_previewed_changesets_that_create_a_schedule_the_second_is_refused_once_the_first_is_applied() {
    let (engine, _mock, _tablet) = activated_with_a_tablet().await;
    let create = |name| {
        serde_json::json!([
            { "op": "create_schedule", "spec": every_day(name, &[GroupId::home()], "11:00", "13:00") }
        ])
    };
    let lunch = previewed(&engine, create("Lunch")).await;
    let dinner = previewed(&engine, create("Dinner")).await;

    engine.apply(&lunch, root_on_the_web(), None).await.unwrap();
    let second = refused(engine.apply(&dinner, root_on_the_web(), None).await);

    assert_eq!(
        second.message(),
        "The schedules changed since this changeset was previewed at revision 1: preview it again."
    );
    let gone = ChangesetSpec { base: Some(RevisionId(9)), ..lunch };
    assert_eq!(refused(engine.apply(&gone, root_on_the_web(), None).await).code(), "no_such_revision");
    assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Lunch\""]);
}

// The device a request comes from is handed in, as the API does from the request's address.

/// Whether the HAL was last handed Home with management access.
fn home_manages(mock: &MockHal) -> bool {
    mock.reachability().unwrap().groups.iter().any(|group| group.id == "home" && group.management)
}

#[tokio::test]
async fn a_changeset_that_cuts_the_callers_own_management_access_is_risky_in_its_preview_and_goes_through_the_window() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let off = changeset(serde_json::json!([
        { "op": "update_group", "id": "home", "spec": { "management": false } },
    ]));

    let preview = engine.preview(&off, Some(&tablet)).await.unwrap();

    assert!(preview.status.risky);
    let codes: Vec<_> = preview.status.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes, ["cuts_your_management_access", "management_access"]);
    let from_elsewhere = engine.preview(&off, None).await.unwrap();
    let codes: Vec<_> = from_elsewhere.status.warnings.iter().map(|w| w.code.as_str()).collect();
    assert_eq!(codes, ["management_access"], "risky for Home's devices, but not the caller's own");

    let applied = engine.apply(&preview.spec, root_on_the_web(), Some(&tablet)).await.unwrap();

    assert!(!home_manages(&mock), "applied at once");
    let revision = applied.status.revision.unwrap();
    let window = applied.status.pending.expect("pending in the window");
    assert_eq!((window.id, window.status.revisions.clone()), (revision.id, vec![revision]));
    assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
    assert_eq!(engine.confirm_window().unwrap(), Some(window));
    clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
    assert!(engine.group(&GroupId::home()).unwrap().spec.management, "reverted, nobody confirmed it");
    assert!(home_manages(&mock));
}

#[tokio::test]
async fn the_lockout_rules_refuse_a_single_write_a_changeset_and_its_preview_from_the_device_alike() {
    let (engine, _mock, tablet) = with_three_revisions().await;
    let before = summaries(&engine);
    let pause_home_too = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
        { "op": "update_group", "id": "home", "spec": { "paused": true } },
    ]));

    let codes = [
        refused(engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), Some(&tablet)).await),
        refused(engine.update_group(&GroupId::home(), &pause_group(true), root_on_the_web(), Some(&tablet)).await),
        refused(engine.preview(&pause_home_too, Some(&tablet)).await),
        refused(engine.apply(&pause_home_too, root_on_the_web(), Some(&tablet)).await),
    ]
    .map(|refusal| refusal.code());

    assert_eq!(codes, ["cuts_your_own_access"; 4]);
    assert_eq!(summaries(&engine), before, "nothing changed");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
}

#[tokio::test]
async fn a_changeset_applied_while_a_change_is_pending_joins_the_window_as_one_revision_and_its_preview_says_so() {
    let (engine, mock, tablet) = with_three_revisions().await;
    let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
    mock.set_time(utc("2030-01-07T12:01:00Z"));
    let both = changeset(serde_json::json!([
        { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
        { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
    ]));

    let preview = engine.preview(&both, None).await.unwrap();

    assert!(!preview.status.risky, "not risky by itself");
    assert_eq!(preview.status.joins, Some(window.clone()), "it would join the window open now");

    let applied = engine.apply(&preview.spec, root_on_the_web(), None).await.unwrap();

    let revision = applied.status.revision.expect("one revision");
    assert_eq!(revision.id, RevisionId(5));
    let joined = applied.status.pending.expect("pending in the window it joined");
    assert_eq!(joined.id, window.id);
    assert_eq!(joined.status.revisions[1..], [revision]);
    assert_eq!(joined.status.deadline.0.timestamp(), utc("2030-01-07T12:02:30Z"), "90 seconds from it");
    assert_eq!(engine.confirm_window().unwrap(), Some(joined));
    clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;
    assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 and 5: nobody confirmed them");
    assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    assert!(!engine.group(&GroupId::visitors()).unwrap().spec.paused);
    let nothing_open = engine.preview(&both, None).await.unwrap();
    assert_eq!(nothing_open.status.joins, None);
}

// ---- the scan ----

/// Readings from a table, by address: what answers at each.
struct Table(std::collections::BTreeMap<std::net::Ipv4Addr, crate::scan::Reading>);

#[async_trait::async_trait]
impl crate::scan::Reader for Table {
    async fn read(&self, address: std::net::Ipv4Addr) -> Option<crate::scan::Reading> {
        // Each read takes a moment, as over the network, so a scan is still running when a test
        // looks.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        self.0.get(&address).cloned()
    }
}

/// What answers at `192.0.2.N`: it bridges (`services` 2) or not, with a Wi-Fi radio or
/// not, named `name`, with the hardware address `02:00:00:00:00:N`.
fn answering(n: u8, services: i64, wifi: bool, name: &str) -> (std::net::Ipv4Addr, crate::scan::Reading) {
    use crate::scan::{Interface, Reading};
    let mut interfaces = vec![Interface { kind: Some(6), hardware_address: vec![2, 0, 0, 0, 0, n] }];
    if wifi {
        interfaces.push(Interface { kind: Some(71), hardware_address: vec![2, 0, 0, 0, 1, n] });
    }
    let reading = Reading {
        name: Some(name.into()),
        description: Some(format!("Example {name}")),
        services: Some(services),
        interfaces,
    };
    (std::net::Ipv4Addr::new(192, 0, 2, n), reading)
}

/// An engine connected to the mock HAL, whose scan reads `192.0.2.16/28` (14 addresses) from
/// `answers`.
async fn scanning(answers: Vec<(std::net::Ipv4Addr, crate::scan::Reading)>) -> (Arc<Engine>, Arc<MockHal>) {
    let scanner = Scanner {
        range: Some("192.0.2.16/28".parse().unwrap()),
        reader: Arc::new(Table(answers.into_iter().collect())),
    };
    let engine = Engine::with_scanner(SqliteStore::open_in_memory().unwrap(), scanner);
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    (engine, mock)
}

/// A reading that answers at host `n` of whatever network is read.
struct AtHost(u8, crate::scan::Reading);

#[async_trait::async_trait]
impl crate::scan::Reader for AtHost {
    async fn read(&self, address: std::net::Ipv4Addr) -> Option<crate::scan::Reading> {
        (address.octets()[3] == self.0).then(|| self.1.clone())
    }
}

#[tokio::test]
async fn a_scan_with_no_range_of_its_own_reads_the_lan_subnet_and_follows_it_when_it_moves() {
    let (_, switch) = answering(21, 2, false, "hall-switch");
    let scanner = Scanner { range: None, reader: Arc::new(AtHost(21, switch)) };
    let engine = Engine::with_scanner(SqliteStore::open_in_memory().unwrap(), scanner);
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    let first = lan(&mock);

    let job = engine.scan(root()).await.unwrap();
    assert_eq!(job.status.progress.total, 254, "every host of the /24");
    ended(&engine, &job.id).await;
    let found_at = || engine.infrastructure().unwrap()[0].status.ip_address.clone();
    let [a, b, c, _] = first.network.octets();
    assert_eq!(found_at(), format!("{a}.{b}.{c}.21"));

    engine.observed(upstream_in(2, first)).await.unwrap();
    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;

    let [a, b, c, _] = lan(&mock).network.octets();
    assert_eq!(found_at(), format!("{a}.{b}.{c}.21"), "found again in the new subnet");
}

/// Job `id` once it has ended.
async fn ended(engine: &Engine, id: &JobId) -> Job {
    for _ in 0..500 {
        let job = engine.job(id).unwrap();
        if job.status.state != JobState::Running {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job {id} never ended")
}

fn root() -> Option<Author> {
    Some(Author { account: AccountId::root(), via: Via::Web })
}

#[tokio::test]
async fn a_scan_is_a_job_that_finds_the_switches_and_access_points_and_keeps_them() {
    let (engine, mock) =
        scanning(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    let started_at: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
    mock.set_time(started_at);

    let job = engine.scan(root()).await.unwrap();

    assert_eq!(job.status.kind, JobKind::Scan);
    assert_eq!(job.status.state, JobState::Running);
    assert_eq!(job.status.progress, Progress { done: 0, total: 14 });
    assert_eq!(job.status.started_by, root());
    assert_eq!(job.status.started_at, started_at);
    let done = ended(&engine, &job.id).await;
    assert_eq!(done.status.state, JobState::Done);
    assert_eq!(done.status.progress, Progress { done: 14, total: 14 });
    let found = engine.infrastructure().unwrap();
    let kinds: Vec<_> = found.iter().map(|i| (i.spec.name.as_str(), i.spec.kind)).collect();
    assert_eq!(kinds.len(), 2);
    assert!(kinds.contains(&("hall-switch", state::InfrastructureKind::Switch)));
    assert!(kinds.contains(&("attic-ap", state::InfrastructureKind::AccessPoint)));
    let mut ids: Vec<_> = found.iter().map(|i| i.id.clone()).collect();
    let mut result = done.status.result.unwrap();
    ids.sort();
    result.infrastructure.sort();
    assert_eq!(result, ScanResult { infrastructure: ids, devices: vec![] });
    assert!(found.iter().all(|i| i.status.first_seen == started_at && !i.status.adoptable));
    assert_eq!(engine.devices().unwrap(), vec![], "a switch or an access point is no device");
}

#[tokio::test]
async fn a_device_with_a_fixed_address_that_the_scan_found_lands_in_untrusted_and_in_the_setup_group_at_the_hal() {
    // A printer: layers 4 and 7, no bridge.
    let (engine, mock) = scanning(vec![answering(29, 72, false, "printer")]).await;

    let job = engine.scan(root()).await.unwrap();
    let done = ended(&engine, &job.id).await;

    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].spec, DeviceSpec { name: "printer".into(), group: GroupId::untrusted(), paused: false });
    assert_eq!(devices[0].status.ip_address.as_deref(), Some("192.0.2.29"));
    assert_eq!(devices[0].status.hardware_addresses, vec!["02:00:00:00:00:1d".to_string()]);
    assert_eq!(done.status.result.unwrap().devices, vec![devices[0].id.clone()]);
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:1d"])));
    assert_eq!(engine.infrastructure().unwrap(), vec![]);
}

#[tokio::test]
async fn a_device_that_asked_for_an_address_is_found_by_the_scan_as_it_is() {
    let (engine, _mock) = scanning(vec![answering(29, 72, false, "printer")]).await;
    engine.observed(lease("02:00:00:00:00:1d", "office-printer")).await.unwrap();
    let before = engine.devices().unwrap();

    let job = engine.scan(root()).await.unwrap();
    let done = ended(&engine, &job.id).await;

    assert_eq!(engine.devices().unwrap(), before);
    assert_eq!(done.status.result.unwrap().devices, vec![before[0].id.clone()]);
}

#[tokio::test]
async fn a_scan_started_while_one_runs_is_that_one() {
    let (engine, _mock) = scanning(vec![]).await;

    let first = engine.scan(root()).await.unwrap();
    let second = engine.scan(None).await.unwrap();

    assert_eq!(second.id, first.id);
    let first = ended(&engine, &first.id).await;
    let third = engine.scan(None).await.unwrap();
    assert_ne!(third.id, first.id, "once it has ended, a scan is a new job");
    assert_eq!(engine.jobs().len(), 2);
}

#[tokio::test]
async fn clients_hear_the_job_as_it_starts_goes_on_and_ends_and_each_find_as_it_is_found() {
    let (engine, _mock) = scanning(vec![answering(21, 2, false, "hall-switch")]).await;
    let mut live = engine.subscribe();

    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;

    let mut heard = Vec::new();
    while let Ok(changed) = live.try_recv() {
        heard.push(changed);
    }
    let jobs: Vec<_> =
        heard.iter().filter_map(|c| if let Changed::Job(j) = c { Some(j.clone()) } else { None }).collect();
    assert_eq!(jobs.first().unwrap().status.progress.done, 0);
    assert_eq!(jobs.last().unwrap().status.state, JobState::Done);
    assert!(jobs.len() > 2, "and as it went: {}", jobs.len());
    assert!(heard.iter().any(|c| matches!(c, Changed::Infrastructure(i) if i.spec.name == "hall-switch")));
}

#[tokio::test]
async fn a_scan_is_refused_before_any_hal_has_told_the_time() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

    let Err(Error::Refused(refusal)) = engine.scan(root()).await else { panic!("refused") };

    assert_eq!(refusal.code(), "no_hal");
}

// ---- switches and access points: hand setup, the check, trust and the Black hole ----

/// An engine whose scan found the switch `hall-switch` at `192.0.2.21` (`02:00:00:00:00:15`),
/// which answers its check, and the switch itself as clients see it.
async fn with_a_switch() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    let (engine, mock) = scanning(vec![answering(21, 2, false, "hall-switch")]).await;
    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;
    let switch = engine.infrastructure().unwrap().pop().unwrap();
    (engine, mock, switch)
}

fn infrastructure_patch(name: Option<&str>, group: Option<GroupId>, trusted: Option<bool>) -> InfrastructureSpecPatch {
    InfrastructureSpecPatch { name: name.map(Into::into), group, trusted }
}

#[tokio::test]
async fn a_switch_the_scan_found_is_in_untrusted_and_in_the_setup_group_at_the_hal_until_activate() {
    let (engine, mock, switch) = with_a_switch().await;

    assert_eq!(switch.spec.group, GroupId::untrusted());
    assert!(!switch.spec.trusted);
    assert_eq!(switch.status.check, crate::resources::Check::Unchecked);
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();

    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &["02:00:00:00:00:15"]), &[])));
    assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:15"])));
}

#[tokio::test]
async fn a_switch_is_reachable_while_the_hal_sees_its_hardware_address_and_each_change_is_announced() {
    let (engine, mock, switch) = with_a_switch().await;
    assert!(!switch.status.online, "a scan alone says nothing about it now");
    mock.clear_calls();
    let mut live = engine.subscribe();

    engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("the switch was announced") };
    assert!(item.status.online);
    assert_eq!(engine.infrastructure().unwrap(), [item]);

    engine.observed(presence("02:00:00:00:00:15", false)).await.unwrap();
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("the switch was announced") };
    assert!(!item.status.online);
    assert!(live.try_recv().is_err(), "and nothing else");
    assert_eq!(mock.calls(), vec![], "nothing the HAL is handed depends on it");
}

#[tokio::test]
async fn a_switch_the_hal_saw_before_the_scan_found_it_is_reachable_once_found() {
    let (engine, _mock) = scanning(vec![answering(21, 2, false, "hall-switch")]).await;
    engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();

    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;

    assert!(engine.infrastructure().unwrap()[0].status.online);
}

#[tokio::test]
async fn when_the_hal_goes_away_a_switch_is_unreachable_until_a_hal_sees_it_again() {
    let (engine, _mock, _switch) = with_a_switch().await;
    engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();
    let mut live = engine.subscribe();

    engine.disconnected().await;
    let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    let items: Vec<_> =
        announced.iter().filter_map(|c| if let Changed::Infrastructure(i) = c { Some(i) } else { None }).collect();
    assert_eq!(items.len(), 1, "the switch was announced: {announced:?}");
    assert!(!items[0].status.online, "nobody sees it now");

    engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
    assert!(!engine.infrastructure().unwrap()[0].status.online, "what the last HAL saw is forgotten");
}

#[tokio::test]
async fn trust_is_refused_until_the_check_has_passed_and_then_makes_it_reported() {
    let (engine, _mock, switch) = with_a_switch().await;
    let trust = infrastructure_patch(None, None, Some(true));

    let Err(Error::Refused(refusal)) = engine.update_infrastructure(&switch.id, &trust, None).await else {
        panic!("refused")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "not_checked"));
    assert!(!engine.infrastructure_item(&switch.id).unwrap().spec.trusted);

    let mut live = engine.subscribe();
    let checked = engine.check(&switch.id).await.unwrap();

    assert_eq!(checked.status.check, crate::resources::Check::Passed);
    assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(checked.clone()), "clients hear it");
    let trusted = engine.update_infrastructure(&switch.id, &trust, None).await.unwrap();
    assert!(trusted.spec.trusted);
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap(), trusted);
    assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(trusted));
}

#[tokio::test]
async fn a_check_fails_when_nothing_answers_at_its_address_or_something_else_does() {
    let (engine, _mock, switch) = with_a_switch().await;
    let at = "2030-01-01T00:00:00Z".parse().unwrap();
    let elsewhere = |mac: &str, ip: [u8; 4]| crate::scan::Found {
        ip_address: ip.into(),
        hardware_address: mac.into(),
        kind: Some(state::InfrastructureKind::AccessPoint),
        name: None,
        model: None,
    };
    // An access point that no longer answers at 192.0.2.30, and one whose address the switch took.
    let gone = engine.store().record_infrastructure(
        &elsewhere("02:00:00:00:00:30", [192, 0, 2, 30]),
        state::InfrastructureKind::AccessPoint,
        at,
    );
    let moved = engine.store().record_infrastructure(
        &elsewhere("02:00:00:00:00:31", [192, 0, 2, 21]),
        state::InfrastructureKind::AccessPoint,
        at,
    );

    for item in [gone.unwrap(), moved.unwrap()] {
        let checked = engine.check(&item.id).await.unwrap();
        assert_eq!(checked.status.check, crate::resources::Check::Failed, "{}", item.hardware_address);
        let trust = infrastructure_patch(None, None, Some(true));
        let refused = engine.update_infrastructure(&item.id, &trust, None).await;
        assert!(matches!(refused, Err(Error::Refused(r)) if r.code() == "not_checked"));
    }
    assert_eq!(engine.check(&switch.id).await.unwrap().status.check, crate::resources::Check::Passed);
    let Err(Error::Refused(refusal)) = engine.check(&InfrastructureId("9".into())).await else { panic!() };
    assert_eq!(refusal.code(), "no_such_infrastructure");
}

#[tokio::test]
async fn a_switch_is_named_in_place_and_sent_to_the_black_hole_which_black_holes_it_at_the_hal_from_activate() {
    let (engine, mock, switch) = with_a_switch().await;

    let named = infrastructure_patch(Some("Hall switch"), None, None);
    assert_eq!(engine.update_infrastructure(&switch.id, &named, None).await.unwrap().spec.name, "Hall switch");
    let holed = infrastructure_patch(None, Some(GroupId::black_hole()), None);
    let holed = engine.update_infrastructure(&switch.id, &holed, None).await.unwrap();

    assert_eq!(holed.spec.group, GroupId::black_hole());
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])), "nobody is black-holed before Activate");
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &["02:00:00:00:00:15"])));
    assert_eq!(mock.rate_limits(), Some(throttled(&[])));

    let out = infrastructure_patch(None, Some(GroupId::untrusted()), None);
    engine.update_infrastructure(&switch.id, &out, root()).await.unwrap();
    assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[], &["02:00:00:00:00:15"]));
    assert_eq!(engine.infrastructure_item(&switch.id).unwrap().spec.name, "Hall switch");
}

#[tokio::test]
async fn after_activate_a_change_to_a_switch_is_a_revision_and_a_rollback_brings_back_what_it_was() {
    let (engine, _mock, switch) = with_a_switch().await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.activate(root()).await.unwrap();
    engine.check(&switch.id).await.unwrap();

    let both = infrastructure_patch(Some("Hall switch"), None, Some(true));
    engine.update_infrastructure(&switch.id, &both, root()).await.unwrap();

    assert_eq!(summaries(&engine).last().unwrap(), "Renamed switch \"hall-switch\" to \"Hall switch\" and trusted it");
    let mut live = engine.subscribe();
    engine.roll_back(RevisionId(1), root(), None).await.unwrap();
    let item = engine.infrastructure_item(&switch.id).unwrap();
    assert_eq!((item.spec.name.as_str(), item.spec.trusted), ("hall-switch", false));
    let mut heard = Vec::new();
    while let Ok(changed) = live.try_recv() {
        heard.push(changed);
    }
    assert!(heard.contains(&Changed::Infrastructure(item)), "clients hear it as it is again");
}

#[tokio::test]
async fn an_access_point_that_asked_for_an_address_is_no_device_once_the_scan_finds_it_as_one() {
    let (engine, mock) = scanning(vec![answering(22, 78, true, "attic-ap")]).await;
    engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
    assert_eq!(engine.devices().unwrap().len(), 1);
    let mut live = engine.subscribe();

    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;

    assert_eq!(engine.devices().unwrap(), vec![]);
    assert_eq!(engine.infrastructure().unwrap().len(), 1);
    let mut heard = Vec::new();
    while let Ok(changed) = live.try_recv() {
        heard.push(changed);
    }
    assert!(heard.contains(&Changed::Devices(vec![])), "clients drop it from the devices");
    // At the HAL it is placed once, as infrastructure: in the setup group, until Activate.
    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:16"])));
    // Its next lease is no device's either: it is where the access point is now.
    let mut live = engine.subscribe();
    engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
    let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("clients hear the access point") };
    assert_eq!(item.status.ip_address, "192.0.2.10");
    assert_eq!(engine.devices().unwrap(), vec![]);
}

// ---- the household's Wi-Fi ----

/// An engine whose scan found the switch `hall-switch` (`02:00:00:00:00:15`) and the access point
/// `attic-ap` (`02:00:00:00:00:16`), both checked and neither trusted, with the admin password
/// saved, and the access point as clients see it.
async fn with_an_access_point() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    let (engine, mock) =
        scanning(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    for item in engine.infrastructure().unwrap() {
        engine.check(&item.id).await.unwrap();
    }
    let access_point = engine.infrastructure().unwrap().into_iter().find(|i| i.spec.name == "attic-ap").unwrap();
    (engine, mock, access_point)
}

fn wifi_patch(name: Option<&str>, password: Option<&str>) -> WifiSpecPatch {
    WifiSpecPatch { name: name.map(Into::into), password: password.map(Into::into) }
}

#[tokio::test]
async fn with_no_trusted_access_point_there_is_no_wifi_and_the_wizard_has_no_wifi_step() {
    let (engine, _mock, _) = with_an_access_point().await;
    let switch = engine.infrastructure().unwrap().into_iter().find(|i| i.spec.name == "hall-switch").unwrap();

    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();

    assert_eq!(engine.wifi().unwrap(), None, "a switch serves no Wi-Fi");
    assert!(!engine.setup().unwrap().status.steps.contains(&Step::Wifi));
    let Err(Error::Refused(refusal)) = engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await else {
        panic!("refused")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_wifi"));
    let Err(Error::Refused(refusal)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Wifi) }) else {
        panic!("refused")
    };
    assert_eq!(refusal.code(), "no_wifi");
}

#[tokio::test]
async fn trusting_the_first_access_point_brings_in_the_wifi_with_a_suggestion_and_the_wizard_its_step() {
    let (engine, _mock, access_point) = with_an_access_point().await;
    let mut live = engine.subscribe();

    let trusted =
        engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await;

    let wifi = engine.wifi().unwrap().expect("the Wi-Fi is in");
    assert_eq!(wifi.status.access_points, std::slice::from_ref(&access_point.id));
    let suggested = &wifi.spec;
    assert_eq!(wifi_patch(Some(&suggested.name), Some(&suggested.password)).apply_to(suggested), Ok(suggested.clone()));
    let setup = engine.setup().unwrap();
    assert_eq!(
        setup.status.steps,
        [Step::Welcome, Step::Check, Step::Password, Step::Scan, Step::Wifi, Step::Devices, Step::Ready]
    );
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert_eq!(
        heard,
        [Changed::Infrastructure(trusted.unwrap()), Changed::Wifi(Some(wifi.clone())), Changed::Setup(setup)],
        "clients hear the access point, the Wi-Fi and the wizard's new step"
    );
    // Saved once: every read shows the same suggestion (a restart too: the API tests).
    assert_eq!(engine.wifi().unwrap(), Some(wifi));
}

#[tokio::test]
async fn once_the_wifi_is_in_it_stays_with_its_step_and_its_suggestion_through_the_black_hole_and_back() {
    let (engine, _mock, access_point) = with_an_access_point().await;
    let trust = infrastructure_patch(None, None, Some(true));
    engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
    let spec = engine.wifi().unwrap().unwrap().spec;
    let mut live = engine.subscribe();

    let holed = infrastructure_patch(None, Some(GroupId::black_hole()), None);
    engine.update_infrastructure(&access_point.id, &holed, None).await.unwrap();

    let wifi = engine.wifi().unwrap().unwrap();
    assert_eq!((&wifi.spec, wifi.status.access_points.len()), (&spec, 0), "it serves nobody now, and stays");
    assert!(engine.setup().unwrap().status.steps.contains(&Step::Wifi));
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Wifi(Some(wifi))), "clients hear which access points serve it");
    assert!(!heard.iter().any(|changed| matches!(changed, Changed::Setup(_))), "the steps stay as they were");

    engine
        .update_infrastructure(&access_point.id, &infrastructure_patch(None, Some(GroupId::untrusted()), None), None)
        .await
        .unwrap();
    assert_eq!(engine.wifi().unwrap().unwrap().spec, spec, "the suggestion is made once");
}

#[tokio::test]
async fn the_wifi_is_renamed_and_given_a_new_password_and_clients_hear_it() {
    let (engine, mock, access_point) = with_an_access_point().await;
    engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    let calls = mock.calls().len();
    let mut live = engine.subscribe();

    let changed = engine.update_wifi(&wifi_patch(Some(" Attic Loft "), Some("my own words here")), None).await.unwrap();

    assert_eq!(changed.spec, state::WifiSpec { name: "Attic Loft".into(), password: "my own words here".into() });
    assert_eq!(engine.wifi().unwrap(), Some(changed.clone()));
    assert_eq!(live.try_recv().unwrap(), Changed::Wifi(Some(changed.clone())));
    assert_eq!(mock.calls().len(), calls, "the router can't change an access point set up by hand");
    let same = engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await.unwrap();
    assert_eq!(same, changed);
    assert!(live.try_recv().is_err(), "a change that changes nothing is not announced");
    let Err(Error::Refused(refusal)) = engine.update_wifi(&wifi_patch(None, Some("short")), None).await else {
        panic!("refused")
    };
    assert_eq!(refusal.code(), "invalid_wifi_password");
    assert_eq!(engine.wifi().unwrap(), Some(changed));
}

#[tokio::test]
async fn after_activate_a_change_to_the_wifi_is_a_revision_that_never_says_the_password() {
    let (engine, _mock, access_point) = with_an_access_point().await;
    engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.activate(root()).await.unwrap();

    engine.update_wifi(&wifi_patch(Some("Attic Loft"), Some("secret words here")), root()).await.unwrap();
    engine.update_wifi(&wifi_patch(None, Some("other secret words")), root()).await.unwrap();

    assert_eq!(
        summaries(&engine),
        ["Activated", "Renamed the Wi-Fi to \"Attic Loft\" and changed its password", "Changed the Wi-Fi password"]
    );
    let preview = engine
        .preview(&changeset(serde_json::json!([{ "op": "update_wifi", "spec": { "name": "Cellar" } }])), None)
        .await
        .unwrap();
    let [Difference::Wifi { before: Some(before), after: Some(after) }] = preview.status.diff.as_slice() else {
        panic!("{:?}", preview.status.diff)
    };
    assert_eq!((before.spec.name.as_str(), after.spec.name.as_str()), ("Attic Loft", "Cellar"));
    assert_eq!(preview.status.summary.as_deref(), Some("Renamed the Wi-Fi to \"Cellar\""));
    assert!(!preview.status.risky);
}

// ---- the recovery: one device alone with the box soon after boot ----

const ALONE: &str = "02:00:00:00:00:01";

fn secs(s: i64) -> jiff::SignedDuration {
    jiff::SignedDuration::from_secs(s)
}

/// The HAL reports it heard these addresses, each on port 2.
fn heard(addresses: &[&str]) -> Observation {
    Observation::heard(wrenway_hal::Heard {
        addresses: addresses
            .iter()
            .map(|a| wrenway_hal::HeardAddress { hardware_address: a.to_string(), port: 2 })
            .collect(),
    })
}

/// The HAL's clock reads `at`, `since_boot` after the box booted, and wakes the core with it, as
/// at its alarm.
async fn woken(engine: &Engine, mock: &MockHal, at: &str, since_boot: jiff::SignedDuration) {
    let at: jiff::Timestamp = at.parse().unwrap();
    mock.set_time(at);
    mock.set_since_boot(since_boot);
    engine.observed(Observation::clock(ClockReading::new(at, since_boot))).await.unwrap();
}

/// An activated appliance with the tablet in Untrusted, whose box booted 30 seconds ago at
/// noon, and whose HAL has heard only the tablet so far.
async fn tablet_alone() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard(&[ALONE])).await.unwrap();
    (engine, mock, tablet)
}

fn recovery_group(mock: &MockHal) -> Option<AccessGroup> {
    mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "recovery")
}

#[tokio::test]
async fn a_device_heard_alone_for_a_minute_after_boot_reaches_the_management_and_nothing_more() {
    let (engine, mock, _tablet) = tablet_alone().await;
    assert_eq!(recovery_group(&mock), None, "not before a minute of listening");
    assert_eq!(
        mock.alarm().unwrap().wake_at,
        Some(Time("2030-01-07T12:01:00Z".parse().unwrap())),
        "the core is woken once the minute is up"
    );

    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    let reach = mock.reachability().unwrap();
    assert_eq!(
        recovery_group(&mock),
        Some(AccessGroup {
            id: "recovery".into(),
            devices: vec![ALONE.into()],
            reaches: vec![],
            internet: false,
            management: true,
            captive: false,
        })
    );
    let untrusted = reach.groups.iter().find(|g| g.id == "untrusted").unwrap();
    assert!(untrusted.devices.is_empty(), "it left Untrusted for as long as the recovery lasts");
    assert_eq!(
        mock.alarm().unwrap().wake_at,
        Some(Time("2030-01-07T12:09:30Z".parse().unwrap())),
        "and again once the ten minutes since boot are up"
    );
}

#[tokio::test]
async fn ten_minutes_after_boot_the_device_is_back_in_its_own_group() {
    let (engine, mock, _tablet) = tablet_alone().await;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    woken(&engine, &mock, "2030-01-07T12:09:30Z", secs(600)).await;

    assert_eq!(recovery_group(&mock), None);
    let reach = mock.reachability().unwrap();
    assert_eq!(reach.groups.iter().find(|g| g.id == "untrusted").unwrap().devices, vec![ALONE.to_string()]);
}

#[tokio::test]
async fn a_second_device_heard_closes_the_recovery_until_the_box_boots_again() {
    let (engine, mock, _tablet) = tablet_alone().await;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;
    assert!(recovery_group(&mock).is_some());

    engine.observed(heard(&[ALONE, "02:00:00:00:00:02"])).await.unwrap();

    assert_eq!(recovery_group(&mock), None);
    assert_eq!(mock.alarm().unwrap().wake_at, None);
}

#[tokio::test]
async fn a_lease_upstream_closes_it_too() {
    let (engine, mock, _tablet) = tablet_alone().await;
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    engine.observed(upstream(1, 0, None, false)).await.unwrap();

    assert_eq!(recovery_group(&mock), None);
}

#[tokio::test]
async fn a_device_whose_group_reaches_the_management_stays_where_it_is() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard(&[ALONE])).await.unwrap();

    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    assert_eq!(recovery_group(&mock), None);
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap(), "the recovery is open to it all the same");
}

#[tokio::test]
async fn before_activate_nobody_is_moved_since_the_setup_group_reaches_the_management_already() {
    let (engine, mock) = engine_with_password().await;
    engine.observed(lease(ALONE, "tablet")).await.unwrap();
    let tablet = engine.devices().unwrap()[0].id.clone();
    woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
    engine.observed(heard(&[ALONE])).await.unwrap();

    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    assert_eq!(recovery_group(&mock), None);
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap(), "but the recovery is open to it");
}

#[tokio::test]
async fn the_recovery_is_open_only_to_the_device_heard_alone_and_only_by_the_hals_clock_now() {
    let (engine, mock, tablet) = tablet_alone().await;
    engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
    let laptop = engine.devices().unwrap()[1].id.clone();
    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap(), "not before a minute of listening");

    // No alarm needed: the HAL's clock is read afresh.
    mock.set_since_boot(secs(90));

    assert!(engine.recovery_open(Some(&tablet)).await.unwrap());
    assert!(!engine.recovery_open(Some(&laptop)).await.unwrap(), "a device the HAL never heard");
    assert!(!engine.recovery_open(None).await.unwrap(), "a request from no device the core can tell");
    mock.set_since_boot(secs(600));
    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap(), "ten minutes up");
}

#[tokio::test]
async fn a_hal_that_never_said_what_it_heard_opens_no_recovery() {
    let (engine, mock, tablet) = activated_with_a_tablet().await;
    mock.set_since_boot(secs(90));

    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap());
}

#[tokio::test]
async fn a_hal_that_connects_again_must_listen_its_minute_again() {
    let (engine, mock, tablet) = tablet_alone().await;
    mock.set_since_boot(secs(90));
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap());

    engine.disconnected().await;
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.observed(heard(&[ALONE])).await.unwrap();

    assert!(!engine.recovery_open(Some(&tablet)).await.unwrap());
    mock.set_since_boot(secs(150));
    assert!(engine.recovery_open(Some(&tablet)).await.unwrap());
}

#[tokio::test]
async fn signing_in_on_the_device_alone_moves_it_into_home_resumed_as_a_revision_and_keeps_everything_else() {
    let (engine, mock, tablet) = tablet_alone().await;
    engine
        .update_device(&tablet, &DeviceSpecPatch { paused: Some(true), ..Default::default() }, root_on_the_web(), None)
        .await
        .unwrap();
    woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

    engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet)).await.unwrap();

    let device = engine.device(&tablet).unwrap();
    assert_eq!((device.spec.group, device.spec.paused), (GroupId::home(), false));
    assert_eq!(
        summaries(&engine).last().map(String::as_str),
        Some("Moved device \"tablet\" to Home and resumed it, signing in on it alone with the router")
    );
    let revision = engine.revisions().unwrap().pop().unwrap();
    assert_eq!(revision.status.made_by, Some(Author { account: AccountId::root(), via: Via::Web }));
    let reach = mock.reachability().unwrap();
    assert_eq!(recovery_group(&mock), None, "it reaches the management from Home now, with the internet");
    assert_eq!(reach.groups.iter().find(|g| g.id == "home").unwrap().devices, vec![ALONE.to_string()]);
    assert!(reach.paused.is_empty());
}

#[tokio::test]
async fn signing_in_on_a_device_that_is_not_alone_moves_nothing() {
    let (engine, mock, tablet) = tablet_alone().await;
    engine.observed(heard(&[ALONE, "02:00:00:00:00:02"])).await.unwrap();
    mock.set_since_boot(secs(90));
    let revisions = summaries(&engine).len();

    engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet)).await.unwrap();

    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    assert_eq!(summaries(&engine).len(), revisions);
}

#[tokio::test]
async fn a_wrong_password_on_the_device_alone_moves_nothing() {
    let (engine, mock, tablet) = tablet_alone().await;
    mock.set_since_boot(secs(90));

    let refused = engine.sign_in(&AccountId::root(), "not-the-password", Some(&tablet)).await;

    assert!(matches!(refused, Err(Error::Refused(_))));
    assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
}

#[tokio::test]
async fn the_factory_reset_without_the_password_is_refused_unless_the_device_asking_is_alone() {
    let (engine, mock, tablet) = tablet_alone().await;

    let Err(Error::Refused(refusal)) = engine.factory_reset_alone(Some(&tablet)).await else {
        panic!("not before a minute of listening")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "not_alone"));
    assert!(matches!(engine.factory_reset_alone(None).await, Err(Error::Refused(_))));
    let asked = tokio::time::timeout(std::time::Duration::from_millis(50), engine.factory_reset_asked()).await;
    assert!(asked.is_err(), "nothing was asked");

    mock.set_since_boot(secs(90));
    engine.factory_reset_alone(Some(&tablet)).await.unwrap();

    let asked = tokio::time::timeout(std::time::Duration::from_secs(1), engine.factory_reset_asked()).await;
    assert!(asked.is_ok(), "the factory reset is under way");
}
