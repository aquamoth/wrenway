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
        radius,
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
    /// Whether the bridge filters by VLAN (`ip -d -j link show`).
    pub vlan_filtering: bool,
    /// The VLANs each bridge port carries, the bridge itself too, by its name (`bridge -j vlan show`).
    pub vlans: BTreeMap<String, Vec<ip::Membership>>,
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
            // One that ends is an address the HAL holds in another DHCP server's range (#318).
            let mut held: Vec<_> = bridge.ipv4.iter().filter(|(a, _)| !bridge.ending.contains(a)).copied().collect();
            expected.sort();
            held.sort();
            if held != expected {
                differences.push(format!("the bridge holds {}, not only {}", addresses(&held), addresses(&expected)));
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
    differences.extend(vlans(os, seen).into_iter().map(|(_, difference)| difference));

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

/// How the bridge's VLANs differ from `os`, each difference with the link networkd puts it right on
/// when it configures that link again: the bridge filters by VLAN; it carries VLAN 1 untagged and
/// every group VLAN tagged, up to the group VLAN's device, which holds only the appliance's address
/// in the group's subnet; every served port in it carries VLAN 1 untagged, and a trunk every group
/// VLAN tagged too, and no other port any. A port not in the bridge yet is [`networks`]'s.
pub fn vlans(os: &Os, seen: &Seen) -> Vec<(String, String)> {
    let mut differences = Vec::new();
    if !seen.links.iter().any(|l| l.name == BRIDGE) {
        return differences;
    }
    if !seen.vlan_filtering {
        differences.push((BRIDGE.to_string(), format!("the bridge {BRIDGE} doesn't filter by VLAN")));
    }
    let in_the_bridge = seen.links.iter().filter(|l| l.master.as_deref() == Some(BRIDGE)).map(|l| l.name.as_str());
    let ports = in_the_bridge.filter(|name| os.bridge.members.contains(*name));
    for link in std::iter::once(BRIDGE).chain(ports) {
        let (carried, expected) = (seen.vlans.get(link).cloned().unwrap_or_default(), carries(os, link));
        if carried != expected {
            let list = |vlans: &[ip::Membership]| match vlans {
                [] => "no VLAN".to_string(),
                _ => vlans.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "),
            };
            differences.push((link.to_string(), format!("{link} carries {}, not {}", list(&carried), list(&expected))));
        }
    }
    for vlan in &os.bridge.vlans {
        let device = crate::render::networkd::vlan_interface(vlan.id);
        let expected = [(vlan.address.address, vlan.address.prefix)];
        match seen.links.iter().find(|l| l.name == device) {
            None => differences.push((BRIDGE.to_string(), format!("there is no VLAN device {device}"))),
            Some(link) if link.ipv4 != expected => differences.push((
                device.clone(),
                format!("{device} holds {}, not only {}", addresses(&link.ipv4), addresses(&expected)),
            )),
            Some(_) => {}
        }
    }
    differences
}

/// The VLANs the bridge or a served port in it carries that `os` doesn't have it carry, by link:
/// networkd adds a port's VLANs as its file says, but takes none away when the file no longer names
/// it, so the HAL deletes these itself.
pub fn extra_vlans(os: &Os, seen: &Seen) -> Vec<(String, u16)> {
    let in_the_bridge = seen.links.iter().filter(|l| l.master.as_deref() == Some(BRIDGE)).map(|l| l.name.as_str());
    let links = std::iter::once(BRIDGE).chain(in_the_bridge.filter(|name| os.bridge.members.contains(*name)));
    links
        .flat_map(|link| {
            let expected = carries(os, link);
            let carried = seen.vlans.get(link).cloned().unwrap_or_default();
            carried
                .into_iter()
                .filter(move |v| v.vlan != 1 && !expected.iter().any(|e| e.vlan == v.vlan))
                .map(move |v| (link.to_string(), v.vlan))
        })
        .collect()
}

/// The VLANs `link` should carry, the bridge or a served port in it: VLAN 1 untagged, and every
/// group VLAN tagged on the bridge itself and on a trunk.
fn carries(os: &Os, link: &str) -> Vec<ip::Membership> {
    let mut vlans = vec![ip::Membership { vlan: 1, pvid: true, untagged: true }];
    if link == BRIDGE || os.bridge.trunks.contains(link) {
        vlans.extend(os.bridge.vlans.iter().map(|v| ip::Membership { vlan: v.id, pvid: false, untagged: false }));
    }
    vlans.sort();
    vlans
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
                seen.vlans.insert(link.name.clone(), carries(os, &link.name));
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

/// What the box has of FreeRADIUS now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenRadius {
    /// `radiusd.conf`, when it is there.
    pub config: Option<String>,
    /// The clients, when they are there.
    pub clients: Option<String>,
    /// The users file, when it is there.
    pub users: Option<String>,
    /// The state of FreeRADIUS's unit, as systemd says it: `active`, `inactive`, `failed`, ….
    pub unit: String,
}

/// How the RADIUS area differs from `rendered`, in the HAL's words; empty when it doesn't: each file
/// is exactly as the HAL wrote it, and the unit is active.
pub fn radius(rendered: &radius::FreeRadius, seen: &SeenRadius) -> Vec<String> {
    let mut differences = Vec::new();
    let files = [
        (radius::CONFIG, &seen.config, &rendered.config),
        ("the RADIUS clients", &seen.clients, &rendered.clients),
        (radius::USERS, &seen.users, &rendered.users),
    ];
    for (what, now, wanted) in files {
        match now {
            None => differences.push(format!("{what} is missing")),
            Some(text) if text != wanted => differences.push(format!("{what} isn't as the HAL wrote it")),
            Some(_) => {}
        }
    }
    if seen.unit != "active" {
        differences.push(format!("{} is {}", radius::UNIT, seen.unit));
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
            vlan_filtering: true,
            vlans: ip::bridge_vlans(
                r#"[{"ifname":"lan","vlans":[{"vlan":1,"flags":["PVID","Egress Untagged"]}]},
                    {"ifname":"wp2","vlans":[{"vlan":1,"flags":["PVID","Egress Untagged"]}]}]"#,
            )
            .unwrap(),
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
        grouped.networks.groups = vec![wrenway_hal::GroupNetwork {
            id: "home".into(),
            address: "192.168.42.1".into(),
            prefix: 24,
            vlan: None,
        }];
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
    fn an_address_the_bridge_holds_in_another_dhcp_servers_range_until_its_lease_ends_is_no_drift() {
        let (os, mut seen) = recorded();
        let bridge = seen.links.iter_mut().find(|l| l.name == "lan").unwrap();
        bridge.ipv4.push(("192.168.1.163".parse().unwrap(), 24));
        assert_eq!(
            networks(&os, &seen),
            ["the bridge holds 192.168.1.163/24 and 192.168.37.1/24, not only 192.168.37.1/24"]
        );

        let bridge = seen.links.iter_mut().find(|l| l.name == "lan").unwrap();
        bridge.ending.push("192.168.1.163".parse().unwrap());
        assert_eq!(networks(&os, &seen), Vec::<String>::new());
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

    #[test]
    fn a_port_with_other_vlans_a_bridge_that_doesnt_filter_and_a_missing_vlan_device_differ() {
        let (_, mut seen) = recorded();
        let mut trunked = desired(Some(1), &[2]);
        trunked.networks.groups = vec![wrenway_hal::GroupNetwork {
            id: "home".into(),
            address: "192.168.42.1".into(),
            prefix: 24,
            vlan: Some(10),
        }];
        trunked.networks.trunks = vec![2];
        let os = render(&trunked, &ports()).unwrap();
        seen.files = os.networkd.files.clone();
        seen.links.iter_mut().find(|l| l.name == "lan").unwrap().ipv4.push(("192.168.42.1".parse().unwrap(), 24));
        seen.vlan_filtering = false;

        let mislaid = vlans(&os, &seen);

        assert_eq!(
            mislaid,
            [
                ("lan".to_string(), "the bridge lan doesn't filter by VLAN".to_string()),
                ("lan".to_string(), "lan carries 1 (PVID, untagged), not 1 (PVID, untagged), 10".to_string()),
                ("wp2".to_string(), "wp2 carries 1 (PVID, untagged), not 1 (PVID, untagged), 10".to_string()),
                ("lan".to_string(), "there is no VLAN device lan.10".to_string()),
            ]
        );
        seen.vlan_filtering = true;
        let carried = ip::bridge_vlans(include_str!("../../testdata/bridge-vlan.json")).unwrap();
        seen.vlans = carried
            .into_iter()
            .map(|(link, vlans)| (link, vlans.into_iter().filter(|v| v.vlan != 20).collect()))
            .collect();
        let mut device = seen.links.iter().find(|l| l.name == "wp3").unwrap().clone();
        (device.name, device.master, device.ipv4) =
            ("lan.10".into(), None, vec![("192.168.42.1".parse().unwrap(), 24)]);
        seen.links.push(device);
        let mut networkd = seen.networkd[0].clone();
        networkd.name = "lan.10".into();
        networkd.state = "configured".into();
        networkd.network_file = Some(format!("{DIRECTORY}/11-wrenway-lan.10.network"));
        seen.networkd.push(networkd);
        assert_eq!(networks(&os, &seen), Vec::<String>::new());
    }

    #[test]
    fn the_vlans_a_port_no_longer_carries_are_extra_and_vlan_1_never_is() {
        let (os, mut seen) = recorded();
        seen.vlans = ip::bridge_vlans(include_str!("../../testdata/bridge-vlan.json")).unwrap();

        assert_eq!(
            extra_vlans(&os, &seen),
            [("lan".to_string(), 10), ("lan".to_string(), 20), ("wp2".to_string(), 10), ("wp2".to_string(), 20)],
            "no group VLAN here, and wp3 isn't in the bridge"
        );
    }
}
