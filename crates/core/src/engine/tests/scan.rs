//! The engine's tests: the scan.

use super::*;

/// Readings from a table, by address: what answers at each.
pub(super) struct Table(std::collections::BTreeMap<std::net::Ipv4Addr, crate::scan::Reading>);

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
pub(super) fn answering(n: u8, services: i64, wifi: bool, name: &str) -> (std::net::Ipv4Addr, crate::scan::Reading) {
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
pub(super) async fn scanning(answers: Vec<(std::net::Ipv4Addr, crate::scan::Reading)>) -> (Arc<Engine>, Arc<MockHal>) {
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
pub(super) struct AtHost(u8, crate::scan::Reading);

#[async_trait::async_trait]
impl crate::scan::Reader for AtHost {
    async fn read(&self, address: std::net::Ipv4Addr) -> Option<crate::scan::Reading> {
        (address.octets()[3] == self.0).then(|| self.1.clone())
    }
}

#[tokio::test]
pub(super) async fn a_scan_with_no_range_of_its_own_reads_the_lan_subnet_and_follows_it_when_it_moves() {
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
pub(super) async fn ended(engine: &Engine, id: &JobId) -> Job {
    for _ in 0..500 {
        let job = engine.job(id).unwrap();
        if job.status.state != JobState::Running {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job {id} never ended")
}

pub(super) fn root() -> Option<Author> {
    Some(Author { account: AccountId::root(), via: Via::Web })
}

#[tokio::test]
pub(super) async fn a_scan_is_a_job_that_finds_the_switches_and_access_points_and_keeps_them() {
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
pub(super) async fn a_device_with_a_fixed_address_that_the_scan_found_lands_in_untrusted_and_in_the_setup_group_at_the_hal()
 {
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
pub(super) async fn a_device_that_asked_for_an_address_is_found_by_the_scan_as_it_is() {
    let (engine, _mock) = scanning(vec![answering(29, 72, false, "printer")]).await;
    engine.observed(lease("02:00:00:00:00:1d", "office-printer")).await.unwrap();
    let before = engine.devices().unwrap();

    let job = engine.scan(root()).await.unwrap();
    let done = ended(&engine, &job.id).await;

    assert_eq!(engine.devices().unwrap(), before);
    assert_eq!(done.status.result.unwrap().devices, vec![before[0].id.clone()]);
}

#[tokio::test]
pub(super) async fn a_scan_started_while_one_runs_is_that_one() {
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
pub(super) async fn clients_hear_the_job_as_it_starts_goes_on_and_ends_and_each_find_as_it_is_found() {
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
pub(super) async fn a_scan_is_refused_before_any_hal_has_told_the_time() {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

    let Err(Error::Refused(refusal)) = engine.scan(root()).await else { panic!("refused") };

    assert_eq!(refusal.code(), "no_hal");
}
