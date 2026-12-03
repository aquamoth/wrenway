//! A RADIUS Disconnect (pure, RFC 5176): what the HAL has `radclient` (from freeradius-utils) send a
//! switch or an access point, so that it lets one device go: a switch authenticates it again, and
//! FreeRADIUS's answer puts it on its VLAN now; an access point disconnects it, and it rejoins. The
//! core asks for it when the device moved to another access group
//! ([`crate::hal::DebianHal::radius_disconnect`]).
//!
//! The request goes to the client's UDP port [`PORT`], names the device in `Calling-Station-Id`, in
//! RFC 3580's spelling (`02-00-00-00-00-01`), as switches doing MAB send it, and carries a
//! `Message-Authenticator`, which switches hardened against BlastRADIUS may ask for. It is signed
//! with the RADIUS area's secret, which `radclient` reads from a file the HAL writes for root alone
//! ([`SECRET`]), never from its command line, which anyone on the box could list.

use std::net::Ipv4Addr;

use wrenway_hal::Radius;

use crate::render::nftables::hardware_address;

/// The port a switch or an access point takes Disconnect-Requests on (RFC 5176's).
pub const PORT: u16 = 3799;

/// The file `radclient` reads the secret from, which only root may read.
pub const SECRET: &str = "/run/wrenway-hal/radius-disconnect.secret";

/// How often `radclient` sends the request when nothing answers, and how many seconds it waits
/// for an answer each time.
const TRIES: u32 = 3;
const WAIT_SECONDS: u32 = 1;

/// One Disconnect-Request to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disconnect {
    /// The switch or access point it goes to.
    pub client: Ipv4Addr,
    /// The hardware address it names, lowercase as the core writes them.
    pub hardware_address: String,
    /// The secret it is signed with.
    pub secret: String,
}

/// The Disconnect for `hardware_address` to `client`, signed with `radius`'s secret. Refused for a
/// client that isn't one of `radius`'s, a hardware address that isn't one, and a RADIUS area with no
/// secret, which answers nobody.
pub fn disconnect(radius: &Radius, client: &str, hardware_address: &str) -> Result<Disconnect, String> {
    let hardware_address = self::hardware_address(hardware_address)?;
    let address: Ipv4Addr =
        client.parse().map_err(|_| format!("the RADIUS client {client:?} isn't an IPv4 address"))?;
    let listed = radius.clients.iter().any(|c| c.parse::<Ipv4Addr>().ok() == Some(address));
    if !listed {
        return Err(format!("{client} isn't a client of the RADIUS area, so it gets no Disconnect"));
    }
    if radius.secret.is_empty() {
        return Err("the RADIUS area has no secret, so no Disconnect is sent".into());
    }
    Ok(Disconnect { client: address, hardware_address, secret: radius.secret.clone() })
}

impl Disconnect {
    /// `radclient`'s arguments: in debugging mode (`-x`), which prints each packet it sends and
    /// receives, the secret from [`SECRET`].
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> =
            ["-x", "-r", &TRIES.to_string(), "-t", &WAIT_SECONDS.to_string()].into_iter().map(Into::into).collect();
        args.extend(["-S".into(), SECRET.into(), format!("{}:{PORT}", self.client), "disconnect".into()]);
        args
    }

    /// The request's attributes, as `radclient` reads them on its standard input.
    pub fn attributes(&self) -> String {
        let dashed = self.hardware_address.to_ascii_uppercase().replace(':', "-");
        format!("Calling-Station-Id = \"{dashed}\", Message-Authenticator = 0x00\n")
    }
}

/// Whether `line` of `radclient`'s output says it sent the request.
pub fn sent(line: &str) -> bool {
    line.starts_with("Sent Disconnect-Request")
}

/// What the switch or access point answered, as `radclient` printed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// Disconnect-ACK: it let the device go.
    Acknowledged,
    /// Disconnect-NAK, with its `Error-Cause` when it gave one (`Session-Context-Not-Found`: it holds
    /// no session for the device).
    Refused(Option<String>),
    /// Nothing, after every try: it takes no Disconnect, or it is gone.
    Unanswered,
}

/// The answer in `radclient`'s whole output.
pub fn answer(output: &str) -> Answer {
    if output.lines().any(|l| l.starts_with("Received Disconnect-ACK")) {
        return Answer::Acknowledged;
    }
    if output.lines().any(|l| l.starts_with("Received Disconnect-NAK")) {
        let cause = output.lines().find_map(|l| l.trim().strip_prefix("Error-Cause = ")).map(str::to_owned);
        return Answer::Refused(cause);
    }
    Answer::Unanswered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Radius {
        Radius { secret: "an3xamplesecret4radius".into(), clients: vec!["192.168.37.20".into()], ..Radius::default() }
    }

    #[test]
    fn a_disconnect_to_a_client_of_the_area_names_the_device_in_rfc_3580s_spelling() {
        let disconnect = disconnect(&area(), "192.168.37.20", "02:00:00:00:0A:01").unwrap();

        assert_eq!(
            disconnect.attributes(),
            "Calling-Station-Id = \"02-00-00-00-0A-01\", Message-Authenticator = 0x00\n"
        );
        assert_eq!(
            disconnect.args(),
            [
                "-x",
                "-r",
                "3",
                "-t",
                "1",
                "-S",
                "/run/wrenway-hal/radius-disconnect.secret",
                "192.168.37.20:3799",
                "disconnect"
            ]
        );
        assert_eq!(disconnect.secret, "an3xamplesecret4radius");
        assert!(!disconnect.args().iter().any(|a| a.contains(&disconnect.secret)), "never on the command line");
    }

    #[test]
    fn a_client_the_area_doesnt_name_a_hardware_address_that_isnt_one_and_no_secret_are_refused() {
        assert!(disconnect(&area(), "192.168.37.30", "02:00:00:00:00:01").is_err());
        assert!(disconnect(&area(), "switch.example.com", "02:00:00:00:00:01").is_err());
        assert!(disconnect(&area(), "192.168.37.20", "02-00-00-00-00-01").is_err());
        let no_secret = Radius { secret: String::new(), ..area() };
        assert!(disconnect(&no_secret, "192.168.37.20", "02:00:00:00:00:01").is_err());
    }

    #[test]
    fn radclient_says_when_it_sent_the_request_and_what_came_back() {
        // The first as recorded in the behaviour suite's container, with nothing listening; the others
        // as radclient prints a switch that holds no session for the device, and one that lets it go.
        let unanswered = "Sent Disconnect-Request Id 55 from 0.0.0.0:59094 to 192.168.37.20:3799 length 57\n\
            \tCalling-Station-Id = \"02-00-00-00-00-01\"\n\
            \tMessage-Authenticator = 0x00\n\
            (0) No reply from server for ID 55 socket 3\n";
        let refused = "Sent Disconnect-Request Id 56 from 0.0.0.0:59094 to 192.168.37.20:3799 length 57\n\
            Received Disconnect-NAK Id 56 from 192.168.37.20:3799 to 0.0.0.0:0 length 32\n\
            \tError-Cause = Session-Context-Not-Found\n";
        let acknowledged = "Sent Disconnect-Request Id 57 from 0.0.0.0:59094 to 192.168.37.20:3799 length 57\n\
            Received Disconnect-ACK Id 57 from 192.168.37.20:3799 to 0.0.0.0:0 length 20\n";

        assert!(sent(unanswered.lines().next().unwrap()));
        assert!(!sent("\tCalling-Station-Id = \"02-00-00-00-00-01\""));
        assert_eq!(answer(unanswered), Answer::Unanswered);
        assert_eq!(answer(refused), Answer::Refused(Some("Session-Context-Not-Found".into())));
        assert_eq!(answer(acknowledged), Answer::Acknowledged);
    }
}
