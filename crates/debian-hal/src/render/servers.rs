//! The firewall's part in telling which servers the devices use (pure): the rules that copy to the HAL
//! what names a connection's server ([`crate::servers`]), for the groups whose sites are counted
//! ([`wrenway_hal::AccessGroup::sites`]) and no other. A rule that copies decides nothing: the packet goes
//! on to the next one. Without such a group there is none of them.
//!
//! - **Openings:** the first [`OPENING`] packets a device sends of a TCP or UDP connection to the
//!   internet, right before the rule that lets them out.
//! - **Lookups:** the DNS answers a device gets, from the box and from a server on the internet.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use wrenway_hal::Reachability;

use super::nftables::{DNS, is, mark};

/// The `nfnetlink_log` group the packets are copied to, which the HAL listens to.
pub const COPIED_TO: u16 = 390;

/// What the copy of a DNS answer is marked with, to tell it from an opening's packets.
pub const LOOKUP: &str = "lookup";

/// How many of a connection's first packets are copied: TCP's own opening, a ClientHello of two or three
/// packets, and some that were sent again.
const OPENING: u32 = 10;

/// How much of each packet is copied. The NIC's driver may have merged several into one.
const COPIED: u32 = 4096;

/// How many packets a second each rule copies at most, after a burst of as many: more than a home's devices
/// open at once, and little enough for the HAL to read, whatever a device sends.
const MOST_PER_SECOND: u32 = 5000;

/// Each packet is sent on at once: the kernel would else wait up to a second for more to send with it.
const AT_ONCE: u32 = 1;

/// The groups whose sites are counted, by the mark their connections have: a group without the internet
/// has none.
pub fn counted(reachability: &Reachability) -> BTreeMap<u32, String> {
    let groups = reachability.groups.iter().filter(|g| g.sites && g.internet);
    groups.map(|g| (mark(&g.id), g.id.clone())).collect()
}

/// Copies the opening of each connection that `to_the_internet` matches.
pub(super) fn openings(mut to_the_internet: Vec<Value>) -> Vec<Value> {
    to_the_internet.extend([
        is(json!({"meta": {"key": "l4proto"}}), json!({"set": ["tcp", "udp"]})),
        // A connection the kernel hasn't counted from its start has none.
        is(json!({"ct": {"key": "packets", "dir": "original"}}), json!({"range": [1, OPENING]})),
        at_most(),
        json!({"log": {"group": COPIED_TO, "snaplen": COPIED, "queue-threshold": AT_ONCE}}),
    ]);
    to_the_internet
}

/// Copies the DNS answers that `to_a_device` matches, by the port the device asked: the box may answer from
/// another of its own.
pub(super) fn lookups(mut to_a_device: Vec<Value>) -> Vec<Value> {
    to_a_device.extend([
        is(json!({"meta": {"key": "l4proto"}}), json!("udp")),
        is(json!({"ct": {"key": "proto-dst", "dir": "original"}}), json!(DNS)),
        at_most(),
        json!({"log": {"prefix": LOOKUP, "group": COPIED_TO, "snaplen": COPIED, "queue-threshold": AT_ONCE}}),
    ]);
    to_a_device
}

fn at_most() -> Value {
    json!({"limit": {"rate": MOST_PER_SECOND, "burst": MOST_PER_SECOND, "per": "second"}})
}
