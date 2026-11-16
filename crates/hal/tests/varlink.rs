//! The Varlink socket between the core and a HAL program: the core's side ([`VarlinkHal`]) against
//! a HAL served on a real Unix socket ([`MockHal::serve`]). The mock HAL stands in for the HAL
//! program.

use std::{sync::Arc, time::Duration};

use futures_util::StreamExt;
use wrenway_hal::{
    AccessGroup, CONTRACT_VERSION, Dhcp, GroupRateLimit, Hal, Lease, Networks, Observation, Presence, RateLimits,
    Reachability, Time, Upstream, UpstreamLease,
    mock::{self, Call, MockHal},
    varlink::{Endpoint, VarlinkHal},
};

/// `mock` served on a socket in a fresh directory.
struct Served {
    _dir: tempfile::TempDir,
    endpoint: Endpoint,
    server: mock::Served,
}

impl Served {
    fn start(mock: Arc<MockHal>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = Endpoint::Unix(dir.path().join("hal.sock"));
        let server = mock.serve(endpoint.clone()).unwrap();
        Served { _dir: dir, endpoint, server }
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
    })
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
async fn the_handshake_tells_the_contract_version_and_the_product() {
    let served = Served::start(MockHal::new());

    let handshake = served.client().handshake().await.unwrap();

    assert_eq!(handshake.contract_version, CONTRACT_VERSION);
    assert_eq!(handshake.product, "mock HAL");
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
async fn the_clock_is_the_hals() {
    let mock = MockHal::new();
    let then: jiff::Timestamp = "2031-02-03T04:05:06Z".parse().unwrap();
    mock.set_time(then);
    let served = Served::start(mock);

    assert_eq!(served.client().now().await.unwrap(), then);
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
        groups: vec![AccessGroup {
            id: "home".into(),
            devices: vec!["02:00:00:00:00:02".into(), "02:00:00:00:00:03".into()],
            reaches: vec!["home".into()],
            internet: true,
            management: true,
        }],
        black_hole: vec!["02:00:00:00:00:01".into()],
        paused: vec!["02:00:00:00:00:02".into()],
    };

    served.client().apply_reachability(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyReachability(desired)]);
}

#[tokio::test]
async fn the_observation_stream_starts_with_what_the_hal_knows_then_follows_it() {
    let mock = MockHal::new();
    mock.report(lease("02:00:00:00:00:01", Some("tablet")));
    let served = Served::start(mock.clone());

    let mut stream = served.client().observe().await.unwrap();
    assert_eq!(stream.next().await, Some(lease("02:00:00:00:00:01", Some("tablet"))));

    // Wait until the mock has a live observer, then report something new.
    eventually("the stream to be observed", || mock.observers() == 1).await;
    mock.report(lease("02:00:00:00:00:02", None));
    assert_eq!(stream.next().await, Some(lease("02:00:00:00:00:02", None)));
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
async fn no_hal_on_the_socket_is_unreachable() {
    let dir = tempfile::tempdir().unwrap();
    let client = VarlinkHal::new(Endpoint::Unix(dir.path().join("nobody.sock")));

    let err = client.handshake().await.unwrap_err();

    assert!(matches!(err, wrenway_hal::HalError::Unreachable(_)), "{err:?}");
}

#[tokio::test]
async fn the_hal_gets_the_whole_networks_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = Networks { wan: Some(2) };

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
        }),
    });
    let pulled = Observation::upstream(Upstream { port: 2, lease: None });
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
    let presence = |online| Observation::presence(Presence { hardware_address: "02:00:00:00:00:01".into(), online });
    let mock = MockHal::new();
    mock.report(presence(true));
    mock.report(presence(false));
    let served = Served::start(mock);

    let mut stream = served.client().observe().await.unwrap();

    assert_eq!(stream.next().await, Some(presence(true)));
    assert_eq!(stream.next().await, Some(presence(false)));
}

#[tokio::test]
async fn the_handshake_names_the_ports_of_the_box() {
    let mock = MockHal::new();
    mock.set_ports(vec![1, 2]);
    let served = Served::start(mock);

    assert_eq!(served.client().handshake().await.unwrap().ports, vec![1, 2]);
}

#[tokio::test]
async fn the_hal_gets_the_whole_dhcp_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = Dhcp { ports: vec![1, 4] };

    served.client().apply_dhcp(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyDhcp(desired)]);
}

#[tokio::test]
async fn the_hal_gets_the_whole_rate_limits_area() {
    let mock = MockHal::new();
    let served = Served::start(mock.clone());
    let desired = RateLimits {
        groups: vec![GroupRateLimit {
            id: "untrusted".into(),
            devices: vec!["02:00:00:00:00:01".into()],
            download_kbps: 1000,
            upload_kbps: 500,
        }],
    };

    served.client().apply_rate_limits(desired.clone()).await.unwrap();

    assert_eq!(mock.calls(), vec![Call::ApplyRateLimits(desired.clone())]);
    assert_eq!(mock.rate_limits(), Some(desired));
}
