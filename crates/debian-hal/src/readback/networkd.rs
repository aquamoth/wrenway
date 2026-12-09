//! networkd's own view of its links: `networkctl --json=short status`, which is networkd's
//! `Describe` over D-Bus. Only the compared fields are kept, whether the link is up, the DHCPv4
//! lease a link holds, and the DNS servers that lease named.

use std::net::Ipv4Addr;

use serde::Deserialize;

/// A link as networkd describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub name: String,
    /// The `.network` file that configures it, by its path; none while it is unmanaged.
    pub network_file: Option<String>,
    /// How far networkd got configuring it: `configured`, `configuring`, `unmanaged`, `failed`, ….
    pub state: String,
    /// Whether its link is up: it has carrier, in the bridge (`enslaved`) or not.
    pub carrier: bool,
    /// The DHCPv4 lease it holds, if any.
    pub lease: Option<Lease>,
    /// The DNS servers its DHCPv4 lease named, in its order: none without a lease.
    pub dns: Vec<Ipv4Addr>,
}

/// A DHCPv4 lease networkd's client holds on a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lease {
    pub address: Ipv4Addr,
    pub prefix: u8,
    /// The gateway its default route goes through, if it named one.
    pub gateway: Option<Ipv4Addr>,
    /// The DHCP server it came from.
    pub server: Option<Ipv4Addr>,
}

/// The links in networkd's description of itself.
pub fn links(json: &str) -> Result<Vec<Link>, String> {
    #[derive(Deserialize)]
    struct Description {
        #[serde(rename = "Interfaces", default)]
        interfaces: Vec<Interface>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Interface {
        name: String,
        network_file: Option<String>,
        administrative_state: String,
        #[serde(default)]
        carrier_state: String,
        #[serde(default)]
        addresses: Vec<Address>,
        #[serde(default)]
        routes: Vec<Route>,
        #[serde(rename = "DNS", default)]
        dns: Vec<Dns>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Dns {
        family: u8,
        address: Vec<u8>,
        config_source: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Address {
        family: u8,
        address: Vec<u8>,
        prefix_length: u8,
        config_source: String,
        config_provider: Option<Vec<u8>>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Route {
        family: u8,
        destination_prefix_length: u8,
        gateway: Option<Vec<u8>>,
        config_source: String,
    }
    const IPV4: u8 = 2;
    let v4 = |bytes: &[u8]| <[u8; 4]>::try_from(bytes).ok().map(Ipv4Addr::from);

    let description: Description =
        serde_json::from_str(json).map_err(|e| format!("networkd's description of itself: {e}"))?;
    Ok(description
        .interfaces
        .into_iter()
        .map(|i| {
            let dhcp = |source: &str| source == "DHCPv4";
            let address = i.addresses.iter().find(|a| a.family == IPV4 && dhcp(&a.config_source));
            let lease = address.and_then(|a| {
                let gateway = i
                    .routes
                    .iter()
                    .find(|r| r.family == IPV4 && r.destination_prefix_length == 0 && dhcp(&r.config_source))
                    .and_then(|r| r.gateway.as_deref().and_then(v4));
                Some(Lease {
                    address: v4(&a.address)?,
                    prefix: a.prefix_length,
                    gateway,
                    server: a.config_provider.as_deref().and_then(v4),
                })
            });
            let dns = i
                .dns
                .iter()
                .filter(|d| d.family == IPV4 && dhcp(&d.config_source))
                .filter_map(|d| v4(&d.address))
                .collect();
            let carrier = matches!(i.carrier_state.as_str(), "carrier" | "degraded-carrier" | "enslaved");
            Link { name: i.name, network_file: i.network_file, state: i.administrative_state, carrier, lease, dns }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = include_str!("../../testdata/networkctl-status.json");

    #[test]
    fn each_link_reads_with_its_file_its_state_its_carrier_and_the_lease_it_holds_with_its_dns_servers() {
        let links = links(STATUS).unwrap();

        let file = |name: &str| Some(format!("/run/systemd/network/{name}"));
        let link = |name: &str, network_file, state: &str, carrier, lease: Option<Lease>| Link {
            name: name.into(),
            network_file,
            state: state.into(),
            carrier,
            lease,
            dns: lease.map(|_| vec!["198.51.100.1".parse().unwrap()]).unwrap_or_default(),
        };
        let lease = Lease {
            address: "198.51.100.192".parse().unwrap(),
            prefix: 24,
            gateway: Some("198.51.100.1".parse().unwrap()),
            server: Some("198.51.100.1".parse().unwrap()),
        };
        assert_eq!(
            links,
            [
                link("lo", None, "unmanaged", true, None),
                link("wp1", file("20-wrenway-port-1.network"), "configured", true, Some(lease)),
                link("wp2", file("20-wrenway-port-2.network"), "configured", true, None),
                link("wp3", file("20-wrenway-port-3.network"), "configuring", false, None),
                link("lan", file("10-wrenway-lan.network"), "configured", true, None),
            ]
        );
    }

    #[test]
    fn a_static_address_is_no_lease() {
        let json = r#"{"Interfaces":[{"Name":"lan","AdministrativeState":"configured","Addresses":[
            {"Family":2,"Address":[192,168,37,1],"PrefixLength":24,"ConfigSource":"static"}]}]}"#;

        assert_eq!(links(json).unwrap()[0].lease, None);
    }

    #[test]
    fn only_the_dns_servers_a_dhcpv4_lease_named_are_kept_in_their_order() {
        let json = r#"{"Interfaces":[{"Name":"wp1","AdministrativeState":"configured","DNS":[
            {"Family":2,"Address":[198,51,100,54],"ConfigSource":"DHCPv4"},
            {"Family":2,"Address":[192,0,2,53],"ConfigSource":"static"},
            {"Family":2,"Address":[198,51,100,53],"ConfigSource":"DHCPv4"}]}]}"#;

        assert_eq!(
            links(json).unwrap()[0].dns,
            ["198.51.100.54".parse::<Ipv4Addr>().unwrap(), "198.51.100.53".parse().unwrap()]
        );
    }
}
