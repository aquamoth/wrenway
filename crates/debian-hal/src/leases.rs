//! The leases dnsmasq hands out (pure): read from its lease file, and from its lease signals on
//! D-Bus. The HAL reads the file once when it starts and again whenever dnsmasq comes onto the bus
//! (after each start of dnsmasq: by the HAL, or by systemd after a crash), and follows the signals
//! in between ([`crate::bus`]).

use wrenway_hal::Lease;

/// dnsmasq's well-known name on the system bus, which its unit waits for (`Type=dbus`).
pub const BUS_NAME: &str = "uk.org.thekelleys.dnsmasq";

/// The interface its lease signals come on.
pub const INTERFACE: &str = "uk.org.thekelleys.dnsmasq";

/// What one of dnsmasq's lease signals says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A device got a lease, or renewed it (`DhcpLeaseAdded`, `DhcpLeaseUpdated`).
    Leased(Lease),
    /// The lease of the device with this hardware address ended (`DhcpLeaseDeleted`).
    Ended(String),
}

/// The event a lease signal named `member` tells, with its three arguments: the IP address, the
/// hardware address and the host name (empty when the device gave none). Another signal tells none.
pub fn signal(member: &str, ip_address: &str, hardware_address: &str, hostname: &str) -> Option<Event> {
    match member {
        "DhcpLeaseAdded" | "DhcpLeaseUpdated" => Some(Event::Leased(lease(ip_address, hardware_address, hostname))),
        "DhcpLeaseDeleted" => Some(Event::Ended(hardware_address.to_ascii_lowercase())),
        _ => None,
    }
}

/// The leases in dnsmasq's lease file that haven't expired at `now` (seconds since the epoch). Each
/// IPv4 line reads `EXPIRY HARDWARE_ADDRESS IP_ADDRESS HOSTNAME CLIENT_ID`, with `*` for no host
/// name and an expiry of 0 for a lease that never ends; any other line is left out.
pub fn in_file(text: &str, now: i64) -> Vec<Lease> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (expiry, hardware_address, ip_address, hostname) =
                (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
            let expiry: i64 = expiry.parse().ok()?;
            ip_address.parse::<std::net::Ipv4Addr>().ok()?;
            (expiry == 0 || expiry > now).then(|| lease(ip_address, hardware_address, hostname))
        })
        .collect()
}

fn lease(ip_address: &str, hardware_address: &str, hostname: &str) -> Lease {
    Lease {
        hardware_address: hardware_address.to_ascii_lowercase(),
        ip_address: ip_address.into(),
        hostname: Some(hostname).filter(|h| !h.is_empty() && *h != "*").map(String::from),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leased(hardware_address: &str, ip_address: &str, hostname: Option<&str>) -> Lease {
        Lease {
            hardware_address: hardware_address.into(),
            ip_address: ip_address.into(),
            hostname: hostname.map(String::from),
        }
    }

    /// As dnsmasq 2.91 writes it, with the hardware addresses replaced.
    const FILE: &str = "1924992000 02:00:00:00:00:01 192.168.37.86 tablet 01:02:00:00:00:00:01\n\
                        1924991000 02:00:00:00:00:02 192.168.37.140 * *\n\
                        1600000000 02:00:00:00:00:03 192.168.37.99 old-phone *\n\
                        0 02:00:00:00:00:04 192.168.37.20 printer *\n";

    #[test]
    fn the_file_gives_each_lease_that_hasnt_expired_with_its_host_name_if_it_gave_one() {
        let leases = in_file(FILE, 1_900_000_000);

        assert_eq!(
            leases,
            [
                leased("02:00:00:00:00:01", "192.168.37.86", Some("tablet")),
                leased("02:00:00:00:00:02", "192.168.37.140", None),
                leased("02:00:00:00:00:04", "192.168.37.20", Some("printer")),
            ]
        );
    }

    #[test]
    fn a_line_that_isnt_an_ipv4_lease_is_left_out() {
        let text = "duid 00:01:00:01:2c:00:00:00:02:00:00:00:00:09\n\
                    1924992000 1234 2001:db8::5 laptop 00:01\n\
                    not a lease\n";

        assert_eq!(in_file(text, 1_900_000_000), []);
    }

    #[test]
    fn an_added_or_renewed_lease_is_a_lease_and_a_deleted_one_ends() {
        assert_eq!(
            signal("DhcpLeaseAdded", "192.168.37.86", "02:00:00:00:00:01", "tablet"),
            Some(Event::Leased(leased("02:00:00:00:00:01", "192.168.37.86", Some("tablet"))))
        );
        assert_eq!(
            signal("DhcpLeaseUpdated", "192.168.37.86", "02:00:00:00:00:0A", ""),
            Some(Event::Leased(leased("02:00:00:00:00:0a", "192.168.37.86", None)))
        );
        assert_eq!(
            signal("DhcpLeaseDeleted", "192.168.37.86", "02:00:00:00:00:01", "tablet"),
            Some(Event::Ended("02:00:00:00:00:01".into()))
        );
        assert_eq!(signal("SomethingElse", "", "", ""), None);
    }
}
