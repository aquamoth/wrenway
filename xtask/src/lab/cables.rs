//! `lab cable` and `lab isp`: pulling and plugging the box's cables, and moving the ISP's cable to
//! the other port, under a running lab. And what `lab reset` does to the cables.
//!
//! A cable pull is QMP's `set_link` on the box's NIC: virtio-net tells the guest, which drops the
//! port's carrier, and QEMU carries no frame either way until it is plugged in again. The client's
//! cable has the client at its other end, so pulling it drops the client's carrier too (`set_link`
//! on the client's NIC), and plugging it in makes the client ask for an address again. Which cables
//! are pulled is kept in the run directory (`cable<port>.pulled`), since QMP can't say; `lab up`
//! starts the box with every cable in, and `lab reset` keeps them as they were.
//!
//! The box has two ports and no switch, so moving the ISP's cable to the other port moves the
//! client's cable to the one it left. Both cables leave and come back, so the box sees carrier
//! drop on both ports and the client on its own, as when a person moves them.
//!
//! While the switch is in (`lab switch`), the cable in the box's LAN port is the switch's uplink, not
//! the client's: pulling it drops the switch's carrier on that port, and `lab isp` moves it.

use std::{process::Command, thread, time::Duration};

use serde_json::json;

use super::{Lab, PORTS, namespace, qmp, say, switch};

/// How long the cables are out while `lab isp` or `lab switch` moves them.
pub const OUT: Duration = Duration::from_secs(1);

/// `lab cable <port> up|down`.
pub fn cable(lab: &Lab, port: u8, up: bool) -> Result<(), String> {
    let Some(inside) = lab.inside() else {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    };
    box_link(lab, port, up)?;
    let lan = lan_cable(inside);
    if bridge_of(inside, lan)? == port {
        far_link(lab, lan, up)?;
    }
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
    let pulled = pulled(lab);
    let plugged: Vec<u8> = PORTS.into_iter().filter(|p| !pulled.contains(p)).collect();
    let lan = lan_cable(inside);
    for &p in &plugged {
        box_link(lab, p, false)?;
    }
    far_link(lab, lan, false)?;
    in_namespace(inside, &["link", "set", namespace::ISP_CABLE, "master", &format!("port{port}")])?;
    in_namespace(inside, &["link", "set", lan, "master", &format!("port{other}")])?;
    thread::sleep(OUT);
    for &p in &plugged {
        box_link(lab, p, true)?;
    }
    far_link(lab, lan, Cables { pulled, lan: other, far: lan }.lan_plugged())?;
    let what = if lan == switch::UPLINK { "the switch" } else { "the client" };
    say(&format!("the ISP is on port {port} and {what} on port {other}"));
    for p in PORTS.into_iter().filter(|p| !plugged.contains(p)) {
        say(&format!("port {p}'s cable is still pulled; `cargo xtask lab cable {p} up` plugs it in"));
    }
    Ok(())
}

/// The cables of a running lab: which of the box's ports have theirs pulled, the cable in its LAN
/// port (the client's, or the switch's uplink), and the port it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cables {
    pulled: Vec<u8>,
    lan: u8,
    far: &'static str,
}

impl Cables {
    /// Whether the LAN port's cable is in: the far end's carrier is up, and the client (itself or
    /// through the switch) can ask the box for an address.
    fn lan_plugged(&self) -> bool {
        !self.pulled.contains(&self.lan)
    }
}

/// `lab reset`, before it stops the box: notes the cables, and drops the carrier of the device in
/// its LAN port (the client, or the switch), as a device cabled into a box that powers off sees it
/// drop.
pub fn box_stopping(lab: &Lab) -> Result<Cables, String> {
    let Some(inside) = lab.inside() else {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    };
    let far = lan_cable(inside);
    let cables = Cables { pulled: pulled(lab), lan: bridge_of(inside, far)?, far };
    far_link(lab, far, false)?;
    Ok(cables)
}

/// `lab reset`, once the box's QEMU runs again: pulls again the cables that were pulled, since a
/// new QEMU starts with every one in, and gives the client its carrier back if its cable is in, so
/// it asks the new box for an address rather than keep the old box's lease. Behind the switch it
/// keeps it, as a computer behind a switch does, until it renews.
pub fn box_started(lab: &Lab, cables: &Cables) -> Result<(), String> {
    for &port in &cables.pulled {
        box_link(lab, port, false)?;
        say(&format!("port {port}'s cable is still pulled; `cargo xtask lab cable {port} up` plugs it in"));
    }
    if cables.lan_plugged() {
        far_link(lab, cables.far, true)?;
    }
    Ok(())
}

/// The cable in the box's LAN port, the one that isn't the ISP's: the switch's uplink while the
/// switch is in, otherwise the client's.
fn lan_cable(inside: u32) -> &'static str {
    if bridge_of(inside, switch::UPLINK).is_ok() { switch::UPLINK } else { namespace::CLIENT_CABLE }
}

/// Plugs or pulls the far end of the LAN port's cable: the client's NIC, or the switch's uplink.
fn far_link(lab: &Lab, cable: &str, up: bool) -> Result<(), String> {
    if cable == switch::UPLINK { switch::port_link(lab, switch::UPLINK_PORT, up) } else { client_link(lab, up) }
}

/// The box's ports whose cables are pulled.
pub fn pulled(lab: &Lab) -> Vec<u8> {
    PORTS.into_iter().filter(|p| lab.socket(&format!("cable{p}.pulled")).exists()).collect()
}

/// Plugs or pulls the cable of the box's NIC on `port` (`nic<port>`).
pub fn box_link(lab: &Lab, port: u8, up: bool) -> Result<(), String> {
    qmp::execute_with(&lab.socket("box.qmp"), "set_link", json!({ "name": format!("nic{port}"), "up": up }))
        .map(|_| ())
        .map_err(|e| format!("the box isn't answering ({e})"))
}

pub fn client_link(lab: &Lab, up: bool) -> Result<(), String> {
    qmp::execute_with(&lab.socket("client.qmp"), "set_link", json!({ "name": "nic", "up": up }))
        .map(|_| ())
        .map_err(|e| format!("the client isn't answering ({e})"))
}

/// The box port whose bridge `link` is plugged into.
pub fn bridge_of(inside: u32, link: &str) -> Result<u8, String> {
    let out = in_namespace(inside, &["-o", "link", "show", "dev", link])?;
    port_of(&out).ok_or_else(|| format!("{link} is on no port: {}", out.trim()))
}

/// The box port in `ip -o link show` output: the number of its `master` bridge, `port<n>`.
fn port_of(ip_link: &str) -> Option<u8> {
    let mut words = ip_link.split_whitespace();
    words
        .find(|&w| w == "master")
        .and_then(|_| words.next())
        .and_then(|bridge| bridge.strip_prefix("port"))
        .and_then(|port| port.parse().ok())
}

/// Runs `ip` with `args` in the lab's network namespace, as its root, and gives what it printed.
/// `inside` is a process in there: the namespace belongs to this user, so entering it needs no root.
pub fn in_namespace(inside: u32, args: &[&str]) -> Result<String, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lan_cable_is_plugged_in_unless_its_port_is_pulled() {
        let cables = |pulled: Vec<u8>, lan| Cables { pulled, lan, far: namespace::CLIENT_CABLE };
        assert!(cables(vec![], 2).lan_plugged());
        assert!(cables(vec![1], 2).lan_plugged());
        assert!(!cables(vec![2], 2).lan_plugged());
        assert!(!cables(vec![1, 2], 1).lan_plugged());
    }

    #[test]
    fn a_cable_is_on_the_port_its_bridge_is_named_for() {
        let client = "7: client: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc fq_codel master port2 state UP mode DEFAULT group default qlen 1000\\    link/ether 02:00:00:00:00:02 brd ff:ff:ff:ff:ff:ff";
        assert_eq!(port_of(client), Some(2));
        let isp = "5: isp-cable@if6: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc noqueue master port1 state UP mode DEFAULT group default qlen 1000\\    link/ether 02:00:00:00:00:01 brd ff:ff:ff:ff:ff:ff link-netnsid 0";
        assert_eq!(port_of(isp), Some(1));
    }

    #[test]
    fn a_cable_on_no_bridge_is_on_no_port() {
        assert_eq!(port_of("7: client: <BROADCAST,MULTICAST,UP> mtu 1500 qdisc noop state DOWN mode DEFAULT"), None);
        assert_eq!(port_of("7: client: <UP> mtu 1500 master lanbridge state UP"), None);
    }
}
