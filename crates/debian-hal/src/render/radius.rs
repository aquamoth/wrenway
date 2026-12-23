//! FreeRADIUS (pure): the RADIUS area in, FreeRADIUS 3.2's files out. The HAL runs Debian's
//! `freeradius` unit on a configuration of its own, in its runtime directory ([`DIR`]), never
//! `/etc/freeradius`: the image's drop-in points the unit at it and skips the unit until the HAL has
//! written it.
//!
//! - **[`CONFIG`]**, `radiusd.conf`, the same whatever the area: one virtual server, listening for
//!   authentication on every address (the firewall lets only the LAN untagged reach it,
//!   [`super::nftables`]); a policy that normalises the hardware address a request names, from
//!   `Calling-Station-Id`, or else `User-Name`, in any of the usual spellings, into the core's
//!   (`02:00:00:00:00:01`), and rejects a request naming none; the `files` module, keyed on it, which
//!   accepts it with the VLAN the users file gives; and a `linelog` that writes each accepted request
//!   to syslog ([`REQUEST_TAG`]), which the HAL follows in the journal and reports as an observation
//!   ([`crate::radius_requests`]). FreeRADIUS logs each answer too, `Login OK` or `Login incorrect`
//!   with the client and the hardware address (`auth = yes`), never a password, to the journal.
//! - **[`CLIENTS`]**, the clients and their secret, written only for root to read: the unit copies it
//!   for `freerad`, which FreeRADIUS runs as, into FreeRADIUS's own runtime directory as it starts
//!   (the image's drop-in). FreeRADIUS reads its clients only then.
//! - **[`USERS`]**, the users file: one entry per hardware address, with RFC 3580's tunnel attributes
//!   for its VLAN, or none, and a `DEFAULT` entry last. FreeRADIUS is restarted when it changes
//!   ([`crate::converge::radius`]).

use std::net::Ipv4Addr;

use wrenway_hal::Radius;

use super::nftables::hardware_address;
use crate::platform::Platform;

/// The HAL's FreeRADIUS directory.
pub const DIR: &str = "/run/wrenway-hal/freeradius";
/// Its main configuration file.
pub const CONFIG: &str = "/run/wrenway-hal/freeradius/radiusd.conf";
/// Its users file.
pub const USERS: &str = "/run/wrenway-hal/freeradius/users";
/// The clients and their secret, which the unit copies for FreeRADIUS as it starts.
pub const CLIENTS: &str = "/run/wrenway-hal/freeradius-clients.conf";
/// Debian's unit, with the image's drop-in.
pub const UNIT: &str = "freeradius.service";
/// The port FreeRADIUS answers authentication on.
pub const PORT: u16 = 1812;
/// The tag each accepted request's line starts with, in the journal.
pub const REQUEST_TAG: &str = "wrenway-radius-request";

/// FreeRADIUS's files for one RADIUS area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeRadius {
    /// `radiusd.conf`.
    pub config: String,
    /// The clients and their secret.
    pub clients: String,
    /// The users file.
    pub users: String,
}

impl FreeRadius {
    /// The same files as `platform`'s own build of FreeRADIUS takes them: it finds its modules elsewhere on
    /// OpenWrt.
    pub fn on(mut self, platform: Platform) -> FreeRadius {
        if platform == Platform::OpenWrt {
            self.config = self.config.replace("libdir = /usr/lib/freeradius\n", "libdir = /usr/lib/freeradius3\n");
        }
        self
    }
}

/// FreeRADIUS's files for `radius`. Refuses a client that isn't an IPv4 address, a hardware address
/// that isn't one or is listed twice, a VLAN out of 1 to 4094, and a secret FreeRADIUS couldn't
/// read back as written (a quote, a backslash or anything but printable ASCII). With no secret, no
/// client is written, so nobody is answered.
pub fn render(radius: &Radius) -> Result<FreeRadius, String> {
    let secret = &radius.secret;
    if !secret.chars().all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') {
        return Err("the RADIUS secret has a character FreeRADIUS can't take".into());
    }
    let mut clients = String::from("# The RADIUS area's clients, written by the Wrenway HAL.\n");
    let mut listed: Vec<Ipv4Addr> = Vec::new();
    for client in &radius.clients {
        let address: Ipv4Addr =
            client.parse().map_err(|_| format!("the RADIUS client {client:?} isn't an IPv4 address"))?;
        if listed.contains(&address) || secret.is_empty() {
            continue;
        }
        listed.push(address);
        clients += &format!(
            "client {address} {{\n\tipaddr = {address}\n\tproto = udp\n\tsecret = \"{secret}\"\n\
             \trequire_message_authenticator = auto\n\tlimit_proxy_state = auto\n}}\n"
        );
    }
    let mut users = String::from("# The VLAN of each hardware address, written by the Wrenway HAL.\n");
    let mut seen: Vec<String> = Vec::new();
    for device in &radius.devices {
        let address = hardware_address(&device.hardware_address)?;
        if seen.contains(&address) {
            return Err(format!("{address} is in the RADIUS area twice"));
        }
        users += &entry(&address, device.vlan)?;
        seen.push(address);
    }
    users += &entry("DEFAULT", radius.default_vlan)?;
    Ok(FreeRadius { config: CONFIG_TEXT.into(), clients, users })
}

/// One entry of the users file: `key` accepted, with `vlan`'s tunnel attributes (RFC 3580 §3.31), or
/// none.
fn entry(key: &str, vlan: Option<u16>) -> Result<String, String> {
    let mut entry = format!("\n{key}\tAuth-Type := Accept\n");
    if let Some(vlan) = vlan {
        if !(1..=4094).contains(&vlan) {
            return Err(format!("the VLAN {vlan} of {key} isn't from 1 to 4094"));
        }
        entry += &format!(
            "\tTunnel-Type = VLAN,\n\tTunnel-Medium-Type = IEEE-802,\n\tTunnel-Private-Group-Id = \"{vlan}\"\n"
        );
    }
    Ok(entry)
}

/// The main configuration, the same for every area. The unit copies the clients into `run_dir` as it
/// starts.
const CONFIG_TEXT: &str = r#"# FreeRADIUS for the Wrenway HAL: MAC authentication (MAB) answered from the users file.
prefix = /usr
localstatedir = /var
logdir = /var/log/freeradius
raddbdir = /run/wrenway-hal/freeradius
confdir = ${raddbdir}
run_dir = /run/freeradius
libdir = /usr/lib/freeradius
pidfile = ${run_dir}/freeradius.pid
name = freeradius
hostname_lookups = no
max_request_time = 30
cleanup_delay = 5
max_requests = 16384

log {
	destination = stdout
	colourise = no
	auth = yes
	auth_badpass = no
	auth_goodpass = no
}

security {
	allow_core_dumps = no
	max_attributes = 200
	reject_delay = 1
	status_server = no
	require_message_authenticator = auto
	limit_proxy_state = auto
}

thread pool {
	start_servers = 2
	max_servers = 8
	min_spare_servers = 1
	max_spare_servers = 4
}

$INCLUDE ${run_dir}/clients.conf

modules {
	always ok {
		rcode = ok
	}
	always reject {
		rcode = reject
	}
	expr {
	}
	files {
		filename = ${raddbdir}/users
		key = "%{Calling-Station-Id}"
	}
	linelog requests {
		filename = syslog
		syslog_facility = daemon
		syslog_severity = info
		format = "wrenway-radius-request\t%{Packet-Src-IP-Address}\t%{Calling-Station-Id}\t%{NAS-Port}\t%{NAS-Port-Id}"
	}
}

policy {
	mac = '^([0-9a-f]{2})[^0-9a-f]?([0-9a-f]{2})[^0-9a-f]?([0-9a-f]{2})[^0-9a-f]?([0-9a-f]{2})[^0-9a-f]?([0-9a-f]{2})[^0-9a-f]?([0-9a-f]{2})$'

	hardware_address {
		if (&Calling-Station-Id && (&Calling-Station-Id =~ /${policy.mac}/i)) {
			update request {
				&Calling-Station-Id := "%{tolower:%{1}:%{2}:%{3}:%{4}:%{5}:%{6}}"
			}
		}
		elsif (&User-Name && (&User-Name =~ /${policy.mac}/i)) {
			update request {
				&Calling-Station-Id := "%{tolower:%{1}:%{2}:%{3}:%{4}:%{5}:%{6}}"
			}
		}
		else {
			reject
		}
	}
}

server wrenway {
	listen {
		type = auth
		ipaddr = *
		port = 1812
	}
	authorize {
		hardware_address
		files
	}
	authenticate {
	}
	post-auth {
		requests {
			fail = 1
		}
		ok
	}
}
"#;

#[cfg(test)]
mod tests {
    use wrenway_hal::RadiusDevice;

    use super::*;

    fn area() -> Radius {
        Radius {
            secret: "an-example-secret".into(),
            clients: vec!["192.0.2.20".into(), "192.0.2.21".into()],
            devices: vec![
                RadiusDevice { hardware_address: "02:00:00:00:00:01".into(), vlan: Some(10) },
                RadiusDevice { hardware_address: "02:00:00:00:00:21".into(), vlan: None },
            ],
            default_vlan: Some(30),
        }
    }

    #[test]
    fn openwrts_freeradius_finds_its_modules_where_its_package_puts_them() {
        let files = render(&area()).unwrap();

        assert!(files.clone().on(Platform::OpenWrt).config.contains("\nlibdir = /usr/lib/freeradius3\n"));
        assert_eq!(files.clone().on(Platform::Debian), files);
    }

    #[test]
    fn each_hardware_address_gets_its_vlan_by_rfc_3580_or_none_and_anyone_else_the_default() {
        let users = render(&area()).unwrap().users;

        assert_eq!(
            users,
            "# The VLAN of each hardware address, written by the Wrenway HAL.\n\
			 \n02:00:00:00:00:01\tAuth-Type := Accept\n\
			 \tTunnel-Type = VLAN,\n\tTunnel-Medium-Type = IEEE-802,\n\tTunnel-Private-Group-Id = \"10\"\n\
			 \n02:00:00:00:00:21\tAuth-Type := Accept\n\
			 \nDEFAULT\tAuth-Type := Accept\n\
			 \tTunnel-Type = VLAN,\n\tTunnel-Medium-Type = IEEE-802,\n\tTunnel-Private-Group-Id = \"30\"\n"
        );
    }

    #[test]
    fn with_no_default_vlan_anyone_else_is_accepted_with_none() {
        let radius = Radius { devices: vec![], default_vlan: None, ..area() };

        assert!(render(&radius).unwrap().users.ends_with("\nDEFAULT\tAuth-Type := Accept\n"));
    }

    #[test]
    fn each_client_is_listed_once_with_the_secret_and_blastradius_protection() {
        let radius = Radius { clients: vec!["192.0.2.20".into(), "192.0.2.20".into()], ..area() };

        let clients = render(&radius).unwrap().clients;

        assert_eq!(clients.matches("client 192.0.2.20 {").count(), 1, "{clients}");
        assert!(clients.contains("\tsecret = \"an-example-secret\"\n"), "{clients}");
        assert!(clients.contains("\trequire_message_authenticator = auto\n"), "{clients}");
    }

    #[test]
    fn with_no_secret_no_client_is_written_so_nobody_is_answered() {
        let clients = render(&Radius { secret: String::new(), ..area() }).unwrap().clients;

        assert!(!clients.contains("client 192"), "{clients}");
    }

    #[test]
    fn the_configuration_is_the_same_whatever_the_area() {
        assert_eq!(render(&area()).unwrap().config, render(&Radius::default()).unwrap().config);
    }

    #[test]
    fn what_freeradius_cant_take_is_refused() {
        let refused = |radius: Radius| render(&radius).unwrap_err();
        let device = |address: &str, vlan| RadiusDevice { hardware_address: address.into(), vlan };

        assert!(refused(Radius { clients: vec!["switch".into()], ..area() }).contains("isn't an IPv4 address"));
        assert!(
            refused(Radius { devices: vec![device("tablet", None)], ..area() }).contains("isn't a hardware address")
        );
        assert!(refused(Radius { devices: vec![device("02:00:00:00:00:01", Some(4095))], ..area() }).contains("4095"));
        assert!(refused(Radius { default_vlan: Some(0), ..area() }).contains("isn't from 1 to 4094"));
        let twice = vec![device("02:00:00:00:00:01", None), device("02:00:00:00:00:01", Some(10))];
        assert!(refused(Radius { devices: twice, ..area() }).contains("twice"));
        assert!(refused(Radius { secret: "a \"quoted\" secret".into(), ..area() }).contains("secret"));
    }

    #[test]
    fn the_request_line_begins_with_its_tag() {
        assert!(CONFIG_TEXT.contains(&format!("format = \"{REQUEST_TAG}\\t")));
        assert!(CONFIG_TEXT.contains(&format!("port = {PORT}")));
        assert!(CONFIG_TEXT.contains(&format!("raddbdir = {DIR}")));
    }

    #[test]
    fn each_answer_is_logged_never_a_password() {
        assert!(CONFIG_TEXT.contains("\tauth = yes\n"));
        assert!(CONFIG_TEXT.contains("\tauth_badpass = no\n"));
        assert!(CONFIG_TEXT.contains("\tauth_goodpass = no\n"));
    }
}
