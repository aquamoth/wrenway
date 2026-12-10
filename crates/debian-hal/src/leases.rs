//! The leases dnsmasq hands out (pure): read from its lease file, and from its lease signals on
//! D-Bus. The HAL reads the file once when it starts and again whenever dnsmasq comes onto the bus
//! (after each start of dnsmasq: by the HAL, or by systemd after a crash), and follows the signals
//! in between ([`crate::bus`]).
//!
//! **A renewal or a lease told again.** dnsmasq signals a lease it already held
//! (`DhcpLeaseUpdated`, a lease script's `old`) when the device renewed it (`script-on-renewal`),
//! and also for every lease it holds each time it starts or reads its hosts again on SIGHUP, which a
//! hand-over does (dnsmasq 2.91: `rerun_scripts`, called on both, flags every lease as changed). The
//! signal itself doesn't say which, but the lease file does: dnsmasq writes it as it answers a
//! request, before it signals (`dhcp_packet`, then `do_script_run` on its next turn), and a renewal
//! moves the lease's end later, while telling it again leaves it where it was ([`granted`]).

use wrenway_hal::Lease;

/// dnsmasq's well-known name on the system bus, which its unit waits for (`Type=dbus`).
pub const BUS_NAME: &str = "uk.org.thekelleys.dnsmasq";

/// The interface its lease signals come on.
pub const INTERFACE: &str = "uk.org.thekelleys.dnsmasq";

/// What one of dnsmasq's lease signals says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A device got a new lease (`DhcpLeaseAdded`): granted just now.
    Added(Lease),
    /// A lease dnsmasq held already (`DhcpLeaseUpdated`): renewed, or told again ([`granted`]).
    Updated(Lease),
    /// The lease of the device with this hardware address ended (`DhcpLeaseDeleted`).
    Ended(String),
}

/// A lease in the lease file, and when it ends, in seconds since the epoch (0: never).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub lease: Lease,
    pub ends: i64,
}

/// The event a lease signal named `member` tells, with its three arguments: the IP address, the
/// hardware address and the host name (empty when the device gave none). Another signal tells none.
pub fn signal(member: &str, ip_address: &str, hardware_address: &str, hostname: &str) -> Option<Event> {
    match member {
        "DhcpLeaseAdded" => Some(Event::Added(lease(ip_address, hardware_address, hostname))),
        "DhcpLeaseUpdated" => Some(Event::Updated(lease(ip_address, hardware_address, hostname))),
        "DhcpLeaseDeleted" => Some(Event::Ended(hardware_address.to_ascii_lowercase())),
        _ => None,
    }
}

/// The leases in dnsmasq's lease file that haven't expired at `now` (seconds since the epoch). Each
/// IPv4 line reads `EXPIRY HARDWARE_ADDRESS IP_ADDRESS HOSTNAME CLIENT_ID`, with `*` for no host
/// name and an expiry of 0 for a lease that never ends; any other line is left out.
pub fn in_file(text: &str, now: i64) -> Vec<Held> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let (expiry, hardware_address, ip_address, hostname) =
                (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
            let ends: i64 = expiry.parse().ok()?;
            ip_address.parse::<std::net::Ipv4Addr>().ok()?;
            (ends == 0 || ends > now).then(|| Held { lease: lease(ip_address, hardware_address, hostname), ends })
        })
        .collect()
}

/// When the lease of the device with `hardware_address` in the lease file `text` ends, if it has one.
pub fn ends_in_file(text: &str, hardware_address: &str) -> Option<i64> {
    let address = hardware_address.to_ascii_lowercase();
    in_file(text, i64::MIN).into_iter().find(|held| held.lease.hardware_address == address).map(|held| held.ends)
}

/// Whether dnsmasq granted the lease it just signalled, rather than told one it held again: a new
/// lease (`added`) always; one it held already when its end in the lease file (`ends`) moved later
/// than the HAL knew it (`known`). With either end unknown nothing says it was renewed, so it
/// counts as told again: the core would rather miss a renewal than warn of one that wasn't.
pub fn granted(added: bool, known: Option<i64>, ends: Option<i64>) -> bool {
    added || matches!((known, ends), (Some(known), Some(ends)) if ends > known)
}

fn lease(ip_address: &str, hardware_address: &str, hostname: &str) -> Lease {
    Lease {
        hardware_address: hardware_address.to_ascii_lowercase(),
        ip_address: ip_address.into(),
        hostname: Some(hostname).filter(|h| !h.is_empty() && *h != "*").map(String::from),
        granted: None,
        asked_again: false,
        client: None,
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
            granted: None,
            asked_again: false,
            client: None,
        }
    }

    /// As dnsmasq 2.91 writes it, with the hardware addresses replaced.
    const FILE: &str = "1924992000 02:00:00:00:00:01 192.168.37.86 tablet 01:02:00:00:00:00:01\n\
                        1924991000 02:00:00:00:00:02 192.168.37.140 * *\n\
                        1600000000 02:00:00:00:00:03 192.168.37.99 old-phone *\n\
                        0 02:00:00:00:00:04 192.168.37.20 printer *\n";

    #[test]
    fn the_file_gives_each_lease_that_hasnt_expired_with_its_host_name_if_it_gave_one_and_its_end() {
        let leases = in_file(FILE, 1_900_000_000);

        assert_eq!(
            leases,
            [
                Held { lease: leased("02:00:00:00:00:01", "192.168.37.86", Some("tablet")), ends: 1_924_992_000 },
                Held { lease: leased("02:00:00:00:00:02", "192.168.37.140", None), ends: 1_924_991_000 },
                Held { lease: leased("02:00:00:00:00:04", "192.168.37.20", Some("printer")), ends: 0 },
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
    fn the_file_tells_when_one_devices_lease_ends() {
        assert_eq!(ends_in_file(FILE, "02:00:00:00:00:0A"), None);
        assert_eq!(ends_in_file(FILE, "02:00:00:00:00:02"), Some(1_924_991_000));
        assert_eq!(ends_in_file(FILE, "02:00:00:00:00:04"), Some(0), "one that never ends");
    }

    #[test]
    fn an_added_lease_is_new_an_updated_one_held_already_and_a_deleted_one_ends() {
        assert_eq!(
            signal("DhcpLeaseAdded", "192.168.37.86", "02:00:00:00:00:01", "tablet"),
            Some(Event::Added(leased("02:00:00:00:00:01", "192.168.37.86", Some("tablet"))))
        );
        assert_eq!(
            signal("DhcpLeaseUpdated", "192.168.37.86", "02:00:00:00:00:0A", ""),
            Some(Event::Updated(leased("02:00:00:00:00:0a", "192.168.37.86", None)))
        );
        assert_eq!(
            signal("DhcpLeaseDeleted", "192.168.37.86", "02:00:00:00:00:01", "tablet"),
            Some(Event::Ended("02:00:00:00:00:01".into()))
        );
        assert_eq!(signal("SomethingElse", "", "", ""), None);
    }

    #[test]
    fn a_lease_is_granted_when_new_or_when_its_end_moved_later_and_otherwise_told_again() {
        assert!(granted(true, None, None), "a new lease");
        assert!(granted(false, Some(1_000), Some(1_120)), "renewed: its end moved later");
        assert!(!granted(false, Some(1_000), Some(1_000)), "told again as dnsmasq starts or reloads");
        assert!(!granted(false, None, Some(1_120)), "the HAL didn't know where it ended");
        assert!(!granted(false, Some(1_000), None), "the file doesn't have it");
    }
}
