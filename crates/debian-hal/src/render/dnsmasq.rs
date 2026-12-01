//! dnsmasq's configuration: the DHCP server on the LAN bridge, and nothing else.
//!
//! dnsmasq runs as `wrenway-dnsmasq.service` (the image's unit), which reads only this file. Its
//! shape is locked down: DHCPv4 only, with DNS off (`port=0`, Unbound is the resolver), and none of
//! DHCPv6, relay, TFTP, leasequery or `dhcp-script`. Those are where every 2026 dnsmasq CVE was
//! (`research/dns-resolver-and-dnsmasq`). Lease events go out on D-Bus (`enable-dbus`) instead of a
//! script, and the leases are kept at Debian's path on `/var`, so they survive a reboot.
//!
//! It serves the rest of the LAN subnet, around the appliance's own address, with dnsmasq's normal
//! lease time (an hour), and names the appliance as the router and the DNS server. It is
//! authoritative on the LAN, so a device that asks for an address from before a move of the LAN
//! subnet is told no at once, and asks again.

use std::net::Ipv4Addr;

use super::BRIDGE;

/// The configuration file, in the HAL's runtime directory, as the unit names it.
pub const CONFIG: &str = "/run/wrenway-hal/dnsmasq.conf";

/// The lease file: Debian's path, on `/var`.
pub const LEASE_FILE: &str = "/var/lib/misc/dnsmasq.leases";

/// The image's unit that runs dnsmasq. The HAL starts it through PID 1; it isn't tied to the HAL.
pub const UNIT: &str = "wrenway-dnsmasq.service";

/// The configuration for the LAN at `address`/`prefix` (a prefix from 1 to 30, as the renderer
/// checks first).
pub fn config(address: Ipv4Addr, prefix: u8) -> String {
    let mask = u32::MAX << (32 - prefix);
    let network = u32::from(address) & mask;
    let (first, last) = (network + 1, (network | !mask) - 1);
    let me = u32::from(address);
    let netmask = Ipv4Addr::from(mask);

    let mut text = String::from(
        "# Written by the Wrenway HAL: the DHCP server on the LAN bridge. Anything else here is\n\
         # drift, which the HAL puts back.\n",
    );
    text.push_str(&format!("port=0\ninterface={BRIDGE}\n"));
    // The rest of the subnet: before the appliance's own address, and after it.
    for (from, to) in [(first, me.saturating_sub(1)), (me.saturating_add(1), last)] {
        if from <= to {
            text.push_str(&format!("dhcp-range={},{},{netmask}\n", Ipv4Addr::from(from), Ipv4Addr::from(to)));
        }
    }
    text.push_str(&format!(
        "dhcp-option=option:router,{address}\n\
         dhcp-option=option:dns-server,{address}\n\
         dhcp-authoritative\n\
         dhcp-leasefile={LEASE_FILE}\n\
         enable-dbus\n\
         pid-file=\n"
    ));
    text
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

/// Whether serving `rendered` where dnsmasq served `on_disk` moves the LAN: the range it hands out,
/// or the appliance's address it names as the router and the DNS server, is another. A lease from
/// before then names addresses a device can no longer use. With no file before, dnsmasq has served
/// nobody since the box booted, so nothing moves.
pub fn moves(on_disk: Option<&str>, rendered: &str) -> bool {
    let lan = |text: &str| -> Vec<(String, String)> {
        settings(text).into_iter().filter(|(key, _)| key == "dhcp-range" || key == "dhcp-option").collect()
    };
    on_disk.is_some_and(|before| lan(before) != lan(rendered))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lan(address: &str, prefix: u8) -> String {
        config(address.parse().unwrap(), prefix)
    }

    fn values<'a>(settings: &'a [(String, String)], key: &str) -> Vec<&'a str> {
        settings.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    #[test]
    fn it_serves_the_rest_of_the_lan_subnet_on_the_bridge_naming_the_appliance_the_router() {
        let settings = settings(&lan("192.168.37.1", 24));

        assert_eq!(values(&settings, "interface"), ["lan"]);
        assert_eq!(values(&settings, "dhcp-range"), ["192.168.37.2,192.168.37.254,255.255.255.0"]);
        assert_eq!(values(&settings, "dhcp-option"), ["option:router,192.168.37.1", "option:dns-server,192.168.37.1"]);
        assert_eq!(values(&settings, "dhcp-leasefile"), ["/var/lib/misc/dnsmasq.leases"]);
    }

    #[test]
    fn an_appliance_address_inside_the_subnet_splits_the_range_around_it() {
        let settings = settings(&lan("10.1.2.100", 24));

        assert_eq!(
            values(&settings, "dhcp-range"),
            ["10.1.2.1,10.1.2.99,255.255.255.0", "10.1.2.101,10.1.2.254,255.255.255.0"]
        );
    }

    #[test]
    fn the_smallest_subnet_leaves_one_address_to_hand_out() {
        let settings = settings(&lan("192.0.2.1", 30));

        assert_eq!(values(&settings, "dhcp-range"), ["192.0.2.2,192.0.2.2,255.255.255.252"]);
    }

    /// The locked shape: DHCPv4 only, with no DNS, and none of what 2026's CVEs were in.
    #[test]
    fn it_is_dhcpv4_only_with_no_dns_dhcpv6_relay_tftp_leasequery_or_script() {
        // A key, or a part of every key, that would turn one of them on (or read another file).
        let forbidden = ["relay", "tftp", "dhcp-boot", "pxe", "leasequery", "script", "enable-ra", "6", "conf-"];
        for written in [lan("192.168.37.1", 24), lan("10.1.2.100", 8), lan("192.0.2.1", 30)] {
            let settings = settings(&written);

            assert_eq!(values(&settings, "port"), ["0"], "DNS is off");
            for (key, value) in &settings {
                assert!(!forbidden.iter().any(|f| key.contains(f)), "{key}={value} in:\n{written}");
                assert!(!value.contains("::") && !value.contains("option6:"), "{key}={value} in:\n{written}");
            }
        }
    }

    #[test]
    fn comments_and_blank_lines_say_nothing() {
        let written = lan("192.168.37.1", 24);

        assert_eq!(settings(&format!("# a note\n\n{written}")), settings(&written));
        assert_ne!(settings(&format!("{written}dhcp-script=/bin/true\n")), settings(&written));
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
}
