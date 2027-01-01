//! The Varlink socket between the core and a HAL program: the core's side ([`VarlinkHal`]) against
//! a HAL served on a real socket ([`MockHal::serve`]). The mock HAL stands in for the HAL program.
//!
//! The contract is checked on the transport that is the default where the tests run (a Unix socket
//! on Unix, loopback TCP on Windows), and the transports themselves at the end.

use std::{sync::Arc, time::Duration};

use futures_util::StreamExt;
use wrenway_hal::{
    AccessGroup, Alarm, CONTRACT_VERSION, ClockReading, DeviceCounters, Dhcp, DhcpGroup, DhcpReservation, Disk, Drift,
    FactoryAnswer, FileRefusal, Firmware, GroupNetwork, GroupRateLimit, Hal, HalError, Heard, HeardAddress,
    InstallPhase, InternetOff, InternetOffGroup, Lease, NameFilter, NameFilters, NameInstead, Networks, Observation,
    OtherSlot, OtherState, PluginActivity, PluginOnDisk, PluginRefusal, PluginRun, PluginState, PluginStates, Plugins,
    PortSpeed, Presence, Radius, RadiusDevice, RadiusRequest, RateLimits, Reachability, Relay, ServerCounters,
    SpeedPhase, SpeedProgress, Time, UpgradeFile, UpgradeProgress, Upstream, UpstreamLease,
    mock::{self, Call, MockHal},
    varlink::{Endpoint, VarlinkHal},
};

/// How the core and the HAL reach each other.
#[derive(Debug, Clone, Copy)]
enum Transport {
    Unix,
    Tcp,
}

impl Transport {
    /// The default where the tests run, as it is the core's and the hardware simulator's.
    const DEFAULT: Transport = if cfg!(unix) { Transport::Unix } else { Transport::Tcp };
}

/// `mock` served on a socket: a Unix socket in a fresh directory, or a free port on the loopback.
struct Served {
    _dir: tempfile::TempDir,
    endpoint: Endpoint,
    server: mock::Served,
}

impl Served {
    fn start(mock: Arc<MockHal>) -> Self {
        Self::start_on(mock, Transport::DEFAULT)
    }

    fn start_on(mock: Arc<MockHal>, transport: Transport) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = match transport {
            Transport::Unix => Endpoint::Unix(dir.path().join("hal.sock")),
            Transport::Tcp => Endpoint::loopback(0),
        };
        Self::start_at(mock, endpoint, dir)
    }

    fn start_at(mock: Arc<MockHal>, endpoint: Endpoint, dir: tempfile::TempDir) -> Self {
        let server = mock.serve(endpoint).unwrap();
        Served { _dir: dir, endpoint: server.endpoint().clone(), server }
    }

    fn client(&self) -> VarlinkHal {
        VarlinkHal::new(self.endpoint.clone())
    }

    fn stop(&mut self) {
        self.server.stop();
    }
}

fn lease(mac: &str, hostname: Option<&str>) -> Observation {
    Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: "192.0.2.10".into(),
        hostname: hostname.map(Into::into),
        granted: None,
        asked_again: false,
        client: None,
    })
}

/// `lease`, as the DHCP server granted it just now.
fn granted(mac: &str, hostname: Option<&str>) -> Observation {
    let mut observation = lease(mac, hostname);
    observation.lease.as_mut().unwrap().granted = Some(Time("2030-01-01T00:00:00Z".parse().unwrap()));
    observation
}

async fn eventually<F: Fn() -> bool>(what: &str, f: F) {
    for _ in 0..200 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn the_handshake_tells_the_contract_version_the_product_and_the_box() {
    let mock = MockHal::new();
    mock.set_box_id("fedcba9876543210fedcba9876543210");
    mock.set_model("Example Corp Example Box");
    let served = Served::start(mock);

    let handshake = served.client().handshake().await.unwrap();

    assert_eq!(handshake.contract_version, CONTRACT_VERSION);
    assert_eq!(handshake.product, "mock HAL");
    assert_eq!(handshake.box_id, "fedcba9876543210fedcba9876543210");
    assert_eq!(handshake.model, "Example Corp Example Box");
}

#[tokio::test]
async fn a_hal_of_another_contract_version_says_so_in_the_handshake() {
    let mock = MockHal::new();
    mock.set_contract_version(CONTRACT_VERSION + 1);
    let served = Served::start(mock);

    let handshake = served.client().handshake().await.unwrap();

    assert_eq!(handshake.contract_version, CONTRACT_VERSION + 1);
}

#[tokio::test]
async fn the_handshake_says_whether_the_box_runs_live() {
    let mock = MockHal::new();
    let installed = Served::start(mock.clone()).client().handshake().await.unwrap();
    mock.set_live(true);

    let live = Served::start(mock).client().handshake().await.unwrap();

    assert!(!installed.live);
    assert!(live.live);
}

#[tokio::test]
async fn the_handshake_says_whether_the_box_runs_plugins() {
    let mock = MockHal::new();
    let most = Served::start(mock.clone()).client().handshake().await.unwrap();
    mock.set_plugins(false);

    let small = Served::start(mock).client().handshake().await.unwrap();

    assert!(most.plugins);
    assert!(!small.plugins);
}

#[test]
fn the_handshake_of_a_hal_from_before_live_still_reads_so_it_can_be_refused_by_its_version() {
    let older = serde_json::json!({ "contract_version": 12, "product": "an older HAL", "ports": [1, 2] });

    let handshake: wrenway_hal::Handshake = serde_json::from_value(older).unwrap();

    assert_eq!(handshake.contract_version, 12);
    assert!(!handshake.live);
}

#[tokio::test]
async fn the_clock_is_the_hals_and_tells_the_moment_and_how_long_ago_the_box_booted() {
    let mock = MockHal::new();
    let then: jiff::Timestamp = "2031-02-03T04:05:06Z".parse().unwrap();
    mock.set_time(then);
    mock.set_since_boot(jiff::SignedDuration::from_millis(95_250));
    mock.set_boot("the second");
    let served = Served::start(mock);

    let reading = served.client().now().await.unwrap();

    assert_eq!(reading, ClockReading { now: Time(then), since_boot_ms: 95_250, boot: "the second".into() });
    assert_eq!(reading.since_boot(), jiff::SignedDuration::from_millis(95_250));
}

#[tokio::test]
async fn the_hal_gets_the_whole_internet_off_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = InternetOff {
        groups: vec![
            InternetOffGroup { id: "home".into(), until: Some(Time("2030-01-08T12:00:00Z".parse().unwrap())) },
            InternetOffGroup { id: "visitors".into(), until: None },
        ],
    };

    served.client().apply_internet_off(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyInternetOff(desired.clone())]);
    assert_eq!(mock.internet_off(), Some(desired));
}

#[tokio::test]
async fn the_hal_gets_the_whole_name_filters_area_with_a_list_of_a_million_names() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let names: Vec<String> = (0..1_000_000).map(|n| format!("site-{n:07}.example.com")).collect();
    let desired = NameFilters {
        filters: vec![NameFilter {
            groups: vec!["kids".into()],
            refused: names.join("\n"),
            allowed: vec!["ok.example.com".into()],
            instead: vec![NameInstead { names: vec!["example.org".into()], by: "safe.example.org".into() }],
            unreachable: vec!["192.0.2.53".into()],
        }],
    };

    served.client().apply_name_filters(desired.clone()).await.unwrap();

    assert!(mock.name_filters() == Some(desired), "it comes as it was sent");
}

#[tokio::test]
async fn the_hal_gets_the_alarm_that_wakes_the_core() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let at = Alarm { wake_at: Some(Time("2030-01-07T21:00:00Z".parse().unwrap())) };

    served.client().apply_alarm(at.clone()).await.unwrap();
    served.client().apply_alarm(Alarm { wake_at: None }).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyAlarm(at), Call::ApplyAlarm(Alarm { wake_at: None })]);
    assert_eq!(mock.alarm(), Some(Alarm { wake_at: None }));
}

#[tokio::test]
async fn a_clock_that_jumps_says_so_on_the_observation_stream_and_only_to_those_listening_then() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let mut stream = served.client().observe().await.unwrap();
    eventually("the stream to be observed", || mock.observers() == 1).await;

    let then: jiff::Timestamp = "2030-03-31T00:59:59Z".parse().unwrap();
    mock.jump_to(then);

    let reading = ClockReading::new(then, jiff::SignedDuration::from_hours(1)).in_boot("the first");
    assert_eq!(stream.next().await, Some(Observation::clock(reading.clone())));
    assert_eq!(served.client().now().await.unwrap(), reading, "the clock stays where it jumped to");
    // A reading is about its moment: a core that starts observing later doesn't hear it.
    let mut later = served.client().observe().await.unwrap();
    mock.report(lease("02:00:00:00:00:01", None));
    assert_eq!(later.next().await, Some(lease("02:00:00:00:00:01", None)));
}

#[tokio::test]
async fn the_mock_records_every_call_that_reaches_it() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();

    client.handshake().await.unwrap();
    client.now().await.unwrap();
    client.apply_reachability(Reachability::default()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::Handshake, Call::Now, Call::ApplyReachability(Reachability::default())]);
}

#[tokio::test]
async fn the_hal_gets_the_whole_reachability_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = Reachability {
        groups: vec![
            AccessGroup {
                id: "home".into(),
                devices: vec!["02:00:00:00:00:02".into(), "02:00:00:00:00:03".into()],
                reaches: vec!["home".into()],
                internet: true,
                management: true,
                captive: false,
                sites: false,
            },
            AccessGroup {
                id: "setup".into(),
                devices: vec!["02:00:00:00:00:04".into()],
                reaches: vec![],
                internet: false,
                management: true,
                captive: true,
                sites: false,
            },
        ],
        default_group: "setup".into(),
        black_hole: vec!["02:00:00:00:00:01".into()],
        black_hole_ports: vec![],
        paused: vec!["02:00:00:00:00:02".into()],
        ..Reachability::default()
    };

    served.client().apply_reachability(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyReachability(desired)]);
}

#[tokio::test]
async fn the_observation_stream_starts_with_what_the_hal_knows_then_follows_it() {
    let mock = MockHal::new();
    mock.report(granted("02:00:00:00:00:01", Some("tablet")));
    let served = Served::start(mock.clone());

    let mut stream = served.client().observe().await.unwrap();
    assert_eq!(stream.next().await, Some(lease("02:00:00:00:00:01", Some("tablet"))), "held, by now");

    // Wait until the mock has a live observer, then report something new.
    eventually("the stream to be observed", || mock.observers() == 1).await;
    mock.report(granted("02:00:00:00:00:02", None));
    assert_eq!(stream.next().await, Some(granted("02:00:00:00:00:02", None)), "granted just now");
}

#[tokio::test]
async fn the_observation_stream_ends_when_the_hal_goes_away() {
    let mut served = Served::start(MockHal::new());
    let mut stream = served.client().observe().await.unwrap();

    served.stop();

    let ended = tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
    assert_eq!(ended, Ok(None));
}

#[tokio::test]
async fn an_observation_stream_the_hal_ends_ends_the_cores_too_and_the_hal_serves_on() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let mut stream = served.client().observe().await.unwrap();
    eventually("the stream to be observed", || mock.observers() == 1).await;

    // As a HAL ends the stream of an observer that fell behind: the core must hear it end, so it
    // observes again, rather than wait on a stream that will never say anything more.
    mock.end_observations();

    let ended = tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
    assert_eq!(ended, Ok(None));
    let mut again = served.client().observe().await.unwrap();
    mock.report(lease("02:00:00:00:00:01", None));
    assert_eq!(again.next().await, Some(lease("02:00:00:00:00:01", None)));
}

#[tokio::test]
async fn no_hal_on_the_socket_is_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let client = VarlinkHal::new(nobody_on(Transport::DEFAULT, &dir).await);

    let err = client.handshake().await.unwrap_err();

    assert!(matches!(err, wrenway_hal::HalError::Unreachable(_)), "{err:?}");
}

#[tokio::test]
async fn the_hal_gets_the_whole_networks_area_the_wan_the_lan_the_group_subnets_and_the_trunks() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let home = GroupNetwork { id: "home".into(), address: "192.168.42.1".into(), prefix: 24, vlan: Some(10) };
    let desired = Networks {
        wan: Some(2),
        lan_address: "192.168.37.1".into(),
        lan_prefix: 24,
        groups: vec![home],
        trunks: vec![3],
        ..Networks::default()
    };

    served.client().apply_networks(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyNetworks(desired)]);
}

#[tokio::test]
async fn what_a_port_sees_upstream_crosses_the_socket_whole() {
    let leased = Observation::upstream(Upstream {
        port: 2,
        lease: Some(UpstreamLease {
            address: "198.51.100.102".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: Time("2030-01-01T10:00:00Z".parse().unwrap()),
            internet: true,
            reached_internet: Some(Time("2030-01-01T10:00:02.5Z".parse().unwrap())),
            server_hardware_address: None,
        }),
        listened: true,
    });
    let pulled = Observation::upstream(Upstream { port: 2, lease: None, listened: false });
    let mock = MockHal::new();
    mock.report(leased.clone());
    mock.report(pulled.clone());
    let served = Served::start(mock);

    let mut stream = served.client().observe().await.unwrap();

    assert_eq!(stream.next().await, Some(leased));
    assert_eq!(stream.next().await, Some(pulled));
}

#[tokio::test]
async fn a_device_coming_and_going_crosses_the_socket() {
    let presence = |online| {
        Observation::presence(match online {
            true => Presence::online("02:00:00:00:00:01", Some("192.0.2.10".into())),
            false => Presence::offline("02:00:00:00:00:01"),
        })
    };
    let mock = MockHal::new();
    mock.report(presence(true));
    mock.report(presence(false));
    let served = Served::start(mock);

    let mut stream = served.client().observe().await.unwrap();

    assert_eq!(stream.next().await, Some(presence(true)));
    assert_eq!(stream.next().await, Some(presence(false)));
}

#[tokio::test]
async fn what_the_hal_heard_crosses_the_socket_and_a_core_that_starts_observing_hears_the_latest_first() {
    let heard = |addresses: &[(&str, u32)]| {
        Observation::heard(Heard {
            addresses: addresses.iter().map(|(address, port)| HeardAddress::on_port(*address, *port)).collect(),
            ..Heard::default()
        })
    };
    let mock = MockHal::new();
    mock.report(heard(&[]));
    mock.report(heard(&[("02:00:00:00:00:01", 2)]));
    let served = Served::start(mock);

    let mut stream = served.client().observe().await.unwrap();

    assert_eq!(stream.next().await, Some(heard(&[])));
    assert_eq!(stream.next().await, Some(heard(&[("02:00:00:00:00:01", 2)])));
    assert_eq!(
        serde_json::to_value(heard(&[("02:00:00:00:00:01", 2)])).unwrap(),
        serde_json::json!({ "heard": { "addresses": [{ "hardware_address": "02:00:00:00:00:01", "port": 2 }] } }),
        "on the wire"
    );
}

#[tokio::test]
async fn a_device_heard_on_the_boxs_own_wifi_crosses_the_socket_with_no_port_and_the_boxs_own_address_with_it() {
    let heard = Observation::heard(Heard {
        addresses: vec![HeardAddress::on_port("02:00:00:00:00:01", 2), HeardAddress::on_wifi("02:00:00:00:00:05")],
        box_address: Some("02:00:00:00:00:fe".into()),
        ..Heard::default()
    });
    let mock = MockHal::new();
    mock.report(heard.clone());
    let served = Served::start(mock);

    let mut stream = served.client().observe().await.unwrap();

    assert_eq!(stream.next().await, Some(heard.clone()));
    assert_eq!(served.client().heard_now().await.unwrap(), heard.heard.clone().unwrap());
    assert_eq!(
        serde_json::to_value(heard).unwrap(),
        serde_json::json!({ "heard": { "addresses": [
            { "hardware_address": "02:00:00:00:00:01", "port": 2 },
            { "hardware_address": "02:00:00:00:00:05" },
        ], "box_address": "02:00:00:00:00:fe" } }),
        "on the wire"
    );
}

#[tokio::test]
async fn a_drop_from_the_boxs_wifi_crosses_the_socket_and_a_refusal_comes_back() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());

    served.client().drop_from_wifi("02:00:00:00:00:05".into()).await.unwrap();
    assert_eq!(mock.calls(), vec![Call::DropFromWifi("02:00:00:00:00:05".into())]);

    mock.set_failing(true);
    let refused = served.client().drop_from_wifi("02:00:00:00:00:05".into()).await;
    assert!(matches!(refused, Err(HalError::Failed(_))), "{refused:?}");
}

#[tokio::test]
async fn a_core_that_connects_asks_whom_the_hal_heard_so_far_across_the_socket_nobody_before_it_listens() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    assert_eq!(served.client().heard_now().await.unwrap(), Heard::default(), "nobody before it listens");

    let addresses = vec![HeardAddress::on_port("02:00:00:00:00:01", 2), HeardAddress::on_port("02:00:00:00:00:15", 3)];
    mock.report(Observation::heard(Heard { addresses: addresses[..1].to_vec(), ..Heard::default() }));
    mock.report(Observation::heard(Heard { addresses: addresses.clone(), ..Heard::default() }));

    assert_eq!(
        served.client().heard_now().await.unwrap(),
        Heard { addresses, ..Heard::default() },
        "the latest report"
    );
}

#[tokio::test]
async fn a_ports_speed_crosses_the_socket() {
    let speed =
        PortSpeed { port: 3, speed_mbps: Some(100), advertised_mbps: vec![1000, 100, 10], partner_mbps: vec![100] };
    let mock = MockHal::new();
    mock.report(Observation::port_speed(speed.clone()));
    let served = Served::start(mock);

    let mut stream = served.client().observe().await.unwrap();

    assert_eq!(stream.next().await, Some(Observation::port_speed(speed.clone())));
    assert_eq!(
        serde_json::to_value(Observation::port_speed(PortSpeed { port: 1, ..PortSpeed::default() })).unwrap(),
        serde_json::json!({ "port_speed": { "port": 1, "advertised_mbps": [], "partner_mbps": [] } }),
        "on the wire, a port with no link"
    );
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
async fn drift_the_hal_found_crosses_the_socket_and_only_to_those_listening_then() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let mut stream = served.client().observe().await.unwrap();
    eventually("the stream to be observed", || mock.observers() == 1).await;

    mock.report(drift("reachability", true));
    mock.report(drift("standing", false));

    assert_eq!(stream.next().await, Some(drift("reachability", true)));
    assert_eq!(stream.next().await, Some(drift("standing", false)));
    // Drift is about its moment: a core that starts observing later doesn't hear it.
    let mut later = served.client().observe().await.unwrap();
    mock.report(lease("02:00:00:00:00:01", None));
    assert_eq!(later.next().await, Some(lease("02:00:00:00:00:01", None)));
}

#[test]
fn drift_reads_as_its_kind_on_the_wire() {
    assert_eq!(
        serde_json::to_value(drift("dhcp", false)).unwrap(),
        serde_json::json!({
            "drift": {
                "area": "dhcp",
                "detail": "a rule was added to the inet table by nft (pid 4242)",
                "seen": "2030-01-01T10:00:00Z",
                "repaired": false,
            }
        })
    );
}

#[tokio::test]
async fn the_handshake_names_the_ports_of_the_box() {
    let mock = MockHal::new();
    mock.set_ports(vec![1, 2]);
    let served = Served::start(mock);

    assert_eq!(served.client().handshake().await.unwrap().ports, vec![1, 2]);
}

#[tokio::test]
async fn the_hal_gets_the_whole_dhcp_area_its_ports_each_groups_devices_and_whether_other_servers_are_blocked() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let home = DhcpGroup { id: "home".into(), devices: vec!["02:00:00:00:00:01".into()] };
    let desired = Dhcp {
        ports: vec![1, 4],
        groups: vec![home],
        lan_lease_seconds: Some(120),
        group_lease_seconds: Some(600),
        newcomers: Some("untrusted".into()),
        block_other_servers: true,
        hold_addresses: vec![],
        quiet_untagged: false,
        listen_vlans: vec![10, 99],
        quiet_everywhere: true,
        reserved: vec![
            DhcpReservation { hardware_address: Some("02:00:00:00:00:01".into()), ip_address: "192.168.42.20".into() },
            DhcpReservation { hardware_address: None, ip_address: "192.168.42.21".into() },
        ],
    };

    served.client().apply_dhcp(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyDhcp(desired)]);
}

#[tokio::test]
async fn the_hal_is_asked_to_bounce_a_port() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());

    served.client().bounce_port(3).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::BouncePort(3)]);
}

#[tokio::test]
async fn the_hal_gets_the_whole_rate_limits_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: vec!["02:00:00:00:00:01".into()],
            download_kbps: None,
            upload_kbps: Some(500),
        }],
    };

    served.client().apply_rate_limits(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyRateLimits(desired.clone())]);
    assert_eq!(mock.rate_limits(), Some(desired));
}

/// An endpoint nothing listens on: a socket file that isn't there, or a port that was free a moment
/// ago.
async fn nobody_on(transport: Transport, dir: &tempfile::TempDir) -> Endpoint {
    match transport {
        Transport::Unix => Endpoint::Unix(dir.path().join("nobody.sock")),
        Transport::Tcp => {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            Endpoint::Tcp(listener.local_addr().unwrap())
        }
    }
}

// The transports themselves: the same contract and handshake over each, whichever is the default.

#[tokio::test]
async fn the_handshake_and_a_call_cross_either_transport() {
    let transports: &[Transport] = if cfg!(unix) { &[Transport::Unix, Transport::Tcp] } else { &[Transport::Tcp] };
    for &transport in transports {
        let mock = MockHal::new();
        mock.set_ports(vec![1, 2, 3, 4]);
        let served = Served::start_on(mock.clone(), transport);
        let client = served.client();

        let handshake = client.handshake().await.unwrap();
        client.apply_networks(Networks { wan: Some(2), ..Networks::default() }).await.unwrap();

        assert_eq!(handshake.contract_version, CONTRACT_VERSION, "{transport:?}");
        assert_eq!(handshake.ports, vec![1, 2, 3, 4], "{transport:?}");
        assert_eq!(
            mock.calls(),
            vec![Call::Handshake, Call::ApplyNetworks(Networks { wan: Some(2), ..Networks::default() })],
            "{transport:?}"
        );
    }
}

#[tokio::test]
async fn the_observation_stream_crosses_loopback_tcp_and_ends_when_the_hal_goes_away() {
    let mock = MockHal::new();
    mock.report(lease("02:00:00:00:00:01", Some("tablet")));
    let mut served = Served::start_on(mock.clone(), Transport::Tcp);

    let mut stream = served.client().observe().await.unwrap();
    assert_eq!(stream.next().await, Some(lease("02:00:00:00:00:01", Some("tablet"))));
    eventually("the stream to be observed", || mock.observers() == 1).await;
    mock.report(lease("02:00:00:00:00:02", None));
    assert_eq!(stream.next().await, Some(lease("02:00:00:00:00:02", None)));

    served.stop();
    let ended = tokio::time::timeout(Duration::from_secs(5), stream.next()).await;
    assert_eq!(ended, Ok(None));
}

#[tokio::test]
async fn no_hal_on_a_loopback_port_is_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let client = VarlinkHal::new(nobody_on(Transport::Tcp, &dir).await);

    let err = client.handshake().await.unwrap_err();

    assert!(matches!(err, wrenway_hal::HalError::Unreachable(_)), "{err:?}");
}

#[tokio::test]
async fn a_hal_that_comes_back_on_the_same_port_is_reached_again() {
    let mut first = Served::start_on(MockHal::new(), Transport::Tcp);
    let client = first.client();
    client.handshake().await.unwrap();
    first.stop();
    assert!(matches!(client.now().await, Err(wrenway_hal::HalError::Unreachable(_))));

    let second = MockHal::new();
    let _served = Served::start_at(second.clone(), first.endpoint.clone(), tempfile::tempdir().unwrap());

    client.handshake().await.unwrap();
    assert_eq!(second.calls(), vec![Call::Handshake]);
}

// A HAL that doesn't answer: each call has a time limit, the connection included.

/// A HAL that never answers, as one systemd is still starting: its socket listens and takes
/// connections into its backlog, and nothing reads them.
fn stalled_on(transport: Transport, dir: &tempfile::TempDir) -> (Endpoint, Box<dyn std::any::Any>) {
    match transport {
        #[cfg(unix)]
        Transport::Unix => {
            let path = dir.path().join("stalled.sock");
            let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
            (Endpoint::Unix(path), Box::new(listener))
        }
        #[cfg(not(unix))]
        Transport::Unix => unreachable!("no Unix sockets here"),
        Transport::Tcp => {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            (Endpoint::Tcp(listener.local_addr().unwrap()), Box::new(listener))
        }
    }
}

#[tokio::test]
async fn a_call_the_hal_doesnt_answer_in_time_fails_and_says_so() {
    let transports: &[Transport] = if cfg!(unix) { &[Transport::Unix, Transport::Tcp] } else { &[Transport::Tcp] };
    for &transport in transports {
        let dir = tempfile::tempdir().unwrap();
        let (endpoint, _stalled) = stalled_on(transport, &dir);
        let client = VarlinkHal::new(endpoint).with_time_limit(Duration::from_millis(200));

        let started = std::time::Instant::now();
        let err = client.handshake().await.unwrap_err();

        assert!(started.elapsed() >= Duration::from_millis(200), "{transport:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "{transport:?}");
        let wrenway_hal::HalError::Unreachable(message) = err else { panic!("{transport:?}: {err:?}") };
        assert!(message.contains("org.wrenway.hal.Contract.Handshake"), "{transport:?}: {message}");
        assert!(message.contains("no answer within 200ms"), "{transport:?}: {message}");
    }
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn each_call_has_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let (endpoint, _stalled) = stalled_on(Transport::Unix, &dir);
    let client = VarlinkHal::new(endpoint);

    let started = tokio::time::Instant::now();
    let err = client.now().await.unwrap_err();

    assert_eq!(started.elapsed(), Duration::from_secs(10));
    assert!(err.to_string().contains("no answer within 10s"), "{err}");
}

#[tokio::test]
async fn a_call_after_one_that_ran_out_of_time_gets_its_own_answer() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();
    client.handshake().await.unwrap();

    // A call dropped after the HAL got it and before its answer is read, as one that ran out of
    // time is. Its first poll sends it; should the answer already be there to read, try again.
    let apply = Call::ApplyNetworks(Networks { wan: Some(2), ..Networks::default() });
    let mut dropped_unanswered = false;
    for _ in 0..10 {
        mock.clear_calls();
        let mut call = std::pin::pin!(client.apply_networks(Networks { wan: Some(2), ..Networks::default() }));
        if futures_util::poll!(call.as_mut()).is_pending() {
            eventually("the HAL to answer the call", || mock.calls().contains(&apply)).await;
            dropped_unanswered = true;
            break;
        }
    }
    assert!(dropped_unanswered);

    assert_eq!(client.now().await.unwrap(), mock.now().await.unwrap());
}

// A socket systemd hands over (socket activation): systemd binds the file before the HAL starts,
// keeps it while the HAL restarts, and the core's calls wait in its backlog meanwhile.

#[cfg(unix)]
#[tokio::test]
async fn a_hal_answers_on_a_socket_systemd_handed_over_and_leaves_its_file_when_it_stops() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hal.sock");
    // What systemd does for `ListenStream=`: bind and listen, then hand the listener over.
    let systemds = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let mut served = MockHal::new().serve_handed_over(systemds).unwrap();

    let handshake = VarlinkHal::new(Endpoint::Unix(path.clone())).handshake().await.unwrap();
    served.stop();

    assert_eq!(handshake.contract_version, CONTRACT_VERSION);
    assert_eq!(served.endpoint(), &Endpoint::Unix(path.clone()));
    assert!(path.exists(), "the socket file is systemd's, so it stays");
}

#[tokio::test]
async fn a_call_the_hal_panics_on_fails_and_the_hal_goes_on_serving() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();
    let mut stream = client.observe().await.unwrap();
    mock.set_panicking(true);

    let panicked = client.apply_networks(Networks::default()).await;
    mock.set_panicking(false);
    mock.report(lease("02:00:00:00:00:01", None));

    assert!(matches!(panicked, Err(HalError::Failed(_))), "{panicked:?}");
    assert_eq!(client.handshake().await.unwrap().contract_version, CONTRACT_VERSION);
    assert_eq!(stream.next().await, Some(lease("02:00:00:00:00:01", None)));
}

#[tokio::test]
async fn the_hal_gets_the_factory_reset_the_power_off_and_the_reboot() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();

    client.factory_reset().await.unwrap();
    client.power_off().await.unwrap();
    client.reboot().await.unwrap();

    assert_eq!(mock.calls(), vec![Call::FactoryReset, Call::PowerOff, Call::Reboot]);
}

#[tokio::test]
async fn a_hal_that_cant_power_off_says_so() {
    let mock = MockHal::new();
    mock.set_failing(true);
    let served = Served::start(mock.clone());

    let refused = served.client().power_off().await;

    assert!(matches!(&refused, Err(HalError::Failed(m)) if m.contains("org.wrenway.hal.System")), "{refused:?}");
}

fn disk(id: &str, boot: bool) -> Disk {
    Disk {
        id: id.into(),
        model: "Example NVMe".into(),
        size_bytes: 500_107_862_016,
        serial: "EX123".into(),
        transport: if boot { wrenway_hal::Transport::Usb } else { wrenway_hal::Transport::Nvme },
        bus_position: "pci-0000:01:00.0-nvme-1".into(),
        device_path: format!("/dev/{id}"),
        removable: false,
        upgradeable: false,
        has_partitions: true,
        boot,
    }
}

#[tokio::test]
async fn a_live_hal_lists_the_disks_of_the_box_and_an_installed_one_none() {
    let mock = MockHal::new();
    mock.set_disks(vec![disk("sda", true), disk("nvme0n1", false)]);
    let served = Served::start(mock.clone());
    let client = served.client();
    let installed = client.disks().await.unwrap();
    mock.set_live(true);

    let live = client.disks().await.unwrap();

    assert_eq!(installed, vec![]);
    assert_eq!(live, vec![disk("sda", true), disk("nvme0n1", false)], "every fact crosses the socket");
}

#[tokio::test]
async fn an_install_streams_its_phases_and_ends_as_the_box_restarts_once_the_media_are_out() {
    let mock = MockHal::new();
    mock.set_live(true);
    mock.set_disks(vec![disk("sda", true), disk("nvme0n1", false)]);
    let mut served = Served::start(mock.clone());

    let mut stream = served.client().install("nvme0n1", "/var/lib/wrenway/snapshot").await.unwrap();

    let mut phases = vec![];
    for _ in 0..4 {
        phases.push(stream.next().await.unwrap().unwrap());
    }
    assert_eq!(
        phases,
        [InstallPhase::Erasing, InstallPhase::Copying, InstallPhase::Finishing, InstallPhase::RemoveMedia]
    );
    assert_eq!(
        mock.calls().last(),
        Some(&Call::Install { disk: "nvme0n1".into(), carry: "/var/lib/wrenway/snapshot".into() })
    );
    let waiting = tokio::time::timeout(Duration::from_millis(200), stream.next()).await;
    assert!(waiting.is_err(), "it waits for the media to be pulled");
    // The media are pulled, and the box goes down: the HAL with it.
    mock.pull_media();
    served.stop();
    assert_eq!(stream.next().await, None, "the box restarts");
}

#[tokio::test]
async fn an_install_that_fails_ends_its_stream_with_the_error() {
    let mock = MockHal::new();
    mock.set_live(true);
    mock.set_disks(vec![disk("nvme0n1", false)]);
    mock.set_failing(true);
    let served = Served::start(mock.clone());

    let stream = served.client().install("nvme0n1", "/var/lib/wrenway/snapshot").await.unwrap();
    let items: Vec<_> = stream.collect().await;

    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0], Ok(InstallPhase::Erasing));
    assert!(matches!(&items[1], Err(HalError::Failed(m)) if m.contains("org.wrenway.hal.Install")), "{items:?}");
}

#[tokio::test]
async fn an_install_is_refused_unless_the_box_runs_live_and_onto_a_disk_that_cant_take_it() {
    let mock = MockHal::new();
    mock.set_disks(vec![disk("sda", true), disk("nvme0n1", false)]);
    let served = Served::start(mock.clone());
    let client = served.client();
    let first = |stream: futures_util::stream::BoxStream<'static, Result<InstallPhase, HalError>>| async move {
        let mut stream = stream;
        stream.next().await
    };

    let not_live = first(client.install("nvme0n1", "/carry").await.unwrap()).await;
    mock.set_live(true);
    let the_stick = first(client.install("sda", "/carry").await.unwrap()).await;

    assert!(matches!(&not_live, Some(Err(HalError::Failed(m))) if m.contains("not_live")), "{not_live:?}");
    assert!(matches!(&the_stick, Some(Err(HalError::Failed(m))) if m.contains("no_such_disk")), "{the_stick:?}");
}

/// A box with two slots, running `0.2.0` kept, `0.1.0` before it, and two files on a stick: one it
/// takes, one for another router.
fn two_slots() -> Firmware {
    Firmware {
        upgradeable: true,
        version: "0.2.0".into(),
        takes: "rpi5".into(),
        trial: false,
        other: Some(OtherSlot { version: "0.1.0".into(), state: OtherState::Previous }),
        files: vec![
            UpgradeFile {
                id: "1".into(),
                name: "wrenway-0.3.0-rpi5.img.zst".into(),
                version: "0.3.0".into(),
                refused: None,
            },
            UpgradeFile {
                id: "2".into(),
                name: "wrenway-0.3.0-x86-64.img.zst".into(),
                version: "0.3.0".into(),
                refused: Some(FileRefusal::AnotherPlatform),
            },
        ],
        withheld: vec!["0.1.5".into()],
    }
}

#[tokio::test]
async fn the_firmware_crosses_the_socket_whole() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();
    let none = client.firmware().await.unwrap();
    mock.set_firmware(two_slots());

    let firmware = client.firmware().await.unwrap();

    assert_eq!(none, Firmware::default(), "a box with no upgrades");
    assert_eq!(firmware, two_slots(), "every fact crosses the socket");
}

#[tokio::test]
async fn an_upgrade_streams_how_much_is_written_and_ends_as_the_box_restarts() {
    let mock = MockHal::new();
    mock.set_firmware(two_slots());
    let mut served = Served::start(mock.clone());

    let mut stream = served.client().upgrade("1").await.unwrap();

    let mut written = vec![];
    for _ in 0..2 {
        written.push(stream.next().await.unwrap().unwrap().percent);
    }
    assert_eq!(written, [10, 40]);
    assert_eq!(mock.calls().last(), Some(&Call::Upgrade { file: "1".into() }));
    let waiting = tokio::time::timeout(Duration::from_millis(200), stream.next()).await;
    assert!(waiting.is_err(), "it goes on writing");
    mock.finish_upgrade();
    assert_eq!(stream.next().await, Some(Ok(UpgradeProgress { percent: 100 })));
    // The box goes down into the new version: the HAL with it.
    served.stop();
    assert_eq!(stream.next().await, None, "the box restarts");
}

#[tokio::test]
async fn an_upgrade_that_fails_ends_its_stream_with_the_error() {
    let mock = MockHal::new();
    mock.set_firmware(two_slots());
    mock.set_failing(true);
    let served = Served::start(mock.clone());

    let items: Vec<_> = served.client().upgrade("1").await.unwrap().collect().await;

    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0], Ok(UpgradeProgress { percent: 10 }));
    assert!(matches!(&items[1], Err(HalError::Failed(m)) if m.contains("org.wrenway.hal.Install")), "{items:?}");
}

#[tokio::test]
async fn an_upgrade_is_refused_with_why_in_its_first_reply() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();
    let first = |stream: futures_util::stream::BoxStream<'static, Result<UpgradeProgress, HalError>>| async move {
        let mut stream = stream;
        stream.next().await
    };

    let not_upgradeable = first(client.upgrade("1").await.unwrap()).await;
    mock.set_firmware(two_slots());
    let another_router = first(client.upgrade("2").await.unwrap()).await;
    let no_such_file = first(client.upgrade("9").await.unwrap()).await;
    mock.set_firmware(Firmware { trial: true, ..two_slots() });
    let on_trial = first(client.upgrade("1").await.unwrap()).await;

    let says = |item: &Option<Result<UpgradeProgress, HalError>>, code: &str| matches!(item, Some(Err(HalError::Failed(m))) if m.contains(&format!("{code}:")));
    assert!(says(&not_upgradeable, "not_upgradeable"), "{not_upgradeable:?}");
    assert!(says(&another_router, "refused"), "{another_router:?}");
    assert!(says(&no_such_file, "no_such_file"), "{no_such_file:?}");
    assert!(says(&on_trial, "trial"), "{on_trial:?}");
}

#[tokio::test]
async fn going_back_answers_once_the_box_goes_down_and_is_refused_with_no_previous_version() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let client = served.client();

    let refused = client.go_back().await;
    mock.set_firmware(two_slots());
    let went = client.go_back().await;

    assert!(matches!(&refused, Err(HalError::Failed(m)) if m.contains("no_previous:")), "{refused:?}");
    assert_eq!(went, Ok(()));
    assert_eq!(mock.calls().iter().filter(|c| **c == Call::GoBack).count(), 2);
}

/// Calls `method` on `endpoint` with `parameters`, outside the contract, and gives its reply's
/// parameters.
async fn raw_call(endpoint: &Endpoint, method: &str, parameters: serde_json::Value) -> serde_json::Value {
    #[derive(Debug, serde::Serialize)]
    struct MethodCall<'a> {
        method: &'a str,
        parameters: serde_json::Value,
    }
    let mut conn = wrenway_hal::varlink::Connection::new(endpoint.connect().await.unwrap());
    conn.send_call(&zlink::Call::new(MethodCall { method, parameters })).await.unwrap();
    let reply = conn.receive_reply::<serde_json::Value, serde_json::Value>().await.unwrap();
    reply.unwrap_or_else(|e| panic!("{method} failed: {e}")).into_parameters().unwrap()
}

/// Every interface's description, as `varlinkctl introspect` reads it, is valid Varlink: zlink
/// generates them from the Rust types, and a doc comment in the wrong place or a type left out of
/// an interface's `types` makes one that `varlinkctl` can't read. zlink's own parser accepts both,
/// so the check is `varlinkctl validate-idl`, where systemd is installed.
#[tokio::test]
async fn every_interface_describes_itself_in_valid_varlink() {
    let varlinkctl = std::path::Path::new("/usr/bin/varlinkctl");
    if !varlinkctl.exists() {
        eprintln!("skipped: no varlinkctl here to validate the descriptions with");
        return;
    }
    let served = Served::start(MockHal::new());
    let info = raw_call(&served.endpoint, "org.varlink.service.GetInfo", serde_json::json!({})).await;
    let interfaces: Vec<String> = serde_json::from_value(info["interfaces"].clone()).unwrap();
    assert!(interfaces.contains(&"org.wrenway.hal.Install".to_string()), "{interfaces:?}");

    let mut invalid = Vec::new();
    // zlink's own service interface puts field comments where varlinkctl can't read them either; it
    // isn't ours to fix.
    for interface in interfaces.iter().filter(|i| *i != "org.varlink.service") {
        let parameters = serde_json::json!({ "interface": interface });
        let reply = raw_call(&served.endpoint, "org.varlink.service.GetInterfaceDescription", parameters).await;
        let description = reply["description"].as_str().unwrap().to_owned();
        let mut validate = std::process::Command::new(varlinkctl)
            .arg("validate-idl")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut validate.stdin.take().unwrap(), description.as_bytes()).unwrap();
        let output = validate.wait_with_output().unwrap();
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            invalid.push(format!("{interface}: {}\n{description}", said.trim()));
        }
    }
    assert!(invalid.is_empty(), "invalid descriptions:\n{}", invalid.join("\n\n"));
}

#[tokio::test]
async fn the_hal_gets_the_whole_radius_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = Radius {
        secret: "an-example-secret".into(),
        clients: vec!["192.0.2.2".into()],
        devices: vec![
            RadiusDevice { hardware_address: "02:00:00:00:00:01".into(), vlan: Some(20) },
            RadiusDevice { hardware_address: "02:00:00:00:00:21".into(), vlan: None },
        ],
        default_vlan: Some(30),
    };

    served.client().apply_radius(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyRadius(desired.clone())]);
    assert_eq!(mock.radius(), Some(desired));
}

#[tokio::test]
async fn the_hal_gets_the_whole_plugins_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let on_disk = PluginRun { id: "example".into(), version: "1.2.0".into(), file: None };
    let to_unpack = PluginRun {
        id: "another".into(),
        version: "2.0.0-rc.1".into(),
        file: Some("/var/cache/wrenway/another-2.0.0-rc.1-arm64.wrenway-plugin".into()),
    };
    let desired = Plugins { serial: 7, run: vec![on_disk, to_unpack], erase: vec!["removed".into()] };

    served.client().apply_plugins(desired.clone()).await.unwrap();
    mock.set_failing(true);
    let failed = served.client().apply_plugins(Plugins::default()).await;

    assert_eq!(mock.calls(), vec![Call::ApplyPlugins(desired), Call::ApplyPlugins(Plugins::default())]);
    assert_eq!(mock.plugins(), Some(Plugins::default()));
    assert!(matches!(&failed, Err(HalError::Failed(m)) if m.contains("org.wrenway.hal.Plugins")), "{failed:?}");
}

#[tokio::test]
async fn what_a_plugin_keeps_is_saved_and_restored_through_files_the_core_names() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());

    served.client().save_plugin_data("example", "/a/file").await.unwrap();
    served.client().restore_plugin_data("example", "/a/file").await.unwrap();
    mock.set_failing(true);
    let failed = served.client().save_plugin_data("example", "/a/file").await;

    let (id, file) = ("example".to_string(), "/a/file".to_string());
    let save = Call::SavePluginData { id: id.clone(), file: file.clone() };
    assert_eq!(mock.calls(), vec![save.clone(), Call::RestorePluginData { id, file }, save]);
    assert!(matches!(&failed, Err(HalError::Failed(m)) if m.contains("org.wrenway.hal.Plugins")), "{failed:?}");
}

#[tokio::test]
async fn what_each_plugin_is_doing_crosses_the_socket_and_a_core_that_connects_later_hears_it_too() {
    let setting = serde_json::json!({ "name": "greeting", "label": "Greeting", "kind": "text", "default": "Hello" });
    let updating = PluginState {
        id: "example".into(),
        on_disk: vec![PluginOnDisk {
            version: "1.1.0".into(),
            interface: 1,
            name: "Example".into(),
            summary: "Says hello.".into(),
            needs: serde_json::json!({ "memory": { "usual_mib": 20, "most_mib": 80 } }),
            settings: vec![setting],
        }],
        running: Some("1.1.0".into()),
        state: PluginActivity::Refused,
        reason: Some(PluginRefusal::NotSigned),
        endpoint: Some("unix:/run/wrenway-plugins/example.sock".into()),
        restarts: 2,
    };
    let erased = PluginState {
        id: "removed".into(),
        on_disk: vec![],
        running: None,
        state: PluginActivity::Erased,
        reason: None,
        endpoint: None,
        restarts: 0,
    };
    let states = PluginStates {
        serial: Some(7),
        plugins: vec![updating, erased],
        free_bytes: Some(400 * 1024 * 1024),
        memory_mib: Some(300),
        hardware: vec!["raspberry-pi".into()],
    };
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let mut stream = served.client().observe().await.unwrap();
    eventually("the stream to be observed", || mock.observers() == 1).await;

    mock.report(Observation::plugins(states.clone()));

    assert_eq!(stream.next().await, Some(Observation::plugins(states.clone())));
    let mut later = served.client().observe().await.unwrap();
    assert_eq!(later.next().await, Some(Observation::plugins(states)));
}

#[tokio::test]
async fn the_hal_is_asked_to_send_a_radius_disconnect_and_a_refusal_comes_back() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());

    served.client().radius_disconnect("192.0.2.2".into(), "02:00:00:00:00:01".into()).await.unwrap();
    mock.set_failing(true);
    let refused = served.client().radius_disconnect("192.0.2.3".into(), "02:00:00:00:00:02".into()).await;

    let disconnect = |client: &str, hardware_address: &str| Call::RadiusDisconnect {
        client: client.into(),
        hardware_address: hardware_address.into(),
    };
    assert_eq!(
        mock.calls(),
        vec![disconnect("192.0.2.2", "02:00:00:00:00:01"), disconnect("192.0.2.3", "02:00:00:00:00:02")]
    );
    assert!(matches!(refused, Err(HalError::Failed(_))), "{refused:?}");
}

#[tokio::test]
async fn a_radius_request_the_hal_answered_crosses_the_socket_and_only_to_those_listening_then() {
    let request = RadiusRequest {
        client: "192.0.2.2".into(),
        hardware_address: "02:00:00:00:00:01".into(),
        port: Some(3),
        port_id: Some("gi3".into()),
        seen: Time("2030-01-01T10:00:00Z".parse().unwrap()),
    };
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let mut stream = served.client().observe().await.unwrap();
    eventually("the stream to be observed", || mock.observers() == 1).await;

    mock.report(Observation::radius(request.clone()));

    assert_eq!(stream.next().await, Some(Observation::radius(request.clone())));
    // It is about its moment: a core that starts observing later doesn't hear it.
    let mut later = served.client().observe().await.unwrap();
    mock.report(lease("02:00:00:00:00:01", None));
    assert_eq!(later.next().await, Some(lease("02:00:00:00:00:01", None)));
}

#[tokio::test]
async fn the_devices_at_a_factory_address_cross_the_socket_and_a_relay_to_one_of_them_too() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let answers = vec![
        FactoryAnswer { hardware_address: "02:00:00:00:00:31".into(), port: Some(2) },
        FactoryAnswer { hardware_address: "02:00:00:00:00:41".into(), port: None },
    ];
    mock.set_factory("192.168.1.1", answers.clone());
    let elsewhere = Relay { socket: None, address: Some("127.0.0.1:40001".into()) };
    mock.set_relay("02:00:00:00:00:41", "192.168.1.1", 443, elsewhere.clone());

    let probed = served.client().probe_factory("192.168.1.1".into()).await.unwrap();
    let relay = served.client().relay("02:00:00:00:00:31".into(), "192.168.1.1".into(), 443).await.unwrap();
    let other = served.client().relay("02:00:00:00:00:41".into(), "192.168.1.1".into(), 443).await.unwrap();
    let refused = served.client().relay("02:00:00:00:00:99".into(), "192.168.1.1".into(), 443).await;

    assert_eq!(probed, answers);
    assert_eq!(relay, Relay { socket: Some("relay-020000000031-443.sock".into()), address: None });
    assert_eq!(other, elsewhere);
    assert!(matches!(refused, Err(HalError::Failed(_))), "{refused:?}");
    assert_eq!(mock.calls()[0], Call::ProbeFactory("192.168.1.1".into()));
}

#[tokio::test]
async fn a_relay_is_refused_before_any_probe_and_nothing_at_an_address_is_no_answers() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());

    let before = served.client().relay("02:00:00:00:00:31".into(), "192.168.1.1".into(), 443).await;
    let probed = served.client().probe_factory("192.168.1.1".into()).await.unwrap();

    assert!(matches!(before, Err(HalError::Failed(_))), "{before:?}");
    assert_eq!(probed, vec![]);
}

#[tokio::test]
async fn the_hal_gets_setup_and_household_wifi_with_its_country_and_screen_without_logging_a_password() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    served.client().apply_wifi(None, None, None, true, true).await.unwrap();
    served.client().apply_wifi(Some("Loft".into()), Some("example pass".into()), None, false, true).await.unwrap();
    served
        .client()
        .apply_wifi(Some("Loft".into()), Some("example pass".into()), Some("NZ".into()), true, false)
        .await
        .unwrap();
    assert_eq!(
        mock.calls(),
        vec![
            Call::ApplyWifi(None, None, true, true),
            Call::ApplyWifi(Some("Loft".into()), None, false, true),
            Call::ApplyWifi(Some("Loft".into()), Some("NZ".into()), true, false)
        ]
    );
}

#[tokio::test]
async fn each_ports_byte_counters_cross_the_socket_rising_with_its_traffic() {
    let mock = MockHal::new();
    mock.set_ports(vec![1, 2]);
    mock.set_traffic(2, 8_000_000, 800_000);
    let served = Served::start(mock.clone());
    tokio::time::sleep(Duration::from_millis(100)).await;

    let counted = served.client().port_counters().await.unwrap();

    assert_eq!(counted.iter().map(|c| c.port).collect::<Vec<_>>(), [1, 2], "every port, lowest first");
    assert_eq!((counted[0].received_bytes, counted[0].sent_bytes), (0, 0), "a port that carries nothing");
    assert!(counted[1].received_bytes >= 100_000 && counted[1].sent_bytes >= 10_000, "{counted:?}");
    assert_eq!(mock.calls(), vec![Call::PortCounters]);
}

#[tokio::test]
async fn each_devices_byte_counts_cross_the_socket_with_its_group() {
    let counted = |group: &str| DeviceCounters {
        hardware_address: "02:00:00:00:00:01".into(),
        group: group.into(),
        sent_bytes: 1_000,
        received_bytes: u64::from(u32::MAX) * 1_000,
    };
    let devices = vec![counted("home"), counted("visitors")];
    let mock = MockHal::new();
    mock.set_device_counters(devices.clone());
    let served = Served::start(mock.clone());

    assert_eq!(served.client().device_counters().await.unwrap(), devices);
    assert_eq!(mock.calls(), vec![Call::DeviceCounters]);
}

#[tokio::test]
async fn what_devices_carried_to_and_from_each_server_crosses_the_socket_once() {
    let carried = |server: &str| ServerCounters {
        hardware_address: "02:00:00:00:00:01".into(),
        group: "home".into(),
        server: server.into(),
        sent_bytes: 1_000,
        received_bytes: u64::from(u32::MAX) * 1_000,
    };
    let mock = MockHal::new();
    let servers = [carried("www.example.com"), carried("192.0.2.1")];
    servers.iter().for_each(|s| mock.carry(s.clone()));
    let served = Served::start(mock.clone());
    let client = served.client();

    assert_eq!(client.server_counters().await.unwrap(), servers);
    assert_eq!(client.server_counters().await.unwrap(), []);
    assert_eq!(mock.calls(), vec![Call::ServerCounters, Call::ServerCounters]);
}

#[tokio::test]
async fn a_speed_test_streams_how_fast_it_runs_and_what_each_phase_measured() {
    let mock = MockHal::new();
    mock.set_internet_speed(Ok((12_000, 500_000_000, 90_000_000)));
    mock.set_node_speed("192.0.2.30", Ok((940_000_000, 910_000_000)));
    let served = Served::start(mock.clone());
    let client = served.client();
    let measured = |items: Vec<Result<SpeedProgress, HalError>>| {
        items.into_iter().map(Result::unwrap).filter(|p| p.done).collect::<Vec<_>>()
    };

    let internet: Vec<_> = client.internet_speed().await.unwrap().collect().await;
    let up: Vec<_> = client.node_speed("192.0.2.30", 5201, true).await.unwrap().collect().await;
    let nobody: Vec<_> = client.node_speed("192.0.2.31", 5201, false).await.unwrap().collect().await;

    let expected = [
        SpeedProgress::delay(12_000),
        SpeedProgress::measured(SpeedPhase::Download, 500_000_000),
        SpeedProgress::measured(SpeedPhase::Upload, 90_000_000),
    ];
    assert_eq!(measured(internet), expected);
    assert_eq!(measured(up), [SpeedProgress::measured(SpeedPhase::Upload, 910_000_000)]);
    assert!(matches!(nobody.last(), Some(Err(HalError::Failed(why))) if why.contains("no_answer:")), "{nobody:?}");
    let asked = |upload, address: &str| Call::NodeSpeed { address: address.into(), port: 5201, upload };
    assert_eq!(mock.calls(), [Call::InternetSpeed, asked(true, "192.0.2.30"), asked(false, "192.0.2.31")]);
}

#[tokio::test]
async fn a_speed_test_stops_as_the_core_drops_its_stream() {
    let mock = MockHal::new();
    mock.let_speed_tests_finish(false);
    let served = Served::start(mock.clone());

    let mut stream = served.client().internet_speed().await.unwrap();
    stream.next().await.unwrap().unwrap();
    assert_eq!(mock.speed_tests_running(), 1);
    drop(stream);

    eventually("the test stopped", || mock.speed_tests_running() == 0).await;
}
