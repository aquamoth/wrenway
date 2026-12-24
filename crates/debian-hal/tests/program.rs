//! The `wrenway-debian-hal` program as a process: where it takes its socket and its ports, and how
//! it exits. What it does to a box is the behaviour suite's (`crates/behaviour`).
//!
//! On the box systemd binds the HAL's socket and hands it over (`systemd-socket-activate` does the
//! same here, and comes with systemd). Started by hand, it binds `--socket` itself. Every test
//! hands it a table of interfaces by name that this computer doesn't have: their ports are still
//! the box's ports.
#![cfg(target_os = "linux")]

use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use wrenway_hal::{
    CONTRACT_VERSION, Hal, Handshake,
    varlink::{Endpoint, VarlinkHal},
};

const HAL: &str = env!("CARGO_BIN_EXE_wrenway-debian-hal");
const TABLE: &str = "# The behaviour suite's ports.\nname wp1\nname wp2\nname wp3\n";

/// A HAL program that is stopped when the test ends.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn table(dir: &Path) -> String {
    let path = dir.join("ports.conf");
    std::fs::write(&path, TABLE).unwrap();
    path.to_str().unwrap().into()
}

/// The `PATH` with a `systemctl` in `dir` before this computer's own, which only writes what it is asked
/// in `dir`'s `asked`.
fn path_with_a_systemctl_that_only_notes(dir: &Path) -> String {
    let systemctl = dir.join("systemctl");
    std::fs::write(&systemctl, format!("#!/bin/sh\necho \"$*\" >> '{}'\n", dir.join("asked").display())).unwrap();
    std::fs::set_permissions(&systemctl, std::fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{}", dir.display(), std::env::var("PATH").unwrap())
}

/// The handshake, once the HAL answers on `socket`.
async fn handshake(socket: &Path) -> Handshake {
    let hal = VarlinkHal::new(Endpoint::Unix(socket.into()));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match hal.handshake().await {
            Ok(handshake) => return handshake,
            Err(e) if Instant::now() > deadline => panic!("the HAL never answered: {e}"),
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

#[tokio::test]
async fn it_answers_on_the_socket_systemd_hands_over_with_the_ports_of_its_table_and_leaves_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("hal.sock");
    let child = Command::new("systemd-socket-activate")
        .args(["-l", socket.to_str().unwrap(), HAL, "--ports", &table(dir.path())])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("systemd-socket-activate, which comes with systemd");
    let mut hal = Running(child);

    let handshake = handshake(&socket).await;
    hal.0.kill().unwrap();
    hal.0.wait().unwrap();

    let Handshake { contract_version, product, ports, box_id, model: _, live, .. } = handshake;
    assert_eq!((contract_version, product.as_str(), ports), (CONTRACT_VERSION, "wrenway-debian-hal", vec![1, 2, 3]));
    assert_eq!(
        box_id.len(),
        32,
        "this computer's id for Wrenway, from its firmware, a NIC or its machine ID: {box_id}"
    );
    assert!(!live, "this computer's /var is on its disk");
    assert!(socket.exists(), "the socket file is systemd's, so the HAL leaves it");
}

#[tokio::test]
async fn started_by_hand_it_binds_its_own_socket_asks_nothing_of_systemd_and_a_sigterm_stops_it_with_0() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("hal.sock");
    let child = Command::new(HAL)
        .args(["--socket", socket.to_str().unwrap(), "--ports", &table(dir.path())])
        .env("PATH", path_with_a_systemctl_that_only_notes(dir.path()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut hal = Running(child);

    let handshake = handshake(&socket).await;
    let killed = Command::new("kill").args(["-TERM", &hal.0.id().to_string()]).status().unwrap();
    let exit = hal.0.wait().unwrap();

    assert_eq!(handshake.ports, vec![1, 2, 3]);
    assert!(killed.success());
    assert_eq!(exit.code(), Some(0));
    assert!(!socket.exists(), "a socket it bound itself is its own to remove");
    // On a developer's computer each such call asks for their password.
    let asked = std::fs::read_to_string(dir.path().join("asked")).unwrap_or_default();
    assert_eq!(asked, "", "no core handed it anything yet");
}

#[test]
fn a_port_table_that_does_not_read_stops_it_with_1_saying_where() {
    let dir = tempfile::tempdir().unwrap();
    let table = dir.path().join("ports.conf");
    std::fs::write(&table, "name wp1\nslot 2\n").unwrap();

    let out = Command::new(HAL)
        .args(["--socket", dir.path().join("hal.sock").to_str().unwrap(), "--ports", table.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("ports.conf: line 2: \"slot\" is no kind of port"), "{stderr}");
}
