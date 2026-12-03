//! networkd's files, as the HAL writes them into `/run/systemd/network/`: the LAN bridge, and one
//! `.network` file per port whose interface has a name in this run.
//!
//! - **The bridge** (`10-wrenway-lan.netdev` and `.network`) holds the LAN address first, then the
//!   appliance's address in each group subnet, with or without carrier. The LAN address comes
//!   first, so it is the bridge's first address, which the firewall's captive redirect lands on.
//! - **A served port** joins the bridge, configured without carrier too.
//! - **Every other port** runs a DHCP client: its lease's routes go into a table of their own
//!   ([`super::TABLES`] + the port), which only the WAN's rule picks, and offers from the box's own
//!   DHCP server (at the LAN address) are denied, in case two of its ports meet on one switch.
//!
//! Every port is brought up, so carrier is seen, and has no IPv6 (it is off on the box). The bridge
//! is kept up (`ActivationPolicy=always-up`). Every port is only brought up: a port with a DHCP
//! client since `always-up` would keep its lease, and its address, after its cable is pulled; a
//! served port so that the HAL can drop its link for a moment when the LAN subnet moves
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

/// networkd's files, and what each link should be configured by.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Files {
    /// Each file's contents, by its name in [`DIRECTORY`].
    pub files: BTreeMap<String, String>,
    /// Each link networkd should configure (the bridge, and every port with an interface now), by its
    /// interface's name.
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

/// The files for `lan` and the group subnets (`groups`), with each of `ports` in the bridge when it is
/// `served`.
pub fn files(lan: &Lan, groups: &[Lan], ports: &[Port], served: impl Fn(&Port) -> bool) -> Files {
    let mut out = Files::default();
    out.files.insert(format!("10-wrenway-{BRIDGE}.netdev"), format!("[NetDev]\nName={BRIDGE}\nKind=bridge\n"));
    out.add(
        BRIDGE,
        format!("10-wrenway-{BRIDGE}.network"),
        false,
        format!("{}[Network]\n{}{}", head(BRIDGE, LAN_UP), addresses(lan, groups), LAN_SIDE),
    );
    for port in ports {
        let Some(interface) = &port.name else { continue };
        let name = port_file(port.number);
        let (dhcp_client, text) = if served(port) {
            (false, format!("{}[Network]\nBridge={BRIDGE}\n{LAN_SIDE}", head(interface, UP)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::ports;

    fn lan() -> Lan {
        Lan { address: "192.168.37.1".parse().unwrap(), prefix: 24 }
    }

    #[test]
    fn the_bridge_holds_the_lan_address_with_or_without_carrier() {
        let files = files(&lan(), &[], &ports(), |_| false);

        assert_eq!(files.files["10-wrenway-lan.netdev"], "[NetDev]\nName=lan\nKind=bridge\n");
        assert_eq!(
            files.files["10-wrenway-lan.network"],
            "[Match]\nName=lan\n\n[Link]\nActivationPolicy=always-up\n\n\
             [Network]\nAddress=192.168.37.1/24\nConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n"
        );
        assert_eq!(files.links["lan"], Link { file: "10-wrenway-lan.network".into(), dhcp_client: false });
    }

    #[test]
    fn the_bridge_holds_the_lan_address_first_then_the_appliances_address_in_each_group_subnet() {
        let groups = [
            Lan { address: "192.168.42.1".parse().unwrap(), prefix: 24 },
            Lan { address: "192.168.43.1".parse().unwrap(), prefix: 24 },
        ];

        let files = files(&lan(), &groups, &ports(), |_| false);

        assert!(
            files.files["10-wrenway-lan.network"]
                .contains("[Network]\nAddress=192.168.37.1/24\nAddress=192.168.42.1/24\nAddress=192.168.43.1/24\n"),
            "{}",
            files.files["10-wrenway-lan.network"]
        );
    }

    #[test]
    fn a_served_port_joins_the_bridge_brought_up_and_configured_without_carrier() {
        let files = files(&lan(), &[], &ports(), |p| p.number == 2);

        assert_eq!(
            files.files["20-wrenway-port-2.network"],
            "[Match]\nName=wp2\n\n[Link]\nActivationPolicy=up\n\n\
             [Network]\nBridge=lan\nConfigureWithoutCarrier=yes\nLinkLocalAddressing=no\nIPv6AcceptRA=no\n"
        );
        assert_eq!(files.links["wp2"], Link { file: "20-wrenway-port-2.network".into(), dhcp_client: false });
    }

    #[test]
    fn every_other_port_runs_a_dhcp_client_with_its_lease_in_its_own_table_denying_the_boxs_own_server() {
        let files = files(&lan(), &[], &ports(), |p| p.number == 2);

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

        let files = files(&lan(), &[], &ports, |_| true);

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
}
