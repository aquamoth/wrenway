//! Run only in the isolated switch namespace in the behaviour suite or lab.
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Duration,
};
use tokio::net::UdpSocket;
use wrenway_snmp::{Client, Oid, PUBLIC, mib};

const MANAGEMENT: [u8; 6] = [2, 0, 0, 0, 0, 33];

#[derive(serde::Deserialize)]
struct Lldp {
    port: u16,
    ttl: u16,
    capabilities: [u8; 4],
    phy: [u8; 5],
}

#[derive(serde::Deserialize)]
struct Profile {
    lldp: Lldp,
    lldp_source_offsets: Vec<u8>,
    requested_options: Vec<u8>,
    dhcp_ms: Vec<(u64, String)>,
}

fn announce(offset: u8, neighbour: &Lldp) {
    let mut source = MANAGEMENT;
    source[5] += offset;
    let mut frame = vec![1, 128, 194, 0, 0, 14];
    frame.extend(source);
    frame.extend([0x88, 0xcc, 2, 7, 4]);
    frame.extend(MANAGEMENT);
    let port = neighbour.port.to_string();
    frame.extend([4, port.len() as u8 + 1, 7]);
    frame.extend(port.as_bytes());
    frame.extend([6, 2]);
    frame.extend(neighbour.ttl.to_be_bytes());
    frame.extend([254, 9, 0, 18, 15, 1]);
    frame.extend(neighbour.phy);
    frame.extend(b"\x0a\x06GS1900\x0e\x04");
    frame.extend(neighbour.capabilities);
    frame.extend([0, 0]);
    let mut child =
        Command::new("socat").args(["-u", "STDIN", "INTERFACE:eth0"]).stdin(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(&frame).unwrap();
    assert!(child.wait().unwrap().success());
}

// Replay only the initial stale lease. Compress idle time, keeping the sequence of
// unicast retries. A live refusal ends the retry loop early (the capture had none).
async fn renew(profile: &Profile) {
    let socket = UdpSocket::bind("0.0.0.0:68").await.unwrap();
    let mut packet = vec![0; 236];
    packet[..8].copy_from_slice(&[1, 1, 6, 0, 1, 2, 3, 4]);
    packet[12..16].copy_from_slice(&[192, 0, 2, 100]);
    packet[28..34].copy_from_slice(&MANAGEMENT);
    packet.extend([99, 130, 83, 99, 53, 1, 3, 55, profile.requested_options.len() as u8]);
    packet.extend(&profile.requested_options);
    packet.extend([61, 7, 1]);
    packet.extend(MANAGEMENT);
    packet.push(255);
    packet.resize(300, 0);
    for pair in profile.dhcp_ms.windows(2) {
        if pair[0].1 != "renew" {
            break;
        }
        socket.send_to(&packet, "192.0.2.1:67").await.unwrap();
        let wait = Duration::from_millis(((pair[1].0 - pair[0].0) / 20).clamp(100, 800));
        let mut reply = [0; 1500];
        if let Ok(Ok(n)) = tokio::time::timeout(wait, socket.recv(&mut reply)).await
            && n >= 243
            && reply[4..8] == packet[4..8]
            && reply[240..243] == [53, 1, 6]
        {
            break;
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Some(address) = std::env::args().nth(1) {
        let client =
            Client::connect(format!("{address}:161").parse().unwrap(), PUBLIC, Duration::from_secs(3)).await.unwrap();
        assert_eq!(client.walk(&Oid::new(mib::IF_TYPE), 32).await.unwrap().len(), 18);
        return;
    }
    let script = std::env::var("LEASE_SCRIPT").expect("use the testbed or lab/profile-switch");
    let profile: Profile = serde_json::from_str(include_str!("../../../fakes/profiles/gs1900-10hp.json")).unwrap();
    let agent = wrenway_fakes::gs1900::configured_agent(MANAGEMENT);
    let socket = UdpSocket::bind("0.0.0.0:161").await.unwrap();
    tokio::spawn(agent.serve(socket));
    renew(&profile).await;
    let mut dhcp = tokio::process::Command::new("busybox");
    dhcp.args(["udhcpc", "-f", "-i", "eth0", "-s", &script, "-V", "GS1900", "-o"]);
    for code in profile.requested_options {
        dhcp.arg("-O").arg(code.to_string());
    }
    let mut child = dhcp.kill_on_drop(true).spawn().unwrap();
    loop {
        announce(profile.lldp_source_offsets[0], &profile.lldp);
        tokio::select! {
            result = child.wait() => panic!("DHCP stopped: {result:?}"),
            _ = tokio::time::sleep(Duration::from_secs(2)) => {}
        }
    }
}
