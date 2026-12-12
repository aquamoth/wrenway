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
//! While switch 1 is in (`lab switch`), the cable in the box's LAN port is its uplink, not the
//! client's: pulling it drops the switch's carrier on that port, and `lab isp` moves it.
//!
//! Behind the box's LAN port, [`Layout`] says where each cable goes, and [`recable`] moves them
//! there: a cable that moves is out for a second, so the machines at both of its ends, and at the
//! ends it leaves and joins, see their carriers drop and come back. A NIC's carrier is up when its
//! tap is on a bridge with something else on it, as a cable with a machine at its other end.

use std::{collections::BTreeSet, process::Command, thread, time::Duration};

use serde_json::json;

use super::{Lab, PORTS, client, namespace, qmp, say, switch};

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
    if cable == switch::UPLINK {
        switch::port_link(lab, &switch::ONE, switch::UPLINK_PORT, up)
    } else {
        client_link(lab, up)
    }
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

fn client_link(lab: &Lab, up: bool) -> Result<(), String> {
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
    master_of(ip_link).and_then(box_port)
}

/// The box port a bridge is, `port<n>`; None for a switch's.
fn box_port(bridge: &str) -> Option<u8> {
    bridge.strip_prefix("port").and_then(|port| port.parse().ok())
}

/// The bridge in `ip -o link show` output: the link's `master`.
fn master_of(ip_link: &str) -> Option<&str> {
    let mut words = ip_link.split_whitespace();
    words.find(|&w| w == "master").and_then(|_| words.next())
}

/// The names of the links in `ip -o link show` output, one a line: `7: client: <…> …`, or
/// `5: isp-cable@if6: <…> …` for a veth end.
fn link_names(ip_link: &str) -> Vec<String> {
    ip_link
        .lines()
        .filter_map(|line| line.split_whitespace().nth(1))
        .map(|name| name.trim_end_matches(':').split('@').next().unwrap_or_default().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// Switch 1's port the client's cable goes into while it is in; switch 2's port client 2's goes
/// into while switch 2 is in.
pub const CLIENT_PORT: u8 = 1;
/// Switch 1's port switch 2's uplink goes into.
pub const CHAIN_PORT: u8 = 2;
/// Switch 1's port client 2's cable goes into while switch 2 is out.
pub const CLIENT2_PORT: u8 = 3;

/// What is cabled behind the box's LAN port: how many switches are in the chain (none, switch 1,
/// or switch 1 and switch 2 behind it), and whether client 2 runs. The client is always cabled in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The box's LAN port: the one the ISP isn't on.
    pub lan: u8,
    pub switches: u8,
    pub client2: bool,
}

impl Layout {
    /// Where each cable behind the box's LAN port goes: the bridge it is plugged into, or none.
    /// The client's in switch 1's `lan1`, or the box's LAN port without it; switch 1's uplink in the
    /// box's LAN port; switch 2's uplink in switch 1's `lan2`; client 2's in switch 2's `lan1`, or
    /// switch 1's `lan3` without it, and never in the box: with no switch in, it is in nothing.
    pub fn places(&self) -> Vec<(String, Option<String>)> {
        let lan = format!("port{}", self.lan);
        let one = &switch::ONE;
        let client2 = match (self.client2, self.switches) {
            (false, _) | (true, 0) => None,
            (true, 1) => Some(one.bridge(CLIENT2_PORT)),
            (true, _) => Some(switch::TWO.bridge(CLIENT_PORT)),
        };
        vec![
            (
                namespace::CLIENT_CABLE.into(),
                Some(if self.switches >= 1 { one.bridge(CLIENT_PORT) } else { lan.clone() }),
            ),
            (switch::UPLINK.into(), (self.switches >= 1).then_some(lan)),
            (switch::UPLINK2.into(), (self.switches >= 2).then(|| one.bridge(CHAIN_PORT))),
            (client::TWO.name.into(), client2),
        ]
    }
}

/// Moves the cables behind the box's LAN port to their `places`: each that moves is out for a
/// second, and every NIC at its ends, old and new, sees its carrier drop and come back (or stay
/// down, with nothing at its other end). The NICs of the `fresh` taps, of machines just booted,
/// with every carrier up, get the carriers their cables give them. Whether a cable moved.
pub fn recable(lab: &Lab, inside: u32, places: &[(String, Option<String>)], fresh: &[String]) -> Result<bool, String> {
    let mut moves = Vec::new();
    let mut ends = BTreeSet::new();
    for (cable, to) in places {
        let from = master(inside, cable)?;
        if from == *to {
            continue;
        }
        ends.insert(cable.clone());
        for bridge in [&from, to].into_iter().flatten() {
            ends.extend(members(inside, bridge)?);
        }
        moves.push((cable, to));
    }
    for end in &ends {
        carrier_of(lab, end, false)?;
    }
    for (cable, to) in &moves {
        match to {
            Some(bridge) => in_namespace(inside, &["link", "set", cable, "master", bridge])?,
            None => in_namespace(inside, &["link", "set", cable, "nomaster"])?,
        };
    }
    if !moves.is_empty() {
        thread::sleep(OUT);
    }
    ends.extend(fresh.iter().cloned());
    settle(lab, inside, &ends.into_iter().collect::<Vec<_>>())?;
    Ok(!moves.is_empty())
}

/// What is cabled to `taps`: the other links on the bridges they are on.
pub fn neighbours(inside: u32, taps: &[String]) -> Result<Vec<String>, String> {
    let mut found = BTreeSet::new();
    for tap in taps {
        if let Some(bridge) = master(inside, tap)? {
            found.extend(members(inside, &bridge)?);
        }
    }
    Ok(found.into_iter().filter(|link| !taps.contains(link)).collect())
}

/// Pulls the cables of `taps`' NICs, as their machine sees them.
pub fn unplug(lab: &Lab, taps: &[String]) -> Result<(), String> {
    taps.iter().try_for_each(|tap| carrier_of(lab, tap, false))
}

/// Gives the NICs of `taps` the carriers their cables give them: up when the tap is on a bridge
/// with another link on it, and, on a box port, while its cable isn't pulled.
pub fn settle(lab: &Lab, inside: u32, taps: &[String]) -> Result<(), String> {
    let pulled = pulled(lab);
    for tap in taps {
        let bridge = master(inside, tap)?;
        let others = match &bridge {
            Some(bridge) => members(inside, bridge)?.iter().any(|link| link != tap),
            None => false,
        };
        carrier_of(lab, tap, carrier(tap, bridge.as_deref(), others, &pulled))?;
    }
    Ok(())
}

/// Whether the NIC behind `tap` has its carrier: on a bridge (`master`) with other links on it
/// (`others`), and, in a box port's bridge, with that port's cable in. The box's own NICs have
/// theirs while their cables are in.
fn carrier(tap: &str, master: Option<&str>, others: bool, pulled: &[u8]) -> bool {
    if let Some(port) = tap.strip_prefix("box").and_then(|port| port.parse::<u8>().ok()) {
        return !pulled.contains(&port);
    }
    match master {
        None => false,
        Some(bridge) => match box_port(bridge) {
            Some(port) => !pulled.contains(&port),
            None => others,
        },
    }
}

/// Plugs or pulls the cable of the NIC behind `tap`, as its machine sees it: QMP's `set_link`. A
/// machine that isn't running (its QMP socket gone) has no carrier to give; the ISP notices none.
fn carrier_of(lab: &Lab, tap: &str, up: bool) -> Result<(), String> {
    let Some((socket, nic)) = end(tap) else { return Ok(()) };
    let socket = lab.socket(&socket);
    if !socket.exists() {
        return Ok(());
    }
    qmp::execute_with(&socket, "set_link", json!({ "name": nic, "up": up }))
        .map(|_| ())
        .map_err(|e| format!("the machine behind {tap} isn't answering ({e})"))
}

/// The machine at the end of a tap, as its QMP socket and the ID of its NIC there. None for the
/// ISP's cable, which no machine of QEMU's is at.
fn end(tap: &str) -> Option<(String, String)> {
    if let Some(port) = tap.strip_prefix("box").and_then(|port| port.parse::<u8>().ok()) {
        return PORTS.contains(&port).then(|| ("box.qmp".into(), format!("nic{port}")));
    }
    for client in [&client::ONE, &client::TWO] {
        if tap == client.name {
            return Some((client.file(".qmp"), "nic".into()));
        }
    }
    for switch in [&switch::ONE, &switch::TWO] {
        if let Some(port) = switch::PORTS.into_iter().find(|&port| switch.tap(port) == tap) {
            return Some((switch.file(".qmp"), format!("lan{port}")));
        }
    }
    None
}

/// The bridge `link` is plugged into, if any; none for a link that isn't there.
pub fn master(inside: u32, link: &str) -> Result<Option<String>, String> {
    if in_namespace(inside, &["link", "show", "dev", link]).is_err() {
        return Ok(None);
    }
    let out = in_namespace(inside, &["-o", "link", "show", "dev", link])?;
    Ok(master_of(&out).map(String::from))
}

/// The links plugged into `bridge`.
fn members(inside: u32, bridge: &str) -> Result<Vec<String>, String> {
    Ok(link_names(&in_namespace(inside, &["-o", "link", "show", "master", bridge])?))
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
    fn a_bridge_lists_its_links_by_name() {
        let out = "12: swlan1: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc fq_codel master swport1 state UP mode DEFAULT group default qlen 1000\\    link/ether 22:11:00:00:00:01 brd ff:ff:ff:ff:ff:ff\n7: client: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc fq_codel master swport1 state UP mode DEFAULT group default qlen 1000\\    link/ether 22:11:00:00:00:02 brd ff:ff:ff:ff:ff:ff\n5: isp-cable@if6: <BROADCAST> mtu 1500 master port1 state UP\n";
        assert_eq!(link_names(out), ["swlan1", "client", "isp-cable"]);
        assert_eq!(master_of(out.lines().next().unwrap()), Some("swport1"));
        assert_eq!(link_names(""), Vec::<String>::new());
    }

    #[test]
    fn the_client_is_in_the_box_until_a_switch_is_in() {
        let places = Layout { lan: 2, switches: 0, client2: false }.places();
        assert_eq!(place(&places, "client"), Some("port2"));
        assert_eq!(place(&places, "swlan4"), None);
        assert_eq!(place(&places, "sw2lan4"), None);
        assert_eq!(place(&places, "client2"), None);
        let moved = Layout { lan: 1, switches: 0, client2: false }.places();
        assert_eq!(place(&moved, "client"), Some("port1"), "after `lab isp 2`");
    }

    #[test]
    fn switch_1_goes_into_the_box_and_the_client_into_its_lan1() {
        let places = Layout { lan: 2, switches: 1, client2: false }.places();
        assert_eq!(place(&places, "swlan4"), Some("port2"));
        assert_eq!(place(&places, "client"), Some("swport1"));
        assert_eq!(place(&places, "sw2lan4"), None);
        assert_eq!(place(&places, "client2"), None);
    }

    #[test]
    fn switch_2_goes_into_switch_1s_lan2_and_client_2_into_its_lan1() {
        let places = Layout { lan: 2, switches: 2, client2: true }.places();
        assert_eq!(place(&places, "swlan4"), Some("port2"));
        assert_eq!(place(&places, "client"), Some("swport1"));
        assert_eq!(place(&places, "sw2lan4"), Some("swport2"));
        assert_eq!(place(&places, "client2"), Some("sw2port1"));
    }

    #[test]
    fn client_2_is_behind_switch_1_without_switch_2_and_never_in_the_box() {
        assert_eq!(place(&Layout { lan: 2, switches: 1, client2: true }.places(), "client2"), Some("swport3"));
        assert_eq!(place(&Layout { lan: 2, switches: 0, client2: true }.places(), "client2"), None);
        assert_eq!(place(&Layout { lan: 2, switches: 2, client2: false }.places(), "client2"), None);
    }

    fn place<'a>(places: &'a [(String, Option<String>)], cable: &str) -> Option<&'a str> {
        places.iter().find(|(c, _)| c == cable).expect("every cable has a place").1.as_deref()
    }

    #[test]
    fn a_nic_has_its_carrier_when_something_is_at_the_cable_s_other_end() {
        assert!(carrier("swlan1", Some("swport1"), true, &[]), "the client in switch 1's lan1");
        assert!(!carrier("swlan3", Some("swport3"), false, &[]), "nothing in switch 1's lan3");
        assert!(!carrier("client2", None, false, &[]), "client 2's cable in nothing");
        assert!(carrier("swlan4", Some("port2"), true, &[]));
        assert!(!carrier("swlan4", Some("port2"), true, &[2]), "the box's port 2 pulled");
        assert!(carrier("swlan4", Some("port2"), true, &[1]));
        assert!(carrier("box2", Some("port2"), true, &[1]));
        assert!(!carrier("box2", Some("port2"), true, &[2]));
    }

    #[test]
    fn every_tap_but_the_isp_s_has_a_machine_at_its_end() {
        let end = |tap| end(tap).map(|(socket, nic)| format!("{socket} {nic}"));
        assert_eq!(end("box2").as_deref(), Some("box.qmp nic2"));
        assert_eq!(end("client").as_deref(), Some("client.qmp nic"));
        assert_eq!(end("client2").as_deref(), Some("client2.qmp nic"));
        assert_eq!(end("swlan4").as_deref(), Some("switch.qmp lan4"));
        assert_eq!(end("sw2lan1").as_deref(), Some("switch2.qmp lan1"));
        assert_eq!(end("isp-cable"), None);
        assert_eq!(end("box3"), None);
    }

    #[test]
    fn a_cable_on_no_bridge_is_on_no_port() {
        assert_eq!(port_of("7: client: <BROADCAST,MULTICAST,UP> mtu 1500 qdisc noop state DOWN mode DEFAULT"), None);
        assert_eq!(port_of("7: client: <UP> mtu 1500 master lanbridge state UP"), None);
    }
}
