//! Finding devices at a factory address (#213): fresh OpenWrt switches, each at its first-boot
//! `192.168.1.1` ([`Testbed::plug_openwrt`]), plugged into served ports of a box whose LAN is
//! another subnet and whose default group reaches nothing. The suite plays the core: it probes the
//! address, and reaches each switch's ubus over HTTPS through the relay the HAL opens to it, its
//! socket beside the HAL's own, as the core finds it. Each switch tells its own hardware address.

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wrenway_behaviour::{Core, OPENWRT_HARDWARE, OpenWrtSwitch, Testbed};
use wrenway_hal::{AccessGroup, Dhcp, FactoryAnswer, Hal, HalError, Reachability, Relay, varlink::Endpoint};

use crate::networks::networks;

/// OpenWrt's first-boot address.
const FACTORY: &str = "192.168.1.1";

/// The hardware address of a second switch's bridge.
const SECOND: &str = "02:00:00:00:00:41";

/// The box with its LAN on ports 2 and 3, and a default group that reaches nothing: neither the box's
/// management nor any other device nor the internet, as Untrusted after Activate.
async fn the_box() -> (Testbed, Core) {
    let bed = Testbed::start().await;
    let core = bed.core();
    core.connect().await.unwrap();
    core.apply_networks(networks(None)).await.expect("the networks area converges");
    let untrusted = AccessGroup {
        id: "untrusted".into(),
        devices: vec![],
        reaches: vec![],
        internet: false,
        management: false,
        captive: false,
        sites: false,
    };
    let rules = Reachability {
        groups: vec![untrusted],
        default_group: "untrusted".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..Reachability::default()
    };
    core.apply_reachability(rules).await.expect("the reachability area converges");
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.expect("the DHCP area converges");
    (bed, core)
}

/// The probe's answers, by hardware address.
async fn probe(core: &Core) -> Vec<FactoryAnswer> {
    let mut answers = core.probe_factory(FACTORY.into()).await.expect("the probe");
    answers.sort_by(|a, b| a.hardware_address.cmp(&b.hardware_address));
    answers
}

/// The hardware address `switch` tells through `relay`, signed in to its ubus over HTTPS as root
/// with its empty first-boot password (ADR 0005): its bridge's, `network.device status`.
async fn told_through(core: &Core, relay: &Relay) -> String {
    let Ok(Endpoint::Unix(path)) = core.relay_endpoint(relay) else { panic!("a relay's socket: {relay:?}") };
    let login = ubus(
        &path,
        json!(["00000000000000000000000000000000", "session", "login", {
            "username": "root", "password": ""
        }]),
    )
    .await;
    let session = login["result"][1]["ubus_rpc_session"].as_str().unwrap_or_else(|| panic!("signed in: {login}"));
    let status = ubus(&path, json!([session, "network.device", "status", { "name": "switch" }])).await;
    status["result"][1]["macaddr"].as_str().unwrap_or_else(|| panic!("its bridge: {status}")).to_string()
}

/// One ubus call with `params`, over HTTPS through the relay socket at `path`: its JSON-RPC answer.
/// Its certificate is self-signed at its first boot, so any is taken.
async fn ubus(path: &std::path::Path, params: Value) -> Value {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
        .with_no_client_auth();
    let stream = tokio::net::UnixStream::connect(path).await.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let name = rustls::pki_types::ServerName::IpAddress(FACTORY.parse::<std::net::IpAddr>().unwrap().into());
    let mut tls = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, stream).await.expect("HTTPS");
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "call", "params": params }).to_string();
    let request = format!(
        "POST /ubus HTTP/1.0\r\nHost: {FACTORY}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    tls.write_all(request.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = tls.read_to_end(&mut answer).await;
    let answer = String::from_utf8_lossy(&answer);
    let body = answer.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    serde_json::from_str(body).unwrap_or_else(|e| panic!("ubus answered {answer:?}: {e}"))
}

/// Takes any certificate: the test only tells the switches apart.
#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// The answer `switch` gives the probe: its bridge's hardware address, on its port.
fn answer(switch: &OpenWrtSwitch) -> FactoryAnswer {
    FactoryAnswer { hardware_address: switch.hardware_address.clone(), port: Some(switch.port) }
}

#[tokio::test]
async fn two_fresh_openwrt_switches_at_the_same_address_are_found_each_on_its_port_and_each_relay_reaches_that_one() {
    let (bed, core) = the_box().await;
    let (first, second) = tokio::join!(bed.plug_openwrt_at(2, OPENWRT_HARDWARE), bed.plug_openwrt_at(3, SECOND));

    let answers = probe(&core).await;

    assert_eq!(answers, [answer(&first), answer(&second)]);
    // Probing the Netgear fallback subnet must leave both OpenWrt relays reachable.
    assert!(core.probe_factory("192.168.0.239".into()).await.unwrap().is_empty());
    for switch in [&first, &second] {
        let relay = core.relay(switch.hardware_address.clone(), FACTORY.into(), 443).await.expect("a relay");
        assert_eq!(told_through(&core, &relay).await, switch.hardware_address, "the relay reaches that one alone");
        let again = core.relay(switch.hardware_address.clone(), FACTORY.into(), 443).await.expect("the relay again");
        assert_eq!(again, relay, "the same relay while it is open");
        assert_eq!(told_through(&core, &again).await, switch.hardware_address);
    }
    let refused = core.relay("02:00:00:00:00:99".into(), FACTORY.into(), 443).await;
    assert!(matches!(refused, Err(HalError::Failed(_))), "a hardware address that didn't answer: {refused:?}");
    let refused = core.relay(first.hardware_address.clone(), "192.168.1.2".into(), 443).await;
    assert!(matches!(refused, Err(HalError::Failed(_))), "an address never probed: {refused:?}");
}

#[tokio::test]
async fn with_nothing_at_the_factory_address_the_probe_finds_nobody_and_no_relay_opens() {
    let (_bed, core) = the_box().await;

    let answers = probe(&core).await;
    let refused = core.relay(OPENWRT_HARDWARE.into(), FACTORY.into(), 443).await;

    assert_eq!(answers, []);
    assert!(matches!(refused, Err(HalError::Failed(_))), "{refused:?}");
}

#[tokio::test]
async fn an_address_that_isnt_a_private_host_or_is_in_a_served_subnet_isnt_probed() {
    let (_bed, core) = the_box().await;
    let lan = networks(None);

    let non_private = core.probe_factory("198.51.100.1".into()).await;
    let broadcast = core.probe_factory("192.168.1.255".into()).await;
    let other_private = core.probe_factory("192.168.1.2".into()).await;
    let the_boxs_own = core.probe_factory(lan.lan_address.clone()).await;
    core.apply_networks(wrenway_hal::Networks { lan_address: "192.168.1.254".into(), lan_prefix: 24, ..lan })
        .await
        .expect("a LAN at the factory address's subnet");
    let in_the_lan = core.probe_factory(FACTORY.into()).await;

    assert!(matches!(non_private, Err(HalError::Failed(_))), "{non_private:?}");
    assert!(matches!(broadcast, Err(HalError::Failed(_))), "{broadcast:?}");
    assert_eq!(other_private.expect("any RFC 1918 fallback outside served subnets"), []);
    assert!(matches!(the_boxs_own, Err(HalError::Failed(_))), "{the_boxs_own:?}");
    assert!(matches!(in_the_lan, Err(HalError::Failed(_))), "{in_the_lan:?}");
}
