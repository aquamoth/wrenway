//! The engine's tests, one file for each part of what it does, and what they share: an engine on a
//! store in memory, connected to the mock HAL, and how they make leases, patches and areas.

use super::*;

mod activate;
mod addresses;
mod adoption;
mod anomalies;
mod approval;
mod changesets;
mod check;
mod community;
mod devices;
mod dhcp_servers;
mod door;
mod factory;
mod following;
mod forget;
mod group_subnets;
mod groups;
mod handover;
mod heard;
mod heard_on_ports;
mod infrastructure;
mod internet_port;
mod kept_password;
mod lan;
mod logging;
mod merge;
mod mobile;
mod moves;
mod pauses;
mod plugins;
mod promote;
mod radius;
mod recovery;
mod reserved_addresses;
mod schedules;
mod wan;
mod wifi;
mod window;
mod wiring;

// Each part's helpers, for every other part. `summaries` is the History's, not the confirm window's.
use activate::summaries;
use {
    activate::*, changesets::*, devices::*, groups::*, heard::*, infrastructure::*, lan::*, moves::*, pauses::*,
    promote::*, radius::*, schedules::*, wan::*, window::*, wiring::*,
};

use wrenway_hal::{
    AccessGroup, ClockReading, Dhcp, DhcpGroup, GroupRateLimit, InternetOff, InternetOffGroup, Lease, Presence,
    RateLimits, Reachability, Time, Upstream, UpstreamLease,
    mock::{Call, MockHal},
};

use crate::{
    refusal::RefusalKind,
    resources::{Access, Difference, PreviewStatus, RevisionId, RevisionStatus, Via, WanLease},
    state::{DeviceSpec, GroupId, Step},
    store::SqliteStore,
};

/// The box's ports, as a HAL names them when it connects.
pub(super) const BOX: &[u32] = &[1, 2, 3, 4];

/// Every switch and access point found, as clients see them: the infrastructure, but the appliance
/// and the inferred switches.
pub(super) fn found_items(engine: &Engine) -> Vec<Infrastructure> {
    engine.infrastructure().unwrap().into_iter().filter(|i| i.status.check.is_some()).collect()
}

pub(super) async fn connected_engine() -> (Arc<Engine>, Arc<MockHal>) {
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    let mock = MockHal::new();
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    (engine, mock)
}

pub(super) fn lease(mac: &str, hostname: &str) -> Observation {
    Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: "192.0.2.10".into(),
        hostname: Some(hostname.into()),
        granted: None,
        asked_again: false,
        client: None,
    })
}

pub(super) fn rename(name: &str) -> DeviceSpecPatch {
    DeviceSpecPatch { name: Some(name.into()), ..Default::default() }
}

/// The built-in groups that route, each with these hardware addresses in it, as the HAL gets
/// them: Home reaches every group, the management, the internet and the Infrastructure network; Visitors
/// and Untrusted only the internet; then the Infrastructure network, empty, with the internet.
pub(super) fn routed(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
    let group = |id: &str, devices: &[&str], reaches: &[&str], management| AccessGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
        reaches: reaches.iter().map(|r| r.to_string()).collect(),
        internet: true,
        management,
        captive: false,
        sites: false,
    };
    vec![
        group("home", home, &["home", "untrusted", "visitors", "infrastructure"], true),
        group("visitors", visitors, &[], false),
        group("untrusted", untrusted, &[], false),
        group("infrastructure", &[], &[], false),
    ]
}

/// The reachability area before Activate, with nobody driving setup: these addresses in the
/// setup group, which is captive, reaches the management and nothing else, and is the default
/// group; nobody routed and nobody black-holed.
pub(super) fn in_setup(setup: &[&str]) -> Reachability {
    let mut groups = routed(&[], &[], &[]);
    groups.push(AccessGroup {
        id: "setup".into(),
        devices: setup.iter().map(|d| d.to_string()).collect(),
        reaches: vec![],
        internet: false,
        management: true,
        captive: true,
        sites: false,
    });
    Reachability {
        groups,
        default_group: "setup".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    }
}

/// The reachability area from Activate on: these groups (see [`routed`]), these addresses
/// black-holed, nobody paused, and Untrusted the default group.
pub(super) fn activated_area(groups: Vec<AccessGroup>, black_hole: &[&str]) -> Reachability {
    Reachability {
        groups,
        default_group: "untrusted".into(),
        black_hole: black_hole.iter().map(|a| a.to_string()).collect(),
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    }
}

/// The DHCP area's lease times, as the core hands them: 2 minutes on the LAN subnet, 4 on a group
/// subnet.
pub(super) fn leasing() -> Dhcp {
    Dhcp { lan_lease_seconds: Some(120), group_lease_seconds: Some(240), ..Dhcp::default() }
}

/// The DHCP area from Activate on, on the mock's box, with the WAN on port 1: these
/// hardware addresses served from Home's, Visitors' and Untrusted's subnets, nobody from the Black
/// hole's or the Infrastructure network's, and newcomers from Untrusted's (#206); every other DHCP
/// server blocked (#312).
pub(super) fn served_from(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Dhcp {
    let group = |id: &str, devices: &[&str]| DhcpGroup {
        id: id.into(),
        devices: devices.iter().map(|d| d.to_string()).collect(),
    };
    Dhcp {
        ports: vec![2, 3, 4],
        groups: vec![
            group("home", home),
            group("visitors", visitors),
            group("untrusted", untrusted),
            group("black_hole", &[]),
            group("infrastructure", &[]),
        ],
        newcomers: Some("untrusted".into()),
        block_other_servers: true,
        ..leasing()
    }
}

#[tokio::test]
pub(super) async fn a_hal_that_connects_is_asked_whom_it_heard_then_handed_every_area() {
    let (engine, first) = connected_engine().await;
    // Before Activate, no port is served until the HAL has listened on it, and nobody is served from
    // a group subnet: only the trusted switches and access points from the Infrastructure network's.
    // The HAL listens for another DHCP server on each VLAN the appliance uses (#319).
    let no_port = Dhcp {
        groups: vec![DhcpGroup { id: "infrastructure".into(), devices: vec![] }],
        listen_vlans: vec![10, 20, 30, 40, 99],
        ..leasing()
    };
    let networks = first.networks().expect("the HAL was handed the networks");
    assert_eq!(
        first.calls(),
        vec![
            Call::HeardNow,
            Call::Now,
            Call::ApplyAlarm(Alarm::default()),
            Call::ApplyNetworks(networks.clone()),
            Call::ApplyNameFilters(Default::default()),
            Call::ApplyReachability(in_setup(&[])),
            Call::ApplyRateLimits(throttled(&[])),
            Call::ApplyInternetOff(InternetOff::default()),
            Call::ApplyRadius(in_setup_radius(&engine)),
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
            Call::HeardNow,
            Call::Now,
            Call::ApplyAlarm(Alarm::default()),
            Call::ApplyNetworks(networks.clone()),
            Call::ApplyNameFilters(Default::default()),
            Call::ApplyReachability(in_setup(&["02:00:00:00:00:01"])),
            Call::ApplyRateLimits(throttled(&[])),
            Call::ApplyInternetOff(InternetOff::default()),
            Call::ApplyRadius(in_setup_radius(&engine)),
            Call::ApplyDhcp(no_port),
        ]
    );
}

#[tokio::test]
pub(super) async fn a_new_device_lands_in_home_before_activate_first_seen_by_the_hals_clock() {
    let (engine, mock) = connected_engine().await;
    let hal_time: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
    mock.set_time(hal_time);

    mock.clear_calls();
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    let devices = engine.devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].spec.name, "tablet");
    assert_eq!(devices[0].spec.group, GroupId::home(), "found during setup");
    assert_eq!(devices[0].status.first_seen, hal_time);
    assert_eq!(devices[0].status.last_seen, hal_time);
    assert_eq!(mock.calls()[0], Call::Now, "the core asked the HAL for the time");
}

#[tokio::test]
pub(super) async fn a_device_is_found_at_its_leased_address_also_written_as_ipv4_mapped_ipv6() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let tablet = Some(engine.devices().unwrap()[0].id.clone());

    assert_eq!(engine.device_at("192.0.2.10".parse().unwrap()).unwrap(), tablet);
    // As an IPv4 caller of a listener on IPv6 shows.
    assert_eq!(engine.device_at("::ffff:192.0.2.10".parse().unwrap()).unwrap(), tablet);
    assert_eq!(engine.device_at("::ffff:192.0.2.11".parse().unwrap()).unwrap(), None);
}

#[tokio::test]
pub(super) async fn before_activate_a_new_device_is_in_the_setup_group_at_the_hal() {
    let (engine, mock) = connected_engine().await;

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:01"])));
}

#[tokio::test]
pub(super) async fn a_new_device_is_announced_to_live_subscribers() {
    let (engine, _mock) = connected_engine().await;
    let mut live = engine.subscribe();

    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
    assert_eq!(device, engine.devices().unwrap()[0]);
}

#[tokio::test]
pub(super) async fn a_device_seen_again_is_announced_but_the_hal_is_handed_nothing_new() {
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
pub(super) async fn a_new_device_is_announced_even_when_the_hal_fails_to_take_the_area() {
    let (engine, mock) = connected_engine().await;
    mock.set_failing(true);
    let mut live = engine.subscribe();

    let result = engine.observed(lease("02:00:00:00:00:01", "tablet")).await;

    assert!(matches!(result, Err(Error::Hal(HalError::Failed(_)))), "{result:?}");
    let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
    assert_eq!(device.spec.name, "tablet");
}

#[tokio::test]
pub(super) async fn a_device_renamed_to_the_name_it_shows_keeps_it_when_its_hostname_changes() {
    let (engine, _mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();

    engine.update_device(&id, &rename("tablet"), None, None).await.unwrap();
    engine.observed(lease("02:00:00:00:00:01", "android-7f3a")).await.unwrap();

    assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
}

#[tokio::test]
pub(super) async fn a_renamed_device_keeps_its_new_name_and_it_is_announced() {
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
pub(super) async fn a_rename_changes_nothing_at_the_hal() {
    let (engine, mock) = connected_engine().await;
    engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
    let id = engine.devices().unwrap()[0].id.clone();
    mock.clear_calls();

    engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();

    assert_eq!(mock.calls(), vec![]);
}

#[tokio::test]
pub(super) async fn a_rename_is_saved_while_no_hal_is_connected_and_handed_over_when_one_connects() {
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
pub(super) async fn renaming_a_device_that_does_not_exist_is_refused() {
    let (engine, _mock) = connected_engine().await;

    let err = engine.update_device(&DeviceId("7".into()), &rename("Kitchen tablet"), None, None).await.unwrap_err();

    let Error::Refused(refusal) = err else { panic!("{err:?}") };
    assert_eq!(refusal.kind, RefusalKind::NotFound);
    assert_eq!(refusal.code(), "no_such_device");
}

#[tokio::test]
pub(super) async fn an_empty_name_is_refused_and_nothing_changes() {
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

/// The configuration file `file`, as a restore takes it, from whichever box.
pub(super) fn brought(file: std::fs::File) -> Brought {
    Brought { file, file_password: None, another_box: true, settings_only: false }
}
