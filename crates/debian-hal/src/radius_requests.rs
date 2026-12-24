//! The RADIUS requests FreeRADIUS accepted (pure): each one's line in the journal, as its
//! `linelog` writes it ([`crate::render::radius`]), read into what the observation carries. The HAL
//! follows the journal of FreeRADIUS's unit with `journalctl` ([`JOURNALCTL`]), one JSON entry per
//! line, and reports each request as it comes ([`crate::hal::DebianHal::follow_radius`]).

use std::net::Ipv4Addr;

use crate::render::radius::REQUEST_TAG;

/// `journalctl`'s arguments: every new entry of FreeRADIUS's unit, as JSON, from now on. The unit is
/// a field journald sets itself, so nothing else on the box can write a request.
pub const JOURNALCTL: [&str; 5] =
    ["--follow", "--lines=0", "--output=json", "--no-pager", "_SYSTEMD_UNIT=freeradius.service"];

/// One request, as its line tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The switch or access point that asked.
    pub client: Ipv4Addr,
    /// The hardware address it asked for, as the core writes them.
    pub hardware_address: String,
    /// The port, by number (`NAS-Port`), when it said.
    pub port: Option<u32>,
    /// The port, by name (`NAS-Port-Id`), when it said.
    pub port_id: Option<String>,
}

/// The request in one entry of the journal (`journalctl --output=json`), or `None` when it is no
/// request's line: anything else FreeRADIUS logs.
pub fn request(entry: &str) -> Option<Request> {
    let entry: serde_json::Value = serde_json::from_str(entry).ok()?;
    said(entry.get("MESSAGE")?.as_str()?)
}

/// The request in one line of `logread`'s, on OpenWrt, whose log has no journal's fields.
pub fn in_log(line: &str) -> Option<Request> {
    said(line.get(line.find(REQUEST_TAG)?..)?)
}

/// The request in what FreeRADIUS said, its `linelog`'s line.
fn said(message: &str) -> Option<Request> {
    let mut fields = message.splitn(5, '\t');
    if fields.next()? != REQUEST_TAG {
        return None;
    }
    let client = fields.next()?.parse().ok()?;
    let hardware_address = fields.next()?.to_owned();
    let valid = hardware_address.len() == 17
        && hardware_address
            .split(':')
            .all(|b| b.len() == 2 && b.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')));
    if !valid {
        return None;
    }
    let port = fields.next().and_then(|p| p.parse().ok());
    let port_id = fields.next().map(str::trim).filter(|p| !p.is_empty()).map(str::to_owned);
    Some(Request { client, hardware_address, port, port_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::radius::UNIT;

    fn entry(message: &str) -> String {
        serde_json::json!({ "MESSAGE": message, "_SYSTEMD_UNIT": "freeradius.service" }).to_string()
    }

    #[test]
    fn a_requests_line_names_the_client_the_hardware_address_and_the_port() {
        let line = entry("wrenway-radius-request\t192.0.2.20\t02:00:00:00:00:01\t3\tgi3");

        assert_eq!(
            request(&line),
            Some(Request {
                client: "192.0.2.20".parse().unwrap(),
                hardware_address: "02:00:00:00:00:01".into(),
                port: Some(3),
                port_id: Some("gi3".into()),
            })
        );
    }

    #[test]
    fn a_switch_that_names_no_port_gives_none_and_a_port_name_may_have_spaces() {
        let none = entry("wrenway-radius-request\t192.0.2.20\t02:00:00:00:00:01\t\t");
        let spaced = entry("wrenway-radius-request\t192.0.2.20\t02:00:00:00:00:01\t\tPort 3");

        assert_eq!(request(&none).map(|r| (r.port, r.port_id)), Some((None, None)));
        assert_eq!(request(&spaced).and_then(|r| r.port_id), Some("Port 3".into()));
    }

    #[test]
    fn anything_else_freeradius_logs_is_no_request() {
        assert_eq!(request(&entry("Ready to process requests")), None);
        assert_eq!(request(&entry("wrenway-radius-request\tswitch\t02:00:00:00:00:01\t3\t")), None);
        assert_eq!(request(&entry("wrenway-radius-request\t192.0.2.20\tbob\t3\t")), None);
        assert_eq!(request("not json"), None);
    }

    #[test]
    fn the_journal_followed_is_freeradiuss_units() {
        assert!(JOURNALCTL.contains(&format!("_SYSTEMD_UNIT={UNIT}").as_str()));
    }
}
