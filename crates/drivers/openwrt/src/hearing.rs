//! What an adopted OpenWrt access point and a device on its Wi-Fi hear of each other (#421), over
//! 802.11k: hostapd asks the device for a beacon report, and tells the answers to those who subscribe to
//! it on ubus. Root's session over HTTPS may do neither, so both are done as the forwarding table is
//! read, by a command kept in `luci` ([`crate::table`]), with the device's hardware address and the
//! questions as its arguments.
//!
//! - **Asked about a channel** (mode 1), the device goes there, looks for this Wi-Fi, and tells what it heard
//!   within a fraction of a second. On a channel radar may be on it may only listen (mode 0), which takes as
//!   long as from one beacon to the next.
//! - **Asked for its last scan** (mode 2) it tells its beacon table, which may be old. Every answer carries the
//!   start of the beacon as it was heard, whose timestamp tells an old one from a new.
//! - **One question a second.** The phone tried refuses those that come while it is at one.
//! - **A phone that dozes** misses the question, and those after it wait some 20 seconds: who asks keeps it
//!   awake.
//! - **Radio measurement** is on in the radios' settings ([`crate::wifi`]), and OpenWrt's own
//!   `wpad-basic-mbedtls` has it.

use std::{net::Ipv4Addr, time::Duration};

use serde_json::{Value, json};
use wrenway_adoption::{Band, Failure, Heard, Hearing, Question, Radio, Reach, Told};

use crate::{
    OpenWrt,
    table::{self, Command, Luci},
    ubus::Ubus,
};

/// Asks the device `$1` the questions after it ([`asked`]). For each radio it is on, it tells
/// `on <bssid> <signal> <packets>` with each question, the packets those received from it so far,
/// `told <uptime> <notification>` for each answer, and last `done <uptime>`. LuCI's own rules leave what is
/// between single quotes as it is.
pub const ASK: Command = Command {
    section: "wrenway_hearing",
    name: "Wi-Fi measurement (Wrenway)",
    line: concat!(
        "sh -c '. /usr/share/libubox/jshn.sh; ",
        "a=$1; shift; ",
        r#"look() { ubus call $o get_clients | jsonfilter -e "@.clients[\"$a\"].signal" -e "@.clients[\"$a\"].packets.rx"; }; "#,
        r#"for o in $(ubus list "hostapd.*"); do [ "$(look)" ] || continue; "#,
        "s=$(ubus call $o get_status); ",
        "ubus -S -t $(($# + 1)) subscribe $o | while read -r l; do case $l in *beacon-report*$a*) ",
        r#"read -r u _ </proc/uptime; echo "told $u $l";; esac; done & "#,
        r#"for q; do echo on $(echo "$s" | jsonfilter -e @.bssid) $(look); "#,
        "echo $q | { IFS=: read -r m c n d; json_init; json_add_string addr $a; ",
        r#"json_add_string ssid "$(echo "$s" | jsonfilter -e @.ssid)"; "#,
        "json_add_int mode $m; json_add_int op_class $c; json_add_int channel $n; json_add_int duration $d; ",
        r#"ubus call $o rrm_beacon_req "$(json_dump)" >&2; }; sleep 1; done; wait; done; "#,
        "read -r u _ </proc/uptime; echo done $u' sh"
    ),
    what: "its Wi-Fi measurement",
    arguments: true,
};

/// How long the questions may take. A device that just went from one radio to another is listed on both for
/// a while, and is asked on each in turn, some three seconds each.
const TAKES: Duration = Duration::from_secs(10);

/// An access point that asks its devices.
pub struct Asking {
    luci: Luci,
    radios: Vec<Radio>,
}

impl Asking {
    pub async fn start(driver: &OpenWrt, reach: &Reach, password: &str) -> Result<Asking, Failure> {
        let mut ubus = table::ready(driver, reach, password, &table::READER[1..], &ASK).await?;
        let radios = radios(&mut ubus, reach.at).await?;
        let luci = Luci::sign_in(&ubus, reach.at, password).await?.waiting(TAKES);
        Ok(Asking { luci, radios })
    }
}

#[async_trait::async_trait]
impl Hearing for Asking {
    fn radios(&self) -> &[Radio] {
        &self.radios
    }

    async fn hears(&mut self, hardware_address: &str, questions: &[Question]) -> Result<Option<Heard>, Failure> {
        let address = hardware_address.to_ascii_lowercase();
        if address.split(':').count() != 6 || !address.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') {
            return Err(Failure::new(format!("{address:?} is no hardware address")));
        }
        let arguments: Vec<String> = [address].into_iter().chain(questions.iter().map(asked)).collect();
        let told = self.luci.run(&ASK, &arguments.join(" ")).await?;
        if !told.lines().any(|line| line.starts_with("done ")) {
            return Err(Failure::new("its Wi-Fi measurement didn't finish"));
        }
        Ok(heard(&told))
    }
}

/// A question as [`ASK`] takes it: `mode:operating class:channel:duration`, the duration in units of 1024 µs.
fn asked(question: &Question) -> String {
    let Question::Channel(band, channel) = question else { return "2:81:1:0".into() };
    let radar = *band == Band::Five && (52..=144).contains(channel);
    let class = match (band, channel) {
        (Band::Two, 14) => 82,
        (Band::Two, _) => 81,
        (Band::Five, ..=48) => 115,
        (Band::Five, ..=64) => 118,
        (Band::Five, ..=144) => 121,
        (Band::Five, ..=161) => 124,
        (Band::Five, _) => 125,
        (Band::Six, _) => 131,
    };
    if radar { format!("0:{class}:{channel}:100") } else { format!("1:{class}:{channel}:50") }
}

/// Its radios that serve a network, with the band and the channel each is on.
async fn radios(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Vec<Radio>, Failure> {
    let status = ubus
        .call(at, "luci-rpc", "getWirelessDevices", json!({}))
        .await
        .map_err(|e| e.failure("couldn't read its radios"))?;
    Ok(serving(&status))
}

/// The radios in LuCI's `getWirelessDevices` (`status`) that serve a network.
fn serving(status: &Value) -> Vec<Radio> {
    let devices = status.as_object().into_iter().flat_map(|devices| devices.values());
    let interfaces = devices.flat_map(|device| device["interfaces"].as_array().into_iter().flatten());
    interfaces
        .filter_map(|interface| {
            let bssid = interface["iwinfo"]["bssid"].as_str()?.to_ascii_lowercase();
            let band = Band::of_mhz(interface["iwinfo"]["frequency"].as_u64()?)?;
            let channel = u8::try_from(interface["iwinfo"]["channel"].as_u64()?).ok()?;
            (interface["config"]["mode"] == "ap").then_some(Radio { bssid, band, channel })
        })
        .collect()
}

/// What [`ASK`] told: `None` for a device on none of its radios. One that just changed radios is still
/// listed on the one it left: the one it answered on, or sent something on, is where it is.
fn heard(told: &str) -> Option<Heard> {
    let seconds = |uptime: &str| uptime.parse::<f64>().ok();
    let done = told.lines().find_map(|line| seconds(line.strip_prefix("done ")?))?;
    let mut radios: Vec<Heard> = Vec::new();
    let mut packets = None;
    for line in told.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("on") => {
                let bssid = words.next()?.to_ascii_lowercase();
                if radios.last().is_none_or(|radio| radio.on != bssid) {
                    packets = None;
                    radios.push(Heard {
                        on: bssid,
                        signal_dbm: Vec::new(),
                        active: false,
                        answered: false,
                        told: Vec::new(),
                    });
                }
                let radio = radios.last_mut()?;
                let mut number = || words.next()?.parse::<i64>().ok();
                radio.signal_dbm.extend(number().filter(|dbm| (-120..0).contains(dbm)).map(|dbm| dbm as i32));
                let now = number();
                radio.active |= now.zip(packets).is_some_and(|(now, before)| now > before);
                packets = now;
            }
            Some("told") => {
                let Some(radio) = radios.last_mut() else { continue };
                (radio.active, radio.answered) = (true, true);
                let Some((uptime, report)) = line.strip_prefix("told ").and_then(|told| told.split_once(' ')) else {
                    continue;
                };
                let ago_ms = seconds(uptime).map(|uptime| ((done - uptime).max(0.0) * 1000.0) as u64);
                if let (Some(ago_ms), Ok(report)) = (ago_ms, serde_json::from_str::<Value>(report)) {
                    radio.told.extend(beacon(&report["beacon-report"], ago_ms));
                }
            }
            _ => {}
        }
    }
    radios.into_iter().max_by_key(|radio| (radio.answered, radio.active, radio.signal_dbm.iter().max().copied()))
}

/// One beacon report as hostapd notifies it: `None` for a refusal, one with no signal, and the later
/// parts of a beacon that comes in several.
fn beacon(report: &Value, answered_ago_ms: u64) -> Option<Told> {
    let rcpi = report["rcpi"].as_i64().filter(|rcpi| (1..220).contains(rcpi))?;
    if report["rep-mode"] != 0 {
        return None;
    }
    let (part, stamp) =
        base64(report["report"].as_str().unwrap_or_default()).map(|r| first_heard(&r)).unwrap_or_default();
    if part > 0 {
        return None;
    }
    // When it was heard, where it tells, as the standard has it, else what the beacon itself says.
    let heard_at_us = report["start-time"].as_u64().filter(|start| *start > 0).or(stamp);
    let bssid = report["bssid"].as_str()?.to_ascii_lowercase();
    Some(Told { bssid, signal_dbm: rcpi as i32 / 2 - 110, heard_at_us, answered_ago_ms })
}

/// Which part of a beacon the measurement report `report` has, from 0, and the timestamp that beacon was
/// heard with, which its first part starts with. A report is 26 bytes of its own, then subelements, each
/// with its number, its length and its body: 1 is the beacon as it was heard, 2 which part of it.
fn first_heard(report: &[u8]) -> (u8, Option<u64>) {
    let mut rest = report.get(26..).unwrap_or_default();
    let (mut part, mut stamp) = (0, None);
    while let [number, length, body @ ..] = rest {
        let (body, after) = body.split_at((*length as usize).min(body.len()));
        match number {
            1 => stamp = body.first_chunk().map(|bytes| u64::from_le_bytes(*bytes)),
            2 => part = body.get(1).map_or(0, |part| part & 0x7f),
            _ => {}
        }
        rest = after;
    }
    (part, stamp.filter(|stamp| *stamp > 0))
}

/// `text` out of base64, its line breaks left out.
fn base64(text: &str) -> Option<Vec<u8>> {
    let (mut bytes, mut bits, mut held) = (Vec::new(), 0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: &str = "06:00:00:00:00:31";

    /// Notifications as hostapd 2.12 sends them for a real phone's answer, its addresses made up: the
    /// first part of a beacon heard at 1 035.622308 s of its clock, and the second.
    const FIRST: &str = r#"{ "beacon-report": {"address":"02:00:00:00:00:aa","op-class":128,"channel":36,"start-time":0,"duration":0,"report-info":14,"rcpi":146,"rsni":255,"bssid":"06:00:00:00:00:31","antenna-id":0,"parent-tsf":0,"rep-mode":0,"report":"gCQAAAAAAAAAAAAADpL/BgAAAAAxAAAAAAABDKRXuj0AAAAAZAAxEQICAQA="} }"#;
    const REFUSED: &str = r#"{ "beacon-report": {"address":"02:00:00:00:00:aa","op-class":0,"channel":0,"start-time":0,"duration":0,"report-info":128,"rcpi":0,"rsni":0,"bssid":"00:00:00:00:00:00","antenna-id":0,"parent-tsf":0,"rep-mode":4,"report":"AAAAAAAAAAAAAAAAgAAAAAAAAAAAAAAAAAA=\n"} }"#;

    fn second() -> String {
        FIRST.replace(
            "gCQAAAAAAAAAAAAADpL/BgAAAAAxAAAAAAABDKRXuj0AAAAAZAAxEQICAQA=",
            "gCQAAAAAAAAAAAAADpL/BgAAAAAxAAAAAAABA/8HJAICAYE=",
        )
    }

    #[test]
    fn a_phones_answer_is_each_radio_once_with_when_it_heard_it() {
        let told = format!(
            "on {ON} -45 90\ntold 100.02 {FIRST}\ntold 100.03 {}\ntold 100.03 {REFUSED}\non {ON} -47 97\ndone 102.02\n",
            second()
        );

        let heard = heard(&told).unwrap();

        assert_eq!(
            (heard.on.as_str(), heard.signal_dbm, heard.active, heard.answered),
            (ON, vec![-45, -47], true, true)
        );
        let phone = Told { bssid: ON.into(), signal_dbm: -37, heard_at_us: Some(1_035_622_308), answered_ago_ms: 2000 };
        assert_eq!(heard.told, [phone]);
    }

    #[test]
    fn a_channel_is_asked_for_in_its_operating_class() {
        let channels = [(Band::Two, 1), (Band::Five, 48), (Band::Five, 52), (Band::Five, 100), (Band::Five, 149)];
        let told = channels.map(|(band, channel)| asked(&Question::Channel(band, channel)));
        assert_eq!(told, ["1:81:1:50", "1:115:48:50", "0:118:52:100", "0:121:100:100", "1:124:149:50"]);
        assert_eq!(asked(&Question::Channel(Band::Six, 37)), "1:131:37:50");
        assert_eq!(asked(&Question::LastScan), "2:81:1:0");
    }

    #[test]
    fn a_device_elsewhere_is_heard_nowhere_and_one_that_dozes_tells_nothing() {
        assert_eq!(heard("done 102.02\n"), None);
        let dozing = heard(&format!("on {ON} -45 90\non {ON}\ndone 102.02\n")).unwrap();
        assert_eq!((dozing.signal_dbm, dozing.active, dozing.answered, dozing.told), (vec![-45], false, false, vec![]));
        let refuses = heard(&format!("on {ON} -45 90\ntold 100.02 {REFUSED}\ndone 102.02\n")).unwrap();
        assert_eq!((refuses.answered, refuses.told), (true, vec![]));
        assert_eq!(heard(""), None, "cut short");
    }

    #[test]
    fn one_listed_on_two_radios_is_on_the_one_it_answered_or_sent_something_on() {
        let left = "0a:00:00:00:00:31";
        let listed = format!("on {left} -30 90\non {left} -30 90\n");
        let told = format!("{listed}on {ON} -60 5\ntold 5.00 {FIRST}\non {ON} -60 5\ndone 6.00\n");
        assert_eq!(heard(&told).unwrap().on, ON);
        assert_eq!(heard(&format!("{listed}on {ON} -60 5\non {ON} -60 6\ndone 6.00\n")).unwrap().on, ON);
    }

    #[test]
    fn an_answer_that_is_no_report_is_left_out() {
        for not in ["{", r#"{"beacon-report":{"rcpi":255,"rep-mode":0}}"#, r#"{"beacon-report":{"rcpi":90}}"#] {
            assert_eq!(heard(&format!("on {ON} -45 90\ntold 1.0 {not}\ndone 2.0\n")).unwrap().told, []);
        }
        assert_eq!(base64("AP8="), Some(vec![0, 255]));
        assert_eq!(base64("A?"), None);
        assert_eq!(first_heard(&[0; 10]), (0, None), "cut short");
        assert_eq!(first_heard(&[&[0; 26][..], &[1, 40, 7, 7]].concat()), (0, None), "cut short in the beacon");
    }
}
