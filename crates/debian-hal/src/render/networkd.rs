//! networkd's files, as the HAL writes them into `/run/systemd/network/`: the LAN bridge, a VLAN
//! device on it per group VLAN, and one `.network` file per port whose interface has a name in this
//! run.
//!
//! - **The bridge** (`10-wrenway-lan.netdev` and `.network`) filters by VLAN (`VLANFiltering=`): the
//!   LAN is VLAN 1, untagged on every port in it, and the bridge itself carries every group VLAN
//!   tagged, up to the VLAN device on it. It holds the LAN address first, then the appliance's
//!   address in each group subnet, with or without carrier, for the devices served from their group
//!   subnet on the untagged LAN. The LAN address comes first, so it is the bridge's first address,
//!   which the firewall's captive redirect lands on.
//! - **A group VLAN's device** (`11-wrenway-lan.<id>.netdev` and `.network`, [`vlan_interface`])
//!   holds the appliance's address in the group's subnet too, without the subnet's route: the
//!   bridge's stays the subnet's, and the HAL routes each device it hears on the VLAN there by a
//!   route of its own ([`crate::host_routes`]), since one subnet is on both.
//! - **A served port** joins the bridge, configured without carrier too. A trunk, the port to a
//!   switch or an access point the core knows, carries every group VLAN tagged beside the LAN
//!   untagged; any other carries the LAN alone, so a tagged frame there reaches nothing.
//! - **Every other port** runs a DHCP client: its lease's routes go into a table of their own
//!   ([`super::TABLES`] + the port), which only the WAN's rule picks, and offers from the box's own
//!   DHCP server (at the LAN address) are denied, in case two of its ports meet on one switch.
//!
//! Every port is brought up, so carrier is seen, and has no IPv6 (it is off on the box). The bridge
//! and the VLAN devices are kept up (`ActivationPolicy=always-up`). Every port is only brought up: a
//! port with a DHCP client since `always-up` would keep its lease, and its address, after its cable
//! is pulled; a served port so that the HAL can drop its link for a moment when the LAN subnet moves
//! ([`crate::converge::bounce`]), which `always-up` would undo at once.
//! Ports are matched by their interface's name, the one it has now or last had ([`Port::name`]): a
//! port whose NIC is gone keeps its file, so networkd configures the new interface by itself when
//! the NIC comes back with that name.

use std::{collections::BTreeMap, fmt::Write, net::Ipv4Addr};

use super::{BRIDGE, TABLES};
use crate::ports::Port;

/// The directory networkd reads runtime files from. The HAL owns every file in it.
pub const DIRECTORY: &str = "/run/systemd/network";

/// The LAN, as the bridge holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lan {
    pub address: Ipv4Addr,
    pub prefix: u8,
}

/// A group VLAN as the bridge carries it: its ID, and the appliance's address in its group's subnet,
/// which its device holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vlan {
    pub id: u16,
    pub address: Lan,
}

/// The device of the group VLAN `id` on the bridge: `lan.<id>`, within the 15 characters an
/// interface's name may have for every ID.
pub fn vlan_interface(id: u16) -> String {
    format!("{BRIDGE}.{id}")
}

/// networkd's files, and what each link should be configured by.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Files {
    /// Each file's contents, by its name in [`DIRECTORY`].
    pub files: BTreeMap<String, String>,
    /// Each link networkd should configure (the bridge, each VLAN device, and every port with an
    /// interface now), by its interface's name.
    pub links: BTreeMap<String, Link>,
}

/// How networkd should configure one link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The `.network` file's name in [`DIRECTORY`].
    pub file: String,
    /// Whether it runs a DHCP client, which is still configuring while it has no lease.
    pub dhcp_client: bool,
}

/// The files for `lan`, the group subnets (`groups`) and the group VLANs (`vlans`), with each of
/// `ports` in the bridge when it is `served`, carrying every group VLAN tagged when it is a `trunk`
/// too.
pub fn files(
    lan: &Lan,
    groups: &[Lan],
    vlans: &[Vlan],
    ports: &[Port],
    served: impl Fn(&Port) -> bool,
    trunk: impl Fn(&Port) -> bool,
) -> Files {
    let mut out = Files::default();
    out.files.insert(
        format!("10-wrenway-{BRIDGE}.netdev"),
        format!("[NetDev]\nName={BRIDGE}\nKind=bridge\n\n[Bridge]\nVLANFiltering=yes\nDefaultPVID=1\n"),
    );
    let devices: String = vlans.iter().map(|v| format!("VLAN={}\n", vlan_interface(v.id))).collect();
    out.add(
        BRIDGE,
        format!("10-wrenway-{BRIDGE}.network"),
        false,
        format!(
            "{}[Network]\n{}{devices}{}{KEEP_HELD}{}",
            head(BRIDGE, LAN_UP),
            addresses(lan, groups),
            LAN_SIDE,
            tagged(vlans)
        ),
    );
    for vlan in vlans {
        let interface = vlan_interface(vlan.id);
        out.files.insert(
            format!("11-wrenway-{interface}.netdev"),
            format!("[NetDev]\nName={interface}\nKind=vlan\n\n[VLAN]\nId={}\n", vlan.id),
        );
        out.add(
            &interface,
            format!("11-wrenway-{interface}.network"),
            false,
            format!(
                "{}[Network]\n{LAN_SIDE}\n[Address]\nAddress={}/{}\nAddPrefixRoute=no\n",
                head(&interface, LAN_UP),
                vlan.address.address,
                vlan.address.prefix
            ),
        );
    }
    for port in ports {
        let Some(interface) = &port.name else { continue };
        let name = port_file(port.number);
        let (dhcp_client, text) = if served(port) {
            let vlans = if trunk(port) { tagged(vlans) } else { String::new() };
            (false, format!("{}[Network]\nBridge={BRIDGE}\n{LAN_SIDE}{vlans}", head(interface, UP)))
        } else {
            let mut text = format!("{}[Network]\nDHCP=ipv4\n{NO_IPV6}\n[DHCPv4]\n", head(interface, UP));
            let _ = write!(text, "RouteTable={}\nUseHostname=no\nDenyList={}\n", TABLES + port.number, lan.address);
            (true, text)
        };
        // A link networkd can configure only while it is there.
        if port.interface.is_some() {
            out.links.insert(interface.clone(), Link { file: name.clone(), dhcp_client });
        }
        out.files.insert(name, text);
    }
    out
}

/// The bridge's `Address=` lines: the LAN's, then each group subnet's.
fn addresses(lan: &Lan, groups: &[Lan]) -> String {
    std::iter::once(lan).chain(groups).map(|l| format!("Address={}/{}\n", l.address, l.prefix)).collect()
}

/// A `[BridgeVLAN]` section per group VLAN: carried tagged, beside VLAN 1, untagged as the bridge's
/// default.
fn tagged(vlans: &[Vlan]) -> String {
    vlans.iter().map(|v| format!("\n[BridgeVLAN]\nVLAN={}\n", v.id)).collect()
}

/// The name of port `number`'s `.network` file.
pub fn port_file(number: u32) -> String {
    format!("20-wrenway-port-{number}.network")
}

impl Files {
    fn add(&mut self, interface: &str, file: String, dhcp_client: bool, text: String) {
        self.links.insert(interface.into(), Link { file: file.clone(), dhcp_client });
        self.files.insert(file, text);
    }
}

/// The start of a link's `.network` file: which link, and how it is kept up.
fn head(interface: &str, policy: &str) -> String {
    format!("[Match]\nName={interface}\n\n[Link]\nActivationPolicy={policy}\n\n")
}

/// The bridge: up, and brought up again whatever happens.
const LAN_UP: &str = "always-up";

/// A port: brought up. (`always-up` would imply `IgnoreCarrierLoss=yes` for a DHCP client, and
/// would bring a served port up again while the HAL drops its link.)
const UP: &str = "up";

/// No IPv6 on any link: it is off on the box.
const NO_IPV6: &str = "LinkLocalAddressing=no\nIPv6AcceptRA=no\n";

/// The bridge and the ports in it: configured with or without carrier, without IPv6.
const LAN_SIDE: &str = "ConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n";

/// The bridge keeps an address that ends, as a lease's does, when networkd configures it again: one
/// the HAL holds in another DHCP server's range before Activate (#318, [`crate::holding`]).
const KEEP_HELD: &str = "KeepConfiguration=dhcp\n";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::ports;

    fn lan() -> Lan {
        Lan { address: "192.168.37.1".parse().unwrap(), prefix: 24 }
    }

    #[test]
    fn the_bridge_holds_the_lan_address_with_or_without_carrier() {
        let files = files(&lan(), &[], &[], &ports(), |_| false, |_| false);

        assert_eq!(
            files.files["10-wrenway-lan.netdev"],
            "[NetDev]\nName=lan\nKind=bridge\n\n[Bridge]\nVLANFiltering=yes\nDefaultPVID=1\n"
        );
        assert_eq!(
            files.files["10-wrenway-lan.network"],
            "[Match]\nName=lan\n\n[Link]\nActivationPolicy=always-up\n\n\
             [Network]\nAddress=192.168.37.1/24\nConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\nKeepConfiguration=dhcp\n"
        );
        assert_eq!(files.links["lan"], Link { file: "10-wrenway-lan.network".into(), dhcp_client: false });
    }

    #[test]
    fn the_bridge_holds_the_lan_address_first_then_the_appliances_address_in_each_group_subnet() {
        let groups = [
            Lan { address: "192.168.42.1".parse().unwrap(), prefix: 24 },
            Lan { address: "192.168.43.1".parse().unwrap(), prefix: 24 },
        ];

        let files = files(&lan(), &groups, &[], &ports(), |_| false, |_| false);

        assert!(
            files.files["10-wrenway-lan.network"]
                .contains("[Network]\nAddress=192.168.37.1/24\nAddress=192.168.42.1/24\nAddress=192.168.43.1/24\n"),
            "{}",
            files.files["10-wrenway-lan.network"]
        );
    }

    #[test]
    fn a_served_port_joins_the_bridge_brought_up_and_configured_without_carrier() {
        let files = files(&lan(), &[], &[], &ports(), |p| p.number == 2, |_| false);

        assert_eq!(
            files.files["20-wrenway-port-2.network"],
            "[Match]\nName=wp2\n\n[Link]\nActivationPolicy=up\n\n\
             [Network]\nBridge=lan\nConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n"
        );
        assert_eq!(files.links["wp2"], Link { file: "20-wrenway-port-2.network".into(), dhcp_client: false });
    }

    #[test]
    fn every_other_port_runs_a_dhcp_client_with_its_lease_in_its_own_table_denying_the_boxs_own_server() {
        let files = files(&lan(), &[], &[], &ports(), |p| p.number == 2, |_| false);

        assert_eq!(
            files.files["20-wrenway-port-3.network"],
            "[Match]\nName=wp3\n\n[Link]\nActivationPolicy=up\n\n\
             [Network]\nDHCP=ipv4\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n\n\
             [DHCPv4]\nRouteTable=103\nUseHostname=no\nDenyList=192.168.37.1\n"
        );
        assert_eq!(files.links["wp1"], Link { file: "20-wrenway-port-1.network".into(), dhcp_client: true });
    }

    #[test]
    fn a_port_whose_nic_is_gone_keeps_its_file_and_one_never_plugged_in_has_none() {
        let mut ports = ports();
        ports[0].interface = None;
        ports[1].interface = None;
        ports[1].name = None;

        let files = files(&lan(), &[], &[], &ports, |_| true, |_| false);

        let names: Vec<&str> = files.files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "10-wrenway-lan.netdev",
                "10-wrenway-lan.network",
                "20-wrenway-port-1.network",
                "20-wrenway-port-3.network"
            ]
        );
        assert!(files.files["20-wrenway-port-1.network"].starts_with("[Match]\nName=wp1\n"));
        let links: Vec<&str> = files.links.keys().map(String::as_str).collect();
        assert_eq!(links, ["lan", "wp3"], "networkd configures only the links there now");
    }

    #[test]
    fn each_group_vlan_is_a_device_on_the_bridge_and_only_a_trunk_carries_them_tagged() {
        let home = Lan { address: "192.168.42.1".parse().unwrap(), prefix: 24 };
        let visitors = Lan { address: "192.168.43.1".parse().unwrap(), prefix: 24 };
        let vlans = [Vlan { id: 10, address: home }, Vlan { id: 20, address: visitors }];

        let files = files(&lan(), &[home, visitors], &vlans, &ports(), |p| p.number != 1, |p| p.number == 2);

        assert_eq!(
            files.files["10-wrenway-lan.network"],
            "[Match]\nName=lan\n\n[Link]\nActivationPolicy=always-up\n\n\
             [Network]\nAddress=192.168.37.1/24\nAddress=192.168.42.1/24\nAddress=192.168.43.1/24\n\
             VLAN=lan.10\nVLAN=lan.20\n\
             ConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n\
             KeepConfiguration=dhcp\n\
             \n[BridgeVLAN]\nVLAN=10\n\n[BridgeVLAN]\nVLAN=20\n"
        );
        assert_eq!(files.files["11-wrenway-lan.10.netdev"], "[NetDev]\nName=lan.10\nKind=vlan\n\n[VLAN]\nId=10\n");
        assert_eq!(
            files.files["11-wrenway-lan.10.network"],
            "[Match]\nName=lan.10\n\n[Link]\nActivationPolicy=always-up\n\n\
             [Network]\nConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n\
             \n[Address]\nAddress=192.168.42.1/24\nAddPrefixRoute=no\n"
        );
        assert_eq!(files.links["lan.20"], Link { file: "11-wrenway-lan.20.network".into(), dhcp_client: false });
        assert!(
            files.files["20-wrenway-port-2.network"].ends_with("\n[BridgeVLAN]\nVLAN=10\n\n[BridgeVLAN]\nVLAN=20\n")
        );
        assert!(!files.files["20-wrenway-port-3.network"].contains("BridgeVLAN"), "port 3 carries the LAN alone");
    }
}
