//! dnsmasq's configuration: the DHCP server on the LAN bridge and the group VLANs' devices, and
//! nothing else.
//!
//! dnsmasq runs as `wrenway-dnsmasq.service` (the image's unit), which reads only this file and the
//! hosts file it names ([`HOSTS`]). Its shape is locked down: DHCPv4 only, with DNS off (`port=0`,
//! Unbound is the resolver), and none of DHCPv6, relay, TFTP, leasequery or `dhcp-script`. Those are
//! where every 2026 dnsmasq CVE was (`research/dns-resolver-and-dnsmasq`). Lease events go out on
//! D-Bus (`enable-dbus`) instead of a script, and the leases are kept at Debian's path on `/var`, so
//! they survive a reboot. A renewal goes out too (`script-on-renewal`, which gates D-Bus's
//! `DhcpLeaseUpdated` as it does the script's `old`: dnsmasq 2.91, `lease.c`, `do_script_run`);
//! without it dnsmasq tells only a new lease, a changed one, and every lease again each time it
//! starts or reads its hosts again on SIGHUP ([`crate::leases`] tells those apart). It logs each
//! DHCP exchange to syslog, so to the journal, as it does unless told otherwise (no `quiet-dhcp`,
//! no `log-facility`): every request with the answer to it, a lease (`DHCPACK`) or a refusal
//! (`DHCPNAK`, with why), by hardware address and interface.
//!
//! It serves the rest of the LAN subnet, around the appliance's own address, for as long as the
//! DHCP area says (dnsmasq's normal hour when it says nothing). It names the appliance as the
//! router and the DNS server, at its address in the subnet a device is served from (`0.0.0.0`,
//! which dnsmasq takes for its own address there). It is authoritative on the LAN, so a device that
//! asks for an address from before a move of the LAN subnet, or from another network, is told no at
//! once, and asks again.
//!
//! **The group subnets** share the bridge with the LAN subnet, each a secondary address of it, so one
//! dnsmasq serves them all and picks the range by tags (dnsmasq(8), "The tag system"): each device
//! the DHCP area lists is a line of the hosts file, which sets its group's tag (`group-<id>`), or
//! `lan-subnet` for one served from the LAN subnet (one of the group whose subnet is the LAN subnet,
//! or of a group with no subnet of its own); a host that matches a line is `known` to dnsmasq. Each
//! group subnet's range goes with its tag, and the LAN subnet's with `lan-subnet`.
//!
//! **A newcomer**, a device the DHCP area lists in no group, isn't `known`: the range of the subnet
//! that serves newcomers goes to a device that isn't (`tag:!known`), the newcomers' group's when the
//! DHCP area names one with a subnet of its own (Untrusted's from Activate on, #206), else the LAN
//! subnet's. So from Activate on a device the core hasn't placed yet gets its very first address in
//! Untrusted's subnet, never in Home's.
//!
//! **A group VLAN's device** holds the appliance's address in its group's subnet, so a request that
//! comes in on it can only be served from that subnet; dnsmasq tags each request with the interface
//! it came in on, and the group subnet's range goes with that tag too (`tag:lan.<id>`). So a device
//! on a group VLAN gets its address in the VLAN's group's subnet whatever its hardware address: the
//! switch or the access point put it there.
//!
//! dnsmasq reads the configuration only when it starts, so the group subnets and VLANs, which
//! change seldom, restart it; the hosts file, which changes with every move between groups, it reads
//! again on SIGHUP.
//!
//! **A device that moved is told no** when it asks to renew an address it may no longer have: each
//! range is only for its tag, so dnsmasq finds no range of the device's for its old address and
//! sends a DHCPNAK, at once, being authoritative. That holds for a device moved from one group to
//! another, for one served from a group subnet that still holds an address from the LAN subnet, and
//! for a newcomer that holds one from the LAN subnet once newcomers are served from a group subnet
//! (Activate). It then asks again and gets one where it is served now.
//!
//! **The refusal names the server the lease came from.** Each subnet served (the LAN subnet, each
//! group subnet) also has a range for every device that hands out nothing (`static`, with no tag),
//! so dnsmasq finds that subnet for the old address and refuses it there ("address not
//! available"), naming the appliance's address in that subnet as the server. Without it dnsmasq
//! finds no subnet ("wrong network") and names the bridge's first address, the LAN subnet's, which
//! a client that checks the server identifier ignores, as systemd-networkd's and busybox's do
//! (#187). dnsmasq broadcasts every refusal to a device on its own link, and the kernel sends a
//! broadcast from the bridge's first address, so that stays the refusal's source.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use wrenway_hal::Dhcp;

use super::{
    BRIDGE,
    networkd::{Lan, Vlan, vlan_interface},
    nftables::hardware_address,
};

/// The configuration file, in the HAL's runtime directory, as the unit names it.
pub const CONFIG: &str = "/run/wrenway-hal/dnsmasq.conf";

/// The hosts file: the devices served from their group's subnet, which dnsmasq reads again on SIGHUP.
pub const HOSTS: &str = "/run/wrenway-hal/dnsmasq.hosts";

/// The lease file: Debian's path, on `/var`.
pub const LEASE_FILE: &str = "/var/lib/misc/dnsmasq.leases";

/// The image's unit that runs dnsmasq. The HAL starts it through PID 1; it isn't tied to the HAL.
pub const UNIT: &str = "wrenway-dnsmasq.service";

/// The tag dnsmasq sets on a host that matches a line of the hosts file: one the DHCP area lists in a
/// group. A host without it is a newcomer.
const KNOWN: &str = "known";

/// The tag the hosts file sets on a device served from the LAN subnet by name. Neither a group's tag
/// (`group-<id>`) nor an interface's, which dnsmasq sets too (`lan`, `lan.<id>`).
const LAN_SUBNET: &str = "lan-subnet";

/// How long dnsmasq's leases last, in seconds: on the LAN subnet and on a group subnet. `None`
/// leaves it to dnsmasq (an hour). `t1_t2` optionally overrides DHCP options 58 (T1 renewal) and
/// 59 (T2 rebinding) in seconds for the behaviour suite; the image never sets them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Leases {
    pub lan: Option<u32>,
    pub group: Option<u32>,
    pub t1_t2: Option<(u32, u32)>,
}

/// Optional DHCP T1 renewal and T2 rebinding times, in seconds, for the behaviour suite. The image
/// never sets them.
pub const T1_VARIABLE: &str = "WRENWAY_HAL_DHCP_T1";
pub const T2_VARIABLE: &str = "WRENWAY_HAL_DHCP_T2";

/// Parses `t1` and `t2` as positive seconds with `t1 < t2`; `None` when either is unset or invalid.
pub fn t1_t2(t1: Option<&str>, t2: Option<&str>) -> Option<(u32, u32)> {
    let t1 = t1?.trim().parse::<u32>().ok()?;
    let t2 = t2?.trim().parse::<u32>().ok()?;
    (t1 > 0 && t1 < t2).then_some((t1, t2))
}

/// The shortest lease dnsmasq hands out, in seconds.
pub const SHORTEST_LEASE: u32 = 120;

impl Leases {
    /// The lease times the DHCP area names. Refuses one shorter than dnsmasq hands out
    /// ([`SHORTEST_LEASE`]).
    pub fn of(dhcp: &Dhcp) -> Result<Leases, String> {
        for (subnet, seconds) in
            [("the LAN subnet", dhcp.lan_lease_seconds), ("a group subnet", dhcp.group_lease_seconds)]
        {
            if let Some(seconds) = seconds.filter(|s| *s < SHORTEST_LEASE) {
                return Err(format!("a lease of {seconds} s on {subnet} is shorter than {SHORTEST_LEASE} s"));
            }
        }
        Ok(Leases { lan: dhcp.lan_lease_seconds, group: dhcp.group_lease_seconds, t1_t2: None })
    }
}

/// Where the DHCP server answers nobody, before Activate, while another DHCP server is heard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Quiet {
    /// It answers everyone it serves.
    #[default]
    No,
    /// It answers nobody on the bridge untagged and still serves the group VLANs: another DHCP
    /// server hands out addresses on the LAN (#318).
    Untagged,
    /// It answers nobody at all, on the bridge or on any group VLAN: another DHCP server answers on a
    /// VLAN the appliance uses, so the box is likely plugged into someone else's network (#319).
    Everywhere,
}

impl Quiet {
    /// Where the DHCP area has the server answer nobody.
    pub fn of(dhcp: &Dhcp) -> Quiet {
        match (dhcp.quiet_everywhere, dhcp.quiet_untagged) {
            (true, _) => Quiet::Everywhere,
            (false, true) => Quiet::Untagged,
            (false, false) => Quiet::No,
        }
    }
}

/// The configuration for the LAN at `lan` (a prefix from 1 to 30, as the renderer checks first),
/// the group subnets in `groups` and the group VLANs in `vlans`, each with its group's id, serving a
/// newcomer from `newcomers`, one of the group subnets, or from the LAN subnet when it is none, with
/// leases lasting `leases` (a group VLAN's as its group subnet's, a newcomer's as its subnet's), and
/// answering nobody where `quiet` says: before Activate, while another DHCP server hands out
/// addresses on the LAN (#318), or on a VLAN the appliance uses (#319). A quiet interface keeps its
/// ranges, so the leases it handed out stand and nobody moves.
pub fn config(
    lan: &Lan,
    groups: &[(String, Lan)],
    vlans: &[(String, Vlan)],
    newcomers: Option<&Lan>,
    leases: Leases,
    quiet: Quiet,
) -> String {
    let mut text = String::from(
        "# Written by the Wrenway HAL: the DHCP server on the LAN bridge and the group VLANs. Anything\n\
         # else here is drift, which the HAL puts back.\n",
    );
    text.push_str(&format!("port=0\ninterface={BRIDGE}\n"));
    if quiet != Quiet::No {
        text.push_str(&format!("no-dhcp-interface={BRIDGE}\n"));
    }
    for (_, vlan) in vlans {
        text.push_str(&format!("interface={}\n", vlan_interface(vlan.id)));
        if quiet == Quiet::Everywhere {
            text.push_str(&format!("no-dhcp-interface={}\n", vlan_interface(vlan.id)));
        }
    }
    // The LAN subnet, for a device the hosts file names as served from it.
    for range in ranges(lan, leases.lan) {
        text.push_str(&format!("dhcp-range=tag:{LAN_SUBNET},{range}\n"));
    }
    // A newcomer, a device the hosts file doesn't name.
    let (subnet, lease) = newcomers.map_or((lan, leases.lan), |group| (group, leases.group));
    for range in ranges(subnet, lease) {
        text.push_str(&format!("dhcp-range=tag:!{KNOWN},{range}\n"));
    }
    // The appliance, at its address in the subnet the device is served from.
    text.push_str("dhcp-option=option:router,0.0.0.0\ndhcp-option=option:dns-server,0.0.0.0\n");
    if let Some((t1, t2)) = leases.t1_t2 {
        text.push_str(&format!("dhcp-option=option:T1,{t1}\ndhcp-option=option:T2,{t2}\n"));
    }
    for (id, group) in groups {
        for range in ranges(group, leases.group) {
            text.push_str(&format!("dhcp-range=tag:{},{range}\n", tag(id)));
        }
    }
    for (_, vlan) in vlans {
        for range in ranges(&vlan.address, leases.group) {
            text.push_str(&format!("dhcp-range=tag:{},{range}\n", vlan_interface(vlan.id)));
        }
    }
    // Each subnet once more, handing out nothing, so a refusal there names the appliance there.
    let subnets =
        std::iter::once(lan).chain(groups.iter().map(|(_, g)| g)).chain(vlans.iter().map(|(_, v)| &v.address));
    let mut refused = BTreeSet::new();
    for subnet in subnets {
        let (network, netmask) = network(subnet);
        if refused.insert(network) {
            text.push_str(&format!("dhcp-range={network},static,{netmask}\n"));
        }
    }
    text.push_str(&format!(
        "dhcp-authoritative\n\
         dhcp-hostsfile={HOSTS}\n\
         dhcp-leasefile={LEASE_FILE}\n\
         enable-dbus\n\
         script-on-renewal\n\
         pid-file=\n"
    ));
    text
}

/// The configuration `text` for a dnsmasq built without D-Bus, as OpenWrt's is, which refuses to start
/// when asked for it. The HAL follows the lease file there ([`crate::openwrt::leases`]).
pub fn without_dbus(text: &str) -> String {
    let kept = text.lines().filter(|line| !["enable-dbus", "script-on-renewal"].contains(line));
    kept.map(|line| format!("{line}\n")).collect()
}

/// The rest of the subnet `lan` is the appliance's address in: before that address, and after it,
/// each as `first,last,netmask`, and `,seconds` when a lease lasts `lease`.
fn ranges(lan: &Lan, lease: Option<u32>) -> Vec<String> {
    let (network, netmask) = network(lan);
    let (network, mask) = (u32::from(network), u32::from(netmask));
    let (first, last) = (network + 1, (network | !mask) - 1);
    let me = u32::from(lan.address);
    [(first, me.saturating_sub(1)), (me.saturating_add(1), last)]
        .into_iter()
        .filter(|(from, to)| from <= to)
        .map(|(from, to)| {
            let lease = lease.map(|seconds| format!(",{seconds}")).unwrap_or_default();
            format!("{},{},{netmask}{lease}", Ipv4Addr::from(from), Ipv4Addr::from(to))
        })
        .collect()
}

/// The subnet the appliance's address `lan` is in: its network address and its netmask.
fn network(lan: &Lan) -> (Ipv4Addr, Ipv4Addr) {
    let mask = u32::MAX << (32 - lan.prefix);
    (Ipv4Addr::from(u32::from(lan.address) & mask), Ipv4Addr::from(mask))
}

/// The tag of the group `id`'s devices and its subnet.
fn tag(id: &str) -> String {
    format!("group-{id}")
}

/// Whether `id` can be a tag: dnsmasq's lines are split at commas, so only letters, digits, `_` and
/// `-` are taken.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The hosts file for `dhcp`: a line per device of each of its groups, setting the group's tag when
/// the group has a subnet of its own (`served`, by id), and `lan-subnet` otherwise: a device of the
/// group whose subnet is the LAN subnet, or of a group with none, is served from the LAN subnet. A
/// device in no group isn't named: it is a newcomer. A device with a reserved address has it at the end
/// of its line (#496): dnsmasq hands it to nobody else, and refuses to renew it for whoever holds it.
/// One kept for nobody has a line of its own, for a client id no device gives.
/// Refuses a hardware address that isn't one, or one in two groups, a reserved address that isn't one,
/// and one for a device in no group, for two devices, or a second for one device.
pub fn hosts(dhcp: &Dhcp, served: &BTreeSet<&str>) -> Result<String, String> {
    let mut text = String::from(
        "# Written by the Wrenway HAL: the devices the DHCP server serves from their access group's\n\
         # subnet, or from the LAN subnet. Anything else here is drift, which the HAL puts back.\n",
    );
    let mut reserved = BTreeMap::new();
    let mut taken = BTreeSet::new();
    let mut held = Vec::new();
    for reservation in &dhcp.reserved {
        let address = &reservation.ip_address;
        let address: Ipv4Addr = address.parse().map_err(|_| format!("{address:?} isn't an IPv4 address"))?;
        if !taken.insert(address) {
            return Err(format!("the DHCP area reserves {address} twice"));
        }
        let Some(device) = &reservation.hardware_address else {
            held.push(address);
            continue;
        };
        let device = hardware_address(device)?;
        if reserved.insert(device.clone(), address).is_some() {
            return Err(format!("the DHCP area reserves two addresses for {device}"));
        }
    }
    let mut named = BTreeSet::new();
    for group in &dhcp.groups {
        let tag = match served.contains(group.id.as_str()) {
            true => tag(&group.id),
            false => LAN_SUBNET.to_string(),
        };
        for device in &group.devices {
            let address = hardware_address(device)?;
            if !named.insert(address.clone()) {
                return Err(format!("the DHCP area serves {address} from two groups"));
            }
            let reserved = reserved.remove(&address).map(|ip| format!(",{ip}")).unwrap_or_default();
            text.push_str(&format!("{address},set:{tag}{reserved}\n"));
        }
    }
    if let Some(device) = reserved.keys().next() {
        return Err(format!("the DHCP area reserves an address for {device}, which is in no group"));
    }
    for address in held {
        text.push_str(&format!("id:wrenway-holds-{address},{address}\n"));
    }
    Ok(text)
}

/// Each setting in a dnsmasq configuration: (key, value), in order, without comments or blank
/// lines. A key alone (`enable-dbus`) has an empty value.
pub fn settings(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (key, value) = line.split_once('=').unwrap_or((line, ""));
            (key.trim().to_string(), value.trim().to_string())
        })
        .collect()
}

/// Each line of a hosts file, without comments or blank lines.
pub fn host_lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect()
}

/// Whether serving `rendered` where dnsmasq served `on_disk` moves the LAN: the range it hands out
/// from the LAN subnet is another, which it is whenever the subnet or the appliance's address in it
/// is. A lease from before then names addresses a device can no longer use. With no file before,
/// dnsmasq has served nobody since the box booted, so nothing moves. The group subnets and VLANs
/// aren't the LAN: a new one moves nobody, since nobody was served from it. Nor does a new lease
/// time: a device keeps its address, nor where newcomers are served from (Activate, #206). A range
/// that hands out nothing (`static`) is no range here. The LAN's range is the one for `lan-subnet`; a
/// file from before newcomers (#206) has none, and its LAN range is the one for a device that isn't
/// `known`, or the one with no tag from before group subnets.
pub fn moves(on_disk: Option<&str>, rendered: &str) -> bool {
    let lan = |text: &str| -> Vec<String> {
        let handing_out: Vec<String> = settings(text)
            .into_iter()
            .filter(|(key, value)| key == "dhcp-range" && !value.split(',').any(|part| part == "static"))
            .map(|(_, value)| value)
            .collect();
        let (named, unknown) = (format!("tag:{LAN_SUBNET},"), format!("tag:!{KNOWN},"));
        let ranges: Vec<&str> = match handing_out.iter().any(|value| value.starts_with(&named)) {
            true => handing_out.iter().filter_map(|value| value.strip_prefix(&named)).collect(),
            false => handing_out
                .iter()
                .filter_map(|value| {
                    value.strip_prefix(&unknown).or((!value.starts_with("tag:")).then_some(value.as_str()))
                })
                .collect(),
        };
        // first,last,netmask, without the lease time after them.
        ranges.iter().map(|range| range.split(',').take(3).collect::<Vec<_>>().join(",")).collect()
    };
    on_disk.is_some_and(|before| lan(before) != lan(rendered))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subnet(address: &str, prefix: u8) -> Lan {
        Lan { address: address.parse().unwrap(), prefix }
    }

    fn lan(address: &str, prefix: u8) -> String {
        config(&subnet(address, prefix), &[], &[], None, Leases::default(), Quiet::No)
    }

    /// The LAN at 192.168.37.1, with Home's subnet at 192.168.42.0/24 and Visitors' at 192.168.43.0/24, and
    /// Home's VLAN 10.
    fn with_groups() -> String {
        let groups =
            [("home".to_string(), subnet("192.168.42.1", 24)), ("visitors".to_string(), subnet("192.168.43.1", 24))];
        let vlans = [("home".to_string(), Vlan { id: 10, address: subnet("192.168.42.1", 24) })];
        config(&subnet("192.168.37.1", 24), &groups, &vlans, None, Leases::default(), Quiet::No)
    }

    fn values<'a>(settings: &'a [(String, String)], key: &str) -> Vec<&'a str> {
        settings.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    /// The ranges dnsmasq hands addresses out from: every `dhcp-range` but the `static` ones.
    fn handing_out(settings: &[(String, String)]) -> Vec<&str> {
        values(settings, "dhcp-range").into_iter().filter(|v| !v.contains(",static,")).collect()
    }

    /// The ranges that hand out nothing, for refusing an address in their subnet.
    fn refusing(settings: &[(String, String)]) -> Vec<&str> {
        values(settings, "dhcp-range").into_iter().filter(|v| v.contains(",static,")).collect()
    }

    #[test]
    fn it_serves_the_rest_of_the_lan_subnet_on_the_bridge_naming_the_appliance_there_the_router() {
        let settings = settings(&lan("192.168.37.1", 24));

        assert_eq!(values(&settings, "interface"), ["lan"]);
        assert_eq!(
            handing_out(&settings),
            [
                "tag:lan-subnet,192.168.37.2,192.168.37.254,255.255.255.0",
                "tag:!known,192.168.37.2,192.168.37.254,255.255.255.0"
            ],
            "to a device served from it by name, and to a newcomer"
        );
        assert_eq!(values(&settings, "dhcp-option"), ["option:router,0.0.0.0", "option:dns-server,0.0.0.0"]);
        assert_eq!(values(&settings, "dhcp-leasefile"), ["/var/lib/misc/dnsmasq.leases"]);
    }

    #[test]
    fn a_dnsmasq_without_d_bus_isnt_asked_for_it_and_serves_the_same() {
        let text = lan("192.168.37.1", 24);

        let (before, after) = (settings(&text), settings(&without_dbus(&text)));

        let gone: Vec<&str> = before.iter().filter(|s| !after.contains(s)).map(|(k, _)| k.as_str()).collect();
        assert_eq!(gone, ["enable-dbus", "script-on-renewal"]);
        assert_eq!(before.len(), after.len() + 2);
    }

    #[test]
    fn an_appliance_address_inside_the_subnet_splits_the_range_around_it() {
        let settings = settings(&lan("10.1.2.100", 24));

        assert_eq!(
            handing_out(&settings),
            [
                "tag:lan-subnet,10.1.2.1,10.1.2.99,255.255.255.0",
                "tag:lan-subnet,10.1.2.101,10.1.2.254,255.255.255.0",
                "tag:!known,10.1.2.1,10.1.2.99,255.255.255.0",
                "tag:!known,10.1.2.101,10.1.2.254,255.255.255.0"
            ]
        );
    }

    #[test]
    fn the_smallest_subnet_leaves_one_address_to_hand_out() {
        let settings = settings(&lan("192.0.2.1", 30));

        assert_eq!(
            handing_out(&settings),
            ["tag:lan-subnet,192.0.2.2,192.0.2.2,255.255.255.252", "tag:!known,192.0.2.2,192.0.2.2,255.255.255.252"]
        );
    }

    /// The locked shape: DHCPv4 only, with no DNS, and none of what 2026's CVEs were in. Renewals go
    /// out on D-Bus (`script-on-renewal`), which runs no script: none is named.
    #[test]
    fn it_is_dhcpv4_only_with_no_dns_dhcpv6_relay_tftp_leasequery_or_script() {
        // A key, or a part of every key, that would turn one of them on (or read another file).
        let forbidden = ["relay", "tftp", "dhcp-boot", "pxe", "leasequery", "script", "enable-ra", "6", "conf-"];
        for written in [lan("192.168.37.1", 24), lan("10.1.2.100", 8), lan("192.0.2.1", 30), with_groups()] {
            let settings = settings(&written);

            assert_eq!(values(&settings, "port"), ["0"], "DNS is off");
            assert_eq!(values(&settings, "script-on-renewal"), [""], "a renewal is signalled");
            for (key, value) in settings.iter().filter(|(key, _)| key != "script-on-renewal") {
                assert!(!forbidden.iter().any(|f| key.contains(f)), "{key}={value} in:\n{written}");
                assert!(!value.contains("::") && !value.contains("option6:"), "{key}={value} in:\n{written}");
            }
        }
    }

    /// So that dnsmasq refuses an address from a subnet the device is no longer served from in that
    /// subnet's own name: its server identifier is the appliance's address there (#187).
    #[test]
    fn each_subnet_has_a_range_for_everyone_that_hands_out_nothing_once() {
        assert_eq!(refusing(&settings(&lan("10.1.2.100", 24))), ["10.1.2.0,static,255.255.255.0"]);
        assert_eq!(refusing(&settings(&lan("192.0.2.1", 30))), ["192.0.2.0,static,255.255.255.252"]);
        assert_eq!(
            refusing(&settings(&with_groups())),
            [
                "192.168.37.0,static,255.255.255.0",
                "192.168.42.0,static,255.255.255.0",
                "192.168.43.0,static,255.255.255.0"
            ],
            "Home's VLAN is Home's subnet, so it isn't there twice"
        );
    }

    /// Every DHCP exchange reaches the platform's log: dnsmasq logs each to syslog by itself (#186).
    #[test]
    fn it_logs_each_dhcp_exchange_to_syslog() {
        for written in [lan("192.168.37.1", 24), with_groups()] {
            let settings = settings(&written);

            assert!(!settings.iter().any(|(key, _)| key == "quiet-dhcp" || key == "log-facility"), "{written}");
        }
    }

    #[test]
    fn comments_and_blank_lines_say_nothing() {
        let written = lan("192.168.37.1", 24);

        assert_eq!(settings(&format!("# a note\n\n{written}")), settings(&written));
        assert_ne!(settings(&format!("{written}dhcp-script=/bin/true\n")), settings(&written));
    }

    #[test]
    fn each_group_subnet_is_served_to_its_groups_tag_and_its_vlan_and_the_lan_to_its_own_and_newcomers() {
        let settings = settings(&with_groups());

        assert_eq!(values(&settings, "interface"), ["lan", "lan.10"]);
        assert_eq!(
            handing_out(&settings),
            [
                "tag:lan-subnet,192.168.37.2,192.168.37.254,255.255.255.0",
                "tag:!known,192.168.37.2,192.168.37.254,255.255.255.0",
                "tag:group-home,192.168.42.2,192.168.42.254,255.255.255.0",
                "tag:group-visitors,192.168.43.2,192.168.43.254,255.255.255.0",
                "tag:lan.10,192.168.42.2,192.168.42.254,255.255.255.0",
            ]
        );
        assert_eq!(
            values(&settings, "dhcp-option"),
            ["option:router,0.0.0.0", "option:dns-server,0.0.0.0"],
            "the appliance, wherever the device is served from"
        );
        assert_eq!(values(&settings, "dhcp-hostsfile"), ["/run/wrenway-hal/dnsmasq.hosts"]);
        assert!(values(&settings, "no-dhcp-interface").is_empty());
    }

    #[test]
    fn quiet_untagged_it_serves_nobody_on_the_bridge_and_still_serves_each_group_vlan() {
        let groups = [("home".to_string(), subnet("192.168.42.1", 24))];
        let vlans = [("home".to_string(), Vlan { id: 10, address: subnet("192.168.42.1", 24) })];
        let quiet = config(&subnet("192.168.37.1", 24), &groups, &vlans, None, Leases::default(), Quiet::Untagged);
        let settings = settings(&quiet);

        assert_eq!(values(&settings, "interface"), ["lan", "lan.10"]);
        assert_eq!(values(&settings, "no-dhcp-interface"), ["lan"]);
        assert!(handing_out(&settings).contains(&"tag:lan.10,192.168.42.2,192.168.42.254,255.255.255.0"));
        let serving = config(&subnet("192.168.37.1", 24), &groups, &vlans, None, Leases::default(), Quiet::No);
        assert!(!moves(Some(&serving), &quiet), "nobody moves while the box is quiet");
    }

    #[test]
    fn quiet_everywhere_it_serves_nobody_on_the_bridge_or_on_any_group_vlan_and_nobody_moves() {
        let groups = [("home".to_string(), subnet("192.168.42.1", 24))];
        let vlans = [
            ("home".to_string(), Vlan { id: 10, address: subnet("192.168.42.1", 24) }),
            ("infrastructure".to_string(), Vlan { id: 99, address: subnet("192.168.99.1", 24) }),
        ];
        let quiet = config(&subnet("192.168.37.1", 24), &groups, &vlans, None, Leases::default(), Quiet::Everywhere);
        let settings = settings(&quiet);

        assert_eq!(values(&settings, "interface"), ["lan", "lan.10", "lan.99"]);
        assert_eq!(values(&settings, "no-dhcp-interface"), ["lan", "lan.10", "lan.99"]);
        let serving = config(&subnet("192.168.37.1", 24), &groups, &vlans, None, Leases::default(), Quiet::No);
        assert!(!moves(Some(&serving), &quiet) && !moves(Some(&quiet), &serving), "nobody moves either way");
    }

    #[test]
    fn leases_last_as_long_as_the_dhcp_area_says_on_the_lan_subnet_and_on_each_group_subnet() {
        let groups = [("home".to_string(), subnet("192.168.42.1", 24))];
        let written = config(
            &subnet("192.168.37.1", 24),
            &groups,
            &[],
            None,
            Leases { lan: Some(120), group: Some(600), ..Leases::default() },
            Quiet::No,
        );

        assert_eq!(
            handing_out(&settings(&written)),
            [
                "tag:lan-subnet,192.168.37.2,192.168.37.254,255.255.255.0,120",
                "tag:!known,192.168.37.2,192.168.37.254,255.255.255.0,120",
                "tag:group-home,192.168.42.2,192.168.42.254,255.255.255.0,600",
            ]
        );
    }

    #[test]
    fn a_lease_shorter_than_dnsmasq_hands_out_is_refused() {
        let area = |lan, group| Dhcp { lan_lease_seconds: lan, group_lease_seconds: group, ..Dhcp::default() };

        assert_eq!(
            Leases::of(&area(Some(120), Some(600))),
            Ok(Leases { lan: Some(120), group: Some(600), ..Leases::default() })
        );
        assert_eq!(Leases::of(&area(None, None)), Ok(Leases::default()));
        assert!(Leases::of(&area(Some(60), None)).is_err());
        assert!(Leases::of(&area(None, Some(0))).is_err());
    }

    #[test]
    fn a_new_lease_time_moves_nobody() {
        let before = lan("192.168.37.1", 24);
        let leasing = config(
            &subnet("192.168.37.1", 24),
            &[],
            &[],
            None,
            Leases { lan: Some(120), group: Some(600), ..Leases::default() },
            Quiet::No,
        );

        assert!(!moves(Some(&before), &leasing));
        assert!(moves(
            Some(&before),
            &config(
                &subnet("192.168.38.1", 24),
                &[],
                &[],
                None,
                Leases { lan: Some(120), group: None, ..Leases::default() },
                Quiet::No,
            )
        ));
    }

    fn dhcp(groups: &[(&str, &[&str])]) -> Dhcp {
        let groups = groups
            .iter()
            .map(|(id, devices)| wrenway_hal::DhcpGroup {
                id: id.to_string(),
                devices: devices.iter().map(|d| d.to_string()).collect(),
            })
            .collect();
        Dhcp { ports: vec![2], groups, ..Dhcp::default() }
    }

    #[test]
    fn the_hosts_file_sets_each_devices_group_tag_and_names_one_without_a_subnet_of_its_own_as_on_the_lan() {
        let area = dhcp(&[
            ("home", &["02:00:00:00:00:0A"]),
            ("visitors", &["02:00:00:00:00:02"]),
            ("garage", &["02:00:00:00:00:03"]),
        ]);

        let text = hosts(&area, &["home", "visitors"].into()).unwrap();

        assert_eq!(
            host_lines(&text),
            [
                "02:00:00:00:00:0a,set:group-home",
                "02:00:00:00:00:02,set:group-visitors",
                "02:00:00:00:00:03,set:lan-subnet"
            ]
        );
        assert_eq!(host_lines(&hosts(&Dhcp::default(), &BTreeSet::new()).unwrap()), Vec::<&str>::new());
    }

    #[test]
    fn a_hosts_file_with_a_bad_address_or_one_in_two_groups_is_refused() {
        let twice = dhcp(&[("home", &["02:00:00:00:00:01"]), ("visitors", &["02:00:00:00:00:01"])]);
        let bad = dhcp(&[("home", &["router"])]);

        assert!(hosts(&twice, &["home", "visitors"].into()).is_err());
        assert!(hosts(&bad, &["home"].into()).is_err());
    }

    #[test]
    fn a_new_group_subnet_moves_nobody_on_the_lan() {
        let before = lan("192.168.37.1", 24);

        assert!(!moves(Some(&before), &with_groups()), "the LAN stays");
        let only_unknown = before_newcomers(&before);
        assert!(!moves(Some(&only_unknown), &before), "a file from before newcomers (#206) is the same LAN");
        let untagged = only_unknown.replace("tag:!known,", "");
        assert!(!moves(Some(&untagged), &before), "a file from before group subnets is the same LAN");
        let unrefusing: String = before.lines().filter(|l| !l.contains(",static,")).map(|l| format!("{l}\n")).collect();
        assert!(!moves(Some(&unrefusing), &before), "a file from before the static ranges is the same LAN");
    }

    /// `text` as the HAL wrote it before newcomers (#206): the LAN subnet's range only for a device
    /// that isn't `known`, and none by name.
    fn before_newcomers(text: &str) -> String {
        text.lines().filter(|l| !l.contains("tag:lan-subnet,")).map(|l| format!("{l}\n")).collect()
    }

    #[test]
    fn a_reserved_address_ends_its_devices_line_whether_its_group_has_a_subnet_or_is_on_the_lan() {
        let (tablet, phone) = ("02:00:00:00:00:01", "02:00:00:00:00:02");
        let group = |id: &str, device: &str| wrenway_hal::DhcpGroup { id: id.into(), devices: vec![device.into()] };
        let reserved = |device: &str, address: &str| wrenway_hal::DhcpReservation {
            hardware_address: Some(device.into()),
            ip_address: address.into(),
        };
        let held = |address: &str| wrenway_hal::DhcpReservation { hardware_address: None, ip_address: address.into() };
        let area = |reserved| Dhcp {
            groups: vec![group("home", tablet), group("visitors", phone)],
            reserved,
            ..Dhcp::default()
        };
        let written = |reserved| hosts(&area(reserved), &["visitors"].into());

        let text = written(vec![reserved(tablet, "192.168.37.20"), reserved(phone, "192.168.43.20")]).unwrap();
        assert_eq!(
            host_lines(&text),
            [format!("{tablet},set:lan-subnet,192.168.37.20"), format!("{phone},set:group-visitors,192.168.43.20")]
        );
        let text = written(vec![held("192.168.43.21"), reserved(phone, "192.168.43.20")]).unwrap();
        assert_eq!(
            host_lines(&text),
            [
                format!("{tablet},set:lan-subnet"),
                format!("{phone},set:group-visitors,192.168.43.20"),
                "id:wrenway-holds-192.168.43.21,192.168.43.21".into(),
            ]
        );
        for refused in [
            vec![reserved(tablet, "192.168.37.20"), held("192.168.37.20")],
            vec![held("192.168.37.20,ignore")],
            vec![reserved(tablet, "192.168.37.20,ignore")],
            vec![reserved("02:00:00:00:00:09", "192.168.37.20")],
            vec![reserved(tablet, "192.168.37.20"), reserved(phone, "192.168.37.20")],
            vec![reserved(tablet, "192.168.37.20"), reserved(tablet, "192.168.37.21")],
        ] {
            assert!(written(refused.clone()).is_err(), "{refused:?}");
        }
    }

    /// The LAN at 192.168.37.1, as on a box set up since #203, where it is Home's subnet too, with
    /// Visitors' subnet at 192.168.43.0/24 and Untrusted's at 192.168.44.0/24, serving newcomers from
    /// Untrusted's, as from Activate on (#206).
    fn newcomers_in_untrusted(lan: &str) -> String {
        let untrusted = subnet("192.168.44.1", 24);
        let groups = [("visitors".to_string(), subnet("192.168.43.1", 24)), ("untrusted".to_string(), untrusted)];
        config(
            &subnet(lan, 24),
            &groups,
            &[],
            Some(&untrusted),
            Leases { lan: Some(120), group: Some(240), ..Leases::default() },
            Quiet::No,
        )
    }

    #[test]
    fn a_newcomer_is_served_from_the_newcomers_subnet_and_the_lan_only_to_a_device_named_there() {
        let settings = settings(&newcomers_in_untrusted("192.168.37.1"));

        assert_eq!(
            handing_out(&settings),
            [
                "tag:lan-subnet,192.168.37.2,192.168.37.254,255.255.255.0,120",
                "tag:!known,192.168.44.2,192.168.44.254,255.255.255.0,240",
                "tag:group-visitors,192.168.43.2,192.168.43.254,255.255.255.0,240",
                "tag:group-untrusted,192.168.44.2,192.168.44.254,255.255.255.0,240",
            ],
            "nobody unknown gets the LAN subnet"
        );
        assert_eq!(
            refusing(&settings),
            [
                "192.168.37.0,static,255.255.255.0",
                "192.168.43.0,static,255.255.255.0",
                "192.168.44.0,static,255.255.255.0"
            ],
            "a newcomer holding a LAN address is refused in the LAN subnet's name"
        );
    }

    #[test]
    fn serving_newcomers_from_a_group_subnet_moves_nobody_on_the_lan() {
        let activated = newcomers_in_untrusted("192.168.37.1");

        assert!(!moves(Some(&lan("192.168.37.1", 24)), &activated), "Activate");
        assert!(!moves(Some(&before_newcomers(&lan("192.168.37.1", 24))), &activated), "a file from before #206");
        assert!(!moves(Some(&activated), &activated));
        assert!(moves(Some(&activated), &newcomers_in_untrusted("192.168.38.1")), "another LAN subnet");
    }

    #[test]
    fn a_new_subnet_or_appliance_address_moves_the_lan_and_nothing_else_does() {
        let before = lan("192.168.37.1", 24);

        assert!(moves(Some(&before), &lan("10.1.2.1", 24)), "another subnet");
        assert!(moves(Some(&before), &lan("192.168.37.1", 23)), "another prefix");
        assert!(moves(Some(&before), &lan("192.168.37.2", 24)), "another address for the appliance");
        assert!(!moves(Some(&before), &before), "the same LAN");
        assert!(!moves(Some(&format!("# a note\n{before}dhcp-script=/bin/true\n")), &before), "drift, not a move");
        assert!(!moves(None, &before), "nobody was served since the box booted");
    }

    #[test]
    fn t1_and_t2_are_emitted_only_when_both_are_valid_and_ordered() {
        assert_eq!(t1_t2(None, None), None);
        assert_eq!(t1_t2(Some("6"), None), None);
        assert_eq!(t1_t2(Some("0"), Some("12")), None);
        assert_eq!(t1_t2(Some("12"), Some("12")), None);
        assert_eq!(t1_t2(Some("12"), Some("6")), None);
        assert_eq!(t1_t2(Some("6"), Some("12")), Some((6, 12)));

        let written = config(
            &subnet("192.168.37.1", 24),
            &[],
            &[],
            None,
            Leases { lan: Some(120), group: None, t1_t2: Some((6, 12)) },
            Quiet::No,
        );
        assert_eq!(
            values(&settings(&written), "dhcp-option"),
            ["option:router,0.0.0.0", "option:dns-server,0.0.0.0", "option:T1,6", "option:T2,12"]
        );
    }
}
