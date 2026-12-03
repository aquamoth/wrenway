//! Readback (pure): each tool's listing parsed into small types holding only the compared fields,
//! and compared with what the renderer says the box should be. It returns the differences, in the
//! HAL's words; none means the area is as the core handed it.
//!
//! The HAL reads an area back right after converging it, and a difference fails the call. The
//! drift loop ([`crate::drift`]) reads the same back on its own, and converges what differs back.
//!
//! So far it reads the networks area back:
//!
//! - **the routing rules** ([`ip::rules`]): exactly the HAL's, besides the kernel's three;
//! - **the bridge** ([`ip::links`]): it holds the LAN address and the appliance's address in each
//!   group subnet, in any order, and nothing else, and the served ports are in it and no other port
//!   is in any bridge;
//! - **networkd's view** ([`networkd::links`]): every link the HAL configures is configured by the
//!   HAL's file (a DHCP client may still be waiting for its lease);
//! - **networkd's files** ([`files::settings`]): exactly the HAL's, as networkd would read them;
//!
//! the DHCP area ([`dhcp`]): dnsmasq's configuration file and its hosts file are the HAL's, which
//! also holds its locked shape (a `dhcp-script` added by hand is a difference), and its unit is
//! active; the
//! resolver, a standing rule ([`unbound::resolver`]): where Unbound forwards, and its local data;
//! and the nftables ruleset ([`nftables`]), which the networks and reachability areas share: exactly
//! the HAL's tables, its rules as nft listed them right after it loaded them, and its set elements
//! as the core handed them. And the rate limits' HTBs ([`tc::shaping`]): each class's rate, its
//! fq_codel leaf and its `fw` filter.

pub mod files;
pub mod ip;
pub mod networkd;
pub mod nftables;
pub mod tc;
pub mod unbound;

use std::collections::BTreeMap;

use crate::{
    ports::Port,
    render::{
        BRIDGE, Os, dnsmasq,
        networkd::{DIRECTORY, port_file},
    },
};

/// What the tools list now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Seen {
    /// `ip -j -N rule show`.
    pub rules: Vec<ip::SeenRule>,
    /// `ip -j address show`.
    pub links: Vec<ip::Link>,
    /// networkd's description of itself.
    pub networkd: Vec<networkd::Link>,
    /// Each file in networkd's runtime directory, by its name.
    pub files: BTreeMap<String, String>,
}

/// How the networks area differs from `os`, in the HAL's words; empty when it doesn't.
pub fn networks(os: &Os, seen: &Seen) -> Vec<String> {
    let mut differences = Vec::new();

    for rule in &seen.rules {
        let ours = rule.plain().is_some_and(|r| os.rules.contains(&r));
        if !ours && !rule.is_the_kernels() {
            differences.push(format!("rule {rule} isn't the HAL's"));
        }
    }
    for rule in &os.rules {
        if !seen.rules.iter().any(|r| r.plain().as_ref() == Some(rule)) {
            differences.push(format!("rule {rule} is missing"));
        }
    }

    match seen.links.iter().find(|l| l.name == BRIDGE) {
        None => differences.push(format!("there is no bridge {BRIDGE}")),
        Some(bridge) => {
            let lan = (os.bridge.address, os.bridge.prefix);
            let groups = os.bridge.groups.iter().map(|g| (g.address, g.prefix));
            let mut expected: Vec<(std::net::Ipv4Addr, u8)> = std::iter::once(lan).chain(groups).collect();
            let mut held = bridge.ipv4.clone();
            expected.sort();
            held.sort();
            if held != expected {
                differences.push(format!(
                    "the bridge holds {}, not only {}",
                    addresses(&bridge.ipv4),
                    addresses(&expected)
                ));
            }
        }
    }
    let ports = os.networkd.links.keys().filter(|name| *name != BRIDGE);
    for port in ports {
        let master = seen.links.iter().find(|l| &l.name == port).and_then(|l| l.master.as_deref());
        let served = os.bridge.members.contains(port);
        match (served, master) {
            (true, Some(BRIDGE)) | (false, None) => {}
            (true, _) => differences.push(format!("{port} isn't in the bridge {BRIDGE}")),
            (false, Some(master)) => differences.push(format!("{port} is in the bridge {master}")),
        }
    }

    for (name, link) in &os.networkd.links {
        let file = format!("{DIRECTORY}/{}", link.file);
        match seen.networkd.iter().find(|l| &l.name == name) {
            None => differences.push(format!("networkd doesn't know {name}")),
            Some(seen) if seen.network_file.as_deref() != Some(file.as_str()) => differences.push(format!(
                "networkd configures {name} by {}, not {file}",
                seen.network_file.as_deref().unwrap_or("no file")
            )),
            Some(seen) => {
                let settled = seen.state == "configured" || (link.dhcp_client && seen.state == "configuring");
                if !settled {
                    differences.push(format!("networkd has {name} {}", seen.state));
                }
            }
        }
    }

    for (name, text) in &os.networkd.files {
        match seen.files.get(name) {
            None => differences.push(format!("{DIRECTORY}/{name} is missing")),
            Some(seen) if files::settings(seen) != files::settings(text) => {
                differences.push(format!("{DIRECTORY}/{name} isn't as the HAL wrote it"))
            }
            Some(_) => {}
        }
    }
    for name in seen.files.keys().filter(|name| !os.networkd.files.contains_key(*name)) {
        differences.push(format!("{DIRECTORY}/{name} isn't the HAL's"));
    }

    differences
}

/// As [`networks`], for the drift loop, which reads back at any moment: a link networkd is still on
/// its way to configuring ([`crate::drift::link_settling`]) is no difference yet, nor is the bridge it
/// is in or not yet (a port whose NIC just came back), unless it goes by a file that isn't the
/// HAL's. The next readback looks again.
pub fn networks_drifted(os: &Os, seen: &Seen) -> Vec<String> {
    let mut seen = seen.clone();
    for link in &mut seen.networkd {
        let Some(ours) = os.networkd.links.get(&link.name) else { continue };
        if crate::drift::link_settling(&link.state) {
            link.state = "configured".into();
            link.network_file.get_or_insert_with(|| format!("{DIRECTORY}/{}", ours.file));
            if let Some(listed) = seen.links.iter_mut().find(|l| l.name == link.name) {
                listed.master = os.bridge.members.contains(&link.name).then(|| BRIDGE.to_string());
            }
        }
    }
    networks(os, &seen)
}

/// What the box has of the DHCP server now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenDhcp {
    /// dnsmasq's configuration file, when it is there.
    pub config: Option<String>,
    /// dnsmasq's hosts file, when it is there.
    pub hosts: Option<String>,
    /// The state of dnsmasq's unit, as systemd says it: `active`, `inactive`, `failed`, ….
    pub unit: String,
}

/// How the DHCP area differs from `os`, in the HAL's words; empty when it doesn't. Its ports are the
/// bridge's members, which the networks area reads back.
pub fn dhcp(os: &Os, seen: &SeenDhcp) -> Vec<String> {
    let mut differences = Vec::new();
    match &seen.config {
        None => differences.push(format!("{} is missing", dnsmasq::CONFIG)),
        Some(text) if dnsmasq::settings(text) != dnsmasq::settings(&os.dnsmasq) => {
            differences.push(format!("{} isn't as the HAL wrote it", dnsmasq::CONFIG))
        }
        Some(_) => {}
    }
    match &seen.hosts {
        None => differences.push(format!("{} is missing", dnsmasq::HOSTS)),
        Some(text) if dnsmasq::host_lines(text) != dnsmasq::host_lines(&os.dnsmasq_hosts) => {
            differences.push(format!("{} isn't as the HAL wrote it", dnsmasq::HOSTS))
        }
        Some(_) => {}
    }
    if seen.unit != "active" {
        differences.push(format!("{} is {}", dnsmasq::UNIT, seen.unit));
    }
    differences
}

/// The ports that networkd's `files` put in the bridge: what the HAL last converged, perhaps before
/// a restart. The HAL keeps them until the core hands it the DHCP area again, so the networks area
/// handed first after a restart takes no port out of the bridge.
pub fn bridged(files: &BTreeMap<String, String>, ports: &[Port]) -> Vec<u32> {
    let in_bridge = |text: &String| {
        files::settings(text)
            .iter()
            .any(|(section, key, value)| section == "Network" && key == "Bridge" && value == BRIDGE)
    };
    ports.iter().filter(|p| files.get(&port_file(p.number)).is_some_and(in_bridge)).map(|p| p.number).collect()
}

fn addresses(ipv4: &[(std::net::Ipv4Addr, u8)]) -> String {
    if ipv4.is_empty() {
        return "no IPv4 address".into();
    }
    ipv4.iter().map(|(a, p)| format!("{a}/{p}")).collect::<Vec<_>>().join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{
        Rule, render,
        tests::{desired, ports},
    };

    /// The box as recorded: port 1 the WAN with a lease, port 2 in the bridge, port 3 waiting for
    /// a lease, and the files the HAL renders for that.
    fn recorded() -> (Os, Seen) {
        let os = render(&desired(Some(1), &[2]), &ports()).unwrap();
        let seen = Seen {
            rules: ip::rules(include_str!("../../testdata/ip-rule.json")).unwrap(),
            links: ip::links(include_str!("../../testdata/ip-addr.json")).unwrap(),
            networkd: networkd::links(include_str!("../../testdata/networkctl-status.json")).unwrap(),
            files: os.networkd.files.clone(),
        };
        (os, seen)
    }

    #[test]
    fn the_ports_in_the_bridge_are_read_from_the_files_networkd_has_now() {
        let os = render(&desired(Some(1), &[2, 3]), &ports()).unwrap();

        assert_eq!(bridged(&os.networkd.files, &ports()), [2, 3]);
        assert_eq!(bridged(&BTreeMap::new(), &ports()), Vec::<u32>::new(), "before the first convergence: none");
    }

    #[test]
    fn the_box_as_recorded_is_as_rendered() {
        let (os, seen) = recorded();

        assert_eq!(networks(&os, &seen), Vec::<String>::new());
    }

    #[test]
    fn a_missing_wan_rule_and_a_rule_added_by_hand_are_differences() {
        let (mut os, seen) = recorded();
        os.rules.remove(&Rule::lookup(1001, 101));
        os.rules.insert(Rule::lookup(1001, 103));

        let differences = networks(&os, &seen);

        assert_eq!(differences.len(), 2, "{differences:?}");
        assert_eq!(differences[0], "rule priority 1001: lookup 101 isn't the HAL's");
        assert_eq!(differences[1], "rule priority 1001: lookup 103 is missing");
    }

    #[test]
    fn a_bridge_with_another_address_or_another_member_differs() {
        let (_, seen) = recorded();
        let os = render(&desired(Some(1), &[3]), &ports()).unwrap();
        let mut moved = desired(Some(1), &[2]);
        moved.networks.lan_address = "192.168.38.1".into();
        let readdressed = render(&moved, &ports()).unwrap();

        let membership = networks(&os, &Seen { files: os.networkd.files.clone(), ..seen.clone() });
        let address = networks(&readdressed, &Seen { files: readdressed.networkd.files.clone(), ..seen });

        assert!(membership.contains(&"wp2 is in the bridge lan".to_string()), "{membership:?}");
        assert!(membership.contains(&"wp3 isn't in the bridge lan".to_string()), "{membership:?}");
        assert_eq!(address, ["the bridge holds 192.168.37.1/24, not only 192.168.38.1/24"]);
        let mut grouped = desired(Some(1), &[2]);
        grouped.networks.groups =
            vec![wrenway_hal::GroupNetwork { id: "home".into(), address: "192.168.42.1".into(), prefix: 24 }];
        let grouped = render(&grouped, &ports()).unwrap();
        let mut seen = recorded().1;
        seen.files = grouped.networkd.files.clone();
        assert_eq!(
            networks(&grouped, &seen),
            ["the bridge holds 192.168.37.1/24, not only 192.168.37.1/24 and 192.168.42.1/24"]
        );
        let bridge = seen.links.iter_mut().find(|l| l.name == "lan").unwrap();
        bridge.ipv4.insert(0, ("192.168.42.1".parse().unwrap(), 24));
        assert_eq!(networks(&grouped, &seen), Vec::<String>::new(), "in any order");
    }

    #[test]
    fn a_link_networkd_hasnt_configured_by_the_hals_file_yet_differs_but_a_dhcp_client_may_wait_for_its_lease() {
        let (os, mut seen) = recorded();
        seen.networkd[2].state = "unmanaged".into();
        seen.networkd[2].network_file = None;
        seen.networkd[4].state = "configuring".into();

        let differences = networks(&os, &seen);

        assert_eq!(
            differences,
            [
                "networkd has lan configuring",
                "networkd configures wp2 by no file, not /run/systemd/network/20-wrenway-port-2.network",
            ]
        );
    }

    #[test]
    fn to_the_drift_loop_a_link_networkd_is_still_configuring_is_no_drift_but_one_by_a_foreign_file_is() {
        let (os, mut seen) = recorded();
        seen.networkd[2].state = "pending".into();
        seen.networkd[2].network_file = None;
        // Not in the bridge yet, as a port whose NIC just came back.
        seen.links.iter_mut().find(|l| l.name == "wp2").unwrap().master = None;
        seen.networkd[4].state = "configuring".into();
        let mut foreign = seen.clone();
        foreign.networkd[2].network_file = Some("/run/systemd/network/05-by-hand.network".into());
        foreign.networkd[3].state = "unmanaged".into();

        assert_eq!(networks_drifted(&os, &seen), Vec::<String>::new());
        assert_eq!(
            networks_drifted(&os, &foreign),
            [
                "networkd configures wp2 by /run/systemd/network/05-by-hand.network, not \
                 /run/systemd/network/20-wrenway-port-2.network",
                "networkd has wp3 unmanaged",
            ]
        );
    }

    #[test]
    fn the_dhcp_server_is_as_rendered_when_its_file_is_the_hals_and_its_unit_is_active() {
        let os = render(&desired(Some(1), &[2]), &ports()).unwrap();
        let hosts = Some(os.dnsmasq_hosts.clone());
        let seen = |config: Option<String>, unit: &str| SeenDhcp { config, hosts: hosts.clone(), unit: unit.into() };

        assert_eq!(dhcp(&os, &seen(Some(format!("# a note\n{}", os.dnsmasq)), "active")), Vec::<String>::new());
        assert_eq!(
            dhcp(&os, &seen(Some(format!("{}dhcp-script=/bin/sh\n", os.dnsmasq)), "active")),
            ["/run/wrenway-hal/dnsmasq.conf isn't as the HAL wrote it"]
        );
        assert_eq!(
            dhcp(&os, &seen(None, "failed")),
            ["/run/wrenway-hal/dnsmasq.conf is missing", "wrenway-dnsmasq.service is failed"]
        );
    }

    #[test]
    fn a_file_edited_by_hand_and_a_file_that_isnt_the_hals_differ() {
        let (os, mut seen) = recorded();
        seen.files.get_mut("20-wrenway-port-1.network").unwrap().push_str("IPv4Forwarding=no\n");
        seen.files.insert("50-by-hand.network".into(), "[Match]\nName=wp3\n".into());

        let differences = networks(&os, &seen);

        assert_eq!(
            differences,
            [
                "/run/systemd/network/20-wrenway-port-1.network isn't as the HAL wrote it",
                "/run/systemd/network/50-by-hand.network isn't the HAL's",
            ]
        );
    }
}
