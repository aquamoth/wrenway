//! `iperf3` as a client (pure): its arguments, and what its lines of JSON say.

use std::{net::Ipv4Addr, time::Duration};

use serde_json::Value;

/// How long the node's server has to answer: the node only just started it.
pub const SERVES_WITHIN: Duration = Duration::from_secs(5);

/// The arguments that measure one direction to the server at `address`:`port`: 5 seconds, after 1 that
/// doesn't count, told line by line as JSON. With `upload` the server sends (`-R`).
pub fn arguments(address: Ipv4Addr, port: u16, upload: bool) -> Vec<String> {
    let (address, port) = (address.to_string(), port.to_string());
    let mut arguments: Vec<String> =
        ["-c", &address, "-p", &port, "-O", "1", "-t", "5", "--connect-timeout", "3000", "--json-stream"]
            .map(Into::into)
            .into();
    if upload {
        arguments.push("-R".into());
    }
    arguments
}

/// What a line of `iperf3 --json-stream` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The bits a second of the last second.
    Now(u64),
    /// The bits a second that arrived over the whole test.
    Measured(u64),
    /// Why there is no result.
    Failed(String),
}

/// What `line` says, if it says how the test goes.
pub fn event(line: &str) -> Option<Event> {
    let line: Value = serde_json::from_str(line).ok()?;
    let data = &line["data"];
    let bits = |sum: &Value| sum["bits_per_second"].as_f64().map(|bits| bits as u64);
    match line["event"].as_str()? {
        "interval" => bits(&data["sum"]).map(Event::Now),
        "end" => bits(&data["sum_received"]).filter(|bits| *bits > 0).map(Event::Measured),
        "error" => Some(Event::Failed(data.as_str().unwrap_or("iperf3 failed").trim().into())),
        _ => None,
    }
}

/// Whether `why` says that nothing served there yet.
pub fn refused(why: &str) -> bool {
    why.contains("Connection refused")
}

/// Whether `why` says that nothing answered there.
pub fn unanswered(why: &str) -> bool {
    why.contains("unable to connect to server")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_lines_say_how_fast_it_goes_what_arrived_and_why_it_failed() {
        let interval = r#"{"event":"interval","data":{"streams":[],"sum":{"seconds":1.0,"bytes":117440512,"bits_per_second":939458724.3,"omitted":false,"sender":true}}}"#;
        let end = r#"{"event":"end","data":{"sum_sent":{"bits_per_second":941000000.0},"sum_received":{"bits_per_second":936123456.7}}}"#;
        let error = r#"{"event":"error","data":"unable to connect to server - server may have stopped running or use a different port, firewall issue, etc.: Connection refused"}"#;

        assert_eq!(event(interval), Some(Event::Now(939_458_724)));
        assert_eq!(event(end), Some(Event::Measured(936_123_456)), "what arrived, not what was sent");
        assert!(matches!(event(error), Some(Event::Failed(why)) if refused(&why) && unanswered(&why)));
        assert_eq!(event(r#"{"event":"start","data":{}}"#), None);
        assert_eq!(event(r#"{"event":"end","data":{}}"#), None, "one that failed ends with nothing");
        assert_eq!(event("iperf3: something else"), None);
    }

    #[test]
    fn the_node_sends_in_an_upload() {
        let reverse = |upload| arguments(Ipv4Addr::new(192, 0, 2, 30), 5201, upload).contains(&"-R".to_string());

        assert!(reverse(true));
        assert!(!reverse(false));
    }
}
