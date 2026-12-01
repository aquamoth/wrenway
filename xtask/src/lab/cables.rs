//! `lab cable` and `lab isp`: pulling and plugging the box's cables, and moving the ISP's cable to
//! the other port, under a running lab.
//!
//! A cable pull is QMP's `set_link` on the box's NIC: virtio-net tells the guest, which drops the
//! port's carrier, and QEMU carries no frame either way until it is plugged in again. Which cables
//! are pulled is kept in the run directory (`cable<port>.pulled`), since QMP can't say; `lab up`
//! and `lab reset` start the box with every cable in.
//!
//! The box has two ports and no switch, so moving the ISP's cable to the other port moves the
//! client's cable to the one it left. Both cables leave and come back, so the box sees carrier
//! drop on both ports and the client on its own, as when a person moves them.

use std::{process::Command, thread, time::Duration};

use serde_json::json;

use super::{Lab, PORTS, namespace, qmp, say};

/// How long the cables are out while `lab isp` moves them.
const OUT: Duration = Duration::from_secs(1);

/// `lab cable <port> up|down`.
pub fn cable(lab: &Lab, port: u8, up: bool) -> Result<(), String> {
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    box_link(lab, port, up)?;
    let pulled = lab.socket(&format!("cable{port}.pulled"));
    if up {
        let _ = std::fs::remove_file(&pulled);
        say(&format!("port {port}'s cable is plugged in"));
    } else {
        std::fs::write(&pulled, "").map_err(|e| format!("{}: {e}", pulled.display()))?;
        say(&format!("port {port}'s cable is pulled; `cargo xtask lab cable {port} up` plugs it in"));
    }
    Ok(())
}

/// `lab isp <port>`: the ISP's cable to `port`, the client's to the other one.
pub fn isp(lab: &Lab, port: u8) -> Result<(), String> {
    let Some(inside) = lab.inside() else {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    };
    if bridge_of(inside, namespace::ISP_CABLE)? == port {
        say(&format!("the ISP is on port {port} already"));
        return Ok(());
    }
    let other = PORTS.into_iter().find(|&p| p != port).expect("two ports");
    let plugged: Vec<u8> = PORTS.into_iter().filter(|p| !lab.socket(&format!("cable{p}.pulled")).exists()).collect();
    for &p in &plugged {
        box_link(lab, p, false)?;
    }
    client_link(lab, false)?;
    in_namespace(inside, &["link", "set", namespace::ISP_CABLE, "master", &format!("port{port}")])?;
    in_namespace(inside, &["link", "set", namespace::CLIENT_CABLE, "master", &format!("port{other}")])?;
    thread::sleep(OUT);
    for &p in &plugged {
        box_link(lab, p, true)?;
    }
    client_link(lab, true)?;
    say(&format!("the ISP is on port {port} and the client on port {other}"));
    for p in PORTS.into_iter().filter(|p| !plugged.contains(p)) {
        say(&format!("port {p}'s cable is still pulled; `cargo xtask lab cable {p} up` plugs it in"));
    }
    Ok(())
}

/// Plugs or pulls the cable of the box's NIC on `port` (`nic<port>`).
fn box_link(lab: &Lab, port: u8, up: bool) -> Result<(), String> {
    qmp::execute_with(&lab.socket("box.qmp"), "set_link", json!({ "name": format!("nic{port}"), "up": up }))
        .map(|_| ())
        .map_err(|e| format!("the box isn't answering ({e})"))
}

fn client_link(lab: &Lab, up: bool) -> Result<(), String> {
    qmp::execute_with(&lab.socket("client.qmp"), "set_link", json!({ "name": "nic", "up": up }))
        .map(|_| ())
        .map_err(|e| format!("the client isn't answering ({e})"))
}

/// The box port whose bridge `link` is plugged into.
fn bridge_of(inside: u32, link: &str) -> Result<u8, String> {
    let out = in_namespace(inside, &["-o", "link", "show", "dev", link])?;
    let mut words = out.split_whitespace();
    words
        .find(|&w| w == "master")
        .and_then(|_| words.next())
        .and_then(|bridge| bridge.strip_prefix("port"))
        .and_then(|port| port.parse().ok())
        .ok_or_else(|| format!("{link} is on no port: {}", out.trim()))
}

/// Runs `ip` with `args` in the lab's network namespace, as its root, and gives what it printed.
/// `inside` is a process in there: the namespace belongs to this user, so entering it needs no root.
fn in_namespace(inside: u32, args: &[&str]) -> Result<String, String> {
    let line = format!("ip {}", args.join(" "));
    let out = Command::new("nsenter")
        .arg(format!("--target={inside}"))
        .args(["--user", "--net", "--preserve-credentials", "--", "ip"])
        .args(args)
        .output()
        .map_err(|e| format!("can't run nsenter: {e}"))?;
    if !out.status.success() {
        return Err(format!("{line} failed in the lab: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
