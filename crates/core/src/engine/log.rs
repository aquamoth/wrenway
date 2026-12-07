//! What the appliance worked out or did by itself, logged: the platform's log (on Debian, the
//! journal) holds it, and History holds every change people made (#186). These lines say what;
//! journald stamps when, since the core's log lines carry no time of their own.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Zoned;

use super::Shown;
use crate::{
    derive,
    observations::SeenDevice,
    resources::{Block, Infrastructure, Link, LinkSource},
    state::{DeviceId, InfrastructureKind, ItemPort, LanSubnet, State},
};

/// Logs what changed in the wiring from `before` to `now`: each inferred switch drawn or gone, and
/// each link worked out or gone. A link's speed or signal changing is no new link.
pub(super) fn wiring(before: &Shown, now: &Shown) {
    let inferred = |shown: &Shown| -> Vec<(String, String)> {
        shown
            .infrastructure
            .iter()
            .filter(|i| i.spec.kind == InfrastructureKind::InferredSwitch)
            .map(|i| (i.id.to_string(), i.spec.name.clone()))
            .collect()
    };
    let (was, is) = (inferred(before), inferred(now));
    for (id, name) in is.iter().filter(|(id, _)| !was.iter().any(|(w, _)| w == id)) {
        tracing::info!("drew an inferred switch, {name:?} (item {id}): several hardware addresses are heard there");
    }
    for (id, name) in was.iter().filter(|(id, _)| !is.iter().any(|(i, _)| i == id)) {
        tracing::info!("the inferred switch {name:?} (item {id}) is gone");
    }
    let ends = |link: &Link| (link.id.clone(), link.status.ends.clone());
    let (was, is): (Vec<_>, Vec<_>) = (before.links.iter().map(ends).collect(), now.links.iter().map(ends).collect());
    for link in now.links.iter().filter(|l| !was.contains(&ends(l))) {
        tracing::info!("worked out a link: {}, from {}", between(&link.status.ends, now), source(link.status.source));
    }
    for link in before.links.iter().filter(|l| !is.contains(&ends(l))) {
        tracing::info!("the link {} is gone", between(&link.status.ends, before));
    }
    // A switch or an access point that the wiring can't place is a fault to see, never a silent
    // gap on the map (#189).
    let (was, is) = (unplaced(before), unplaced(now));
    for item in is.iter().filter(|i| !was.iter().any(|w| w.id == i.id)) {
        tracing::warn!(
            "the {} {:?} (item {}, {} at {}) is linked to nothing: the box hears its hardware address on none of \
             its ports, and no switch or access point tells where it is, so the map can't place it",
            kind(item.spec.kind),
            item.spec.name,
            item.id,
            item.status.hardware_address.as_deref().unwrap_or("no hardware address"),
            item.status.ip_address.as_deref().unwrap_or("no address"),
        );
    }
}

/// The switches and access points online that no link reaches.
fn unplaced(shown: &Shown) -> Vec<&Infrastructure> {
    shown
        .infrastructure
        .iter()
        .filter(|i| matches!(i.spec.kind, InfrastructureKind::Switch | InfrastructureKind::AccessPoint))
        // One offline, or with no HAL to hear it (#204), is no fault of the wiring.
        .filter(|i| i.status.online)
        .filter(|i| {
            !shown.links.iter().any(|l| l.status.ends.iter().any(|end| end.item.to_string() == i.id.to_string()))
        })
        .collect()
}

/// A kind of item, as the log says it.
fn kind(kind: InfrastructureKind) -> &'static str {
    match kind {
        InfrastructureKind::AccessPoint => "access point",
        InfrastructureKind::Switch => "switch",
        InfrastructureKind::InferredSwitch => "inferred switch",
        _ => "item",
    }
}

/// A link's ends, by the names people know their items by: `"Router" port 2 to "Inferred switch on
/// port 2"`.
fn between(ends: &[ItemPort], shown: &Shown) -> String {
    let end = |end: &ItemPort| {
        let item = name(&shown.infrastructure, &end.item.to_string());
        match end.port {
            Some(port) => format!("{item} port {port}"),
            None => item,
        }
    };
    ends.iter().map(end).collect::<Vec<_>>().join(" to ")
}

/// The name of item `id`, or its id when there is none.
fn name(infrastructure: &[Infrastructure], id: &str) -> String {
    infrastructure
        .iter()
        .find(|i| i.id.to_string() == id)
        .map_or_else(|| format!("item {id}"), |i| format!("{:?}", i.spec.name))
}

/// Where a link was worked out from, in a few words.
fn source(source: LinkSource) -> &'static str {
    match source {
        LinkSource::BoxPort => "what the box hears on its port",
        LinkSource::SeveralAddresses => "several hardware addresses heard behind one port",
        LinkSource::Lldp => "LLDP",
        LinkSource::ForwardingTable => "a switch's forwarding table",
        LinkSource::WifiClient => "an access point's Wi-Fi clients",
    }
}

/// Logs each schedule block that started or ended as the HAL's clock went from `earlier` to `now`,
/// in `state`. A first reading, with nothing earlier, logs nothing: the core just started, and no
/// block started or ended for it.
pub(super) fn blocks(state: &State, earlier: Option<&Zoned>, now: Option<&Zoned>) {
    let (Some(earlier), Some(now)) = (earlier, now) else { return };
    let running = |at: &Zoned| -> Vec<Block> {
        derive::blocks(state, at).into_iter().filter(|b| derive::runs_at(b, at)).collect()
    };
    let key = |block: &Block| (block.schedule.clone(), block.scheduled_start.0.timestamp());
    let (was, is) = (running(earlier), running(now));
    for block in is.iter().filter(|b| !was.iter().any(|w| key(w) == key(b))) {
        tracing::info!("{} started: it turns off the internet of {}", schedule(state, block), groups(state, block));
    }
    for block in was.iter().filter(|w| !is.iter().any(|b| key(b) == key(w))) {
        tracing::info!("{} ended", schedule(state, block));
    }
}

/// A block, as the log names it: `the block of schedule "Bedtime" from 21:00 to 07:00`, by the
/// clocks at home.
fn schedule(state: &State, block: &Block) -> String {
    let name = state.schedules.get(&block.schedule).map_or(block.schedule.to_string(), |s| format!("{:?}", s.name));
    let (start, end) = (block.start.0.strftime("%H:%M"), block.end.0.strftime("%H:%M"));
    format!("the block of schedule {name} from {start} to {end}")
}

/// The access groups a block's schedule covers, by name: `"Home" and "Visitors"`.
fn groups(state: &State, block: &Block) -> String {
    let names: Vec<String> = state
        .schedules
        .get(&block.schedule)
        .map(|s| s.groups.iter().map(|g| state.groups.get(g).map_or(g.to_string(), |g| format!("{:?}", g.name))))
        .into_iter()
        .flatten()
        .collect();
    match names.as_slice() {
        [] => "no access group".into(),
        [one] => format!("access group {one}"),
        [rest @ .., last] => format!("access groups {} and {last}", rest.join(", ")),
    }
}

/// A device as the log names it, and where it is served from: what one hand-over compares with the
/// last (#196).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Placed {
    /// `device "tablet" (02:00:00:00:00:01)`.
    device: String,
    served: derive::Served,
    /// Whether that is where a newcomer is served from, where a device the core hasn't heard of yet
    /// gets its first address: Untrusted's subnet from Activate on (#206), the LAN subnet before.
    newcomers: bool,
    /// `access group "Home"'s subnet 192.168.42.0/24`.
    words: String,
}

/// Every device `state` knows of `seen`, as the log names it, by where it is served from now.
pub(super) fn placed(state: &State, seen: &[SeenDevice]) -> BTreeMap<DeviceId, Placed> {
    derive::known_devices(state, seen)
        .iter()
        .filter_map(|seen| {
            let served = derive::served(state, seen)?;
            let words = derive::served_words(state, &served);
            let newcomers = derive::newcomers_served(state).as_ref() == Some(&served);
            Some((seen.id.clone(), Placed { device: device(state, seen), served, newcomers, words }))
        })
        .collect()
}

/// A device as the log names it: `device "tablet" (02:00:00:00:00:01)`.
pub(super) fn device(state: &State, seen: &SeenDevice) -> String {
    let name = derive::device_spec(state, seen).name;
    format!("device {name:?} ({})", seen.hardware_addresses.join(", "))
}

/// Logs each device served from another subnet than at the last hand-over (`before`, in a state
/// `activated` or not), and why: Activate, a move to another access group, its group given another
/// subnet. Gives that why for each, which the line of its new address repeats once it has one
/// ([`new_address`]). A device new since then logs nothing here, since its first lease is logged, but
/// one served from another subnet than newcomers are got that first lease where newcomers are served
/// (Untrusted's subnet from Activate on, #206, the LAN subnet before), before the core knew it,
/// which is its why. A device that stays in Home through Activate, on a box
/// whose LAN subnet is Home's (#203), is served from where it was, and logs nothing.
pub(super) fn served(
    (before, was_activated): (&BTreeMap<DeviceId, Placed>, bool),
    (now, activated): (&BTreeMap<DeviceId, Placed>, bool),
) -> Vec<(DeviceId, String)> {
    let mut whys = Vec::new();
    for (id, is) in now {
        let Some(was) = before.get(id) else {
            if !is.newcomers {
                let why = "it was new, so its first address came from where newcomers are served";
                whys.push((id.clone(), why.to_string()));
            }
            continue;
        };
        if was.served == is.served {
            continue;
        }
        let why = match (&was.served.group, &is.served.group) {
            _ if activated && !was_activated => "Activate".to_string(),
            (Some(from), Some(to)) if from != to => {
                format!("it moved from {} to {}", group(&was.words), group(&is.words))
            }
            (Some(_), Some(_)) => format!("{} was given another subnet", group(&is.words)),
            (None, Some(_)) => format!("{} has a subnet of its own now", group(&is.words)),
            (Some(_), None) => "it is served from the LAN subnet again".to_string(),
            (None, None) => "the LAN subnet changed".to_string(),
        };
        tracing::info!("{} is served from {} now, after {}: {why}", is.device, is.words, was.words);
        whys.push((id.clone(), why));
    }
    whys
}

/// Every device in `now` served from another subnet than in `before`, the last hand-over, or new
/// since: each is handed over to where it is served from now (#200).
pub(super) fn moved(before: &BTreeMap<DeviceId, Placed>, now: &BTreeMap<DeviceId, Placed>) -> BTreeSet<DeviceId> {
    now.iter()
        .filter(|(id, is)| before.get(*id).is_none_or(|was| was.served != is.served))
        .map(|(id, _)| id.clone())
        .collect()
}

/// A device that holds an address from another of the appliance's subnets than the one it is served
/// from, as the log names it: `device "tablet" (02:00:00:00:00:01) at 192.168.7.23, served from
/// 192.168.42.0/24` (#200).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Holding(String);

/// Each device `state` knows of `seen` that holds an address from another of the appliance's
/// subnets than the one it is served from.
pub(super) fn holding(state: &State, seen: &[SeenDevice]) -> BTreeMap<DeviceId, Holding> {
    derive::known_devices(state, seen)
        .iter()
        .filter_map(|seen| {
            let to = derive::holds_old(state, seen)?;
            let address = seen.ip_address.as_deref().unwrap_or_default();
            Some((seen.id.clone(), Holding(format!("{} at {address}, served from {to}", device(state, seen)))))
        })
        .collect()
}

/// Logs that the core can't tell when the devices `holding` were handed over to the subnet each is
/// served from: it started since (or the HAL connected again while one was moved), so it gives each
/// a full lease from now, and warns late if one doesn't follow, never falsely (#200).
pub(super) fn cant_tell(holding: &[&Holding]) {
    if holding.is_empty() {
        return;
    }
    let devices = holding.iter().map(|h| h.0.as_str()).collect::<Vec<_>>().join("; ");
    tracing::info!(
        "the core can't tell when these devices were handed over to the subnet each is served from, since it \
         started (or the HAL connected again) after that: {devices}. Each has a full lease from now to take its \
         new address, so a warning that one didn't follow may come late, never falsely"
    );
}

/// The access group in where a device is served from: `access group "Home"` of `access group
/// "Home"'s subnet 192.168.42.0/24`.
fn group(words: &str) -> &str {
    words.split_once("'s subnet").map_or(words, |(group, _)| group)
}

/// Logs `seen`'s new address, which its latest lease gave, with its old one and, when the core
/// knows it, why it changed ([`served`]).
pub(super) fn new_address(state: &State, seen: &SeenDevice, old: &str, why: Option<&str>) {
    let new = seen.ip_address.as_deref().unwrap_or_default();
    let why = why.map(|why| format!(": {why}")).unwrap_or_default();
    tracing::info!(
        "{} has a new address, {new} in {}, after {old} in {}{why}",
        device(state, seen),
        derive::subnet_words(state, new),
        derive::subnet_words(state, old),
    );
}

/// Logs a warning for `seen`, which renewed an address from one of the appliance's subnets other
/// than the one it is served from (`to`), after it was handed over there: the DHCP server should
/// have refused it, so that it asks again. A lease the server only told again (as it starts or
/// reloads, which a hand-over does) is no renewal, nor is one it granted before the hand-over (#200).
pub(super) fn renewed_old(state: &State, seen: &SeenDevice, to: &LanSubnet) {
    let address = seen.ip_address.as_deref().unwrap_or_default();
    tracing::warn!(
        "{} renewed {address} in {}, although it is served from {to} now: it didn't follow, and its old address \
         no longer answers",
        device(state, seen),
        derive::subnet_words(state, address),
    );
}

/// Logs a warning for each device past the time it had to take its new address (`overdue`), from
/// `before` to `now`: it still holds its old one, which no longer answers (#197).
pub(super) fn overdue(before: &Shown, now: &Shown) {
    let was_overdue = |id: &DeviceId| {
        before.devices.iter().any(|d| d.id == *id && d.status.moving.as_ref().is_some_and(|m| m.overdue))
    };
    for device in now.devices.iter().filter(|d| !was_overdue(&d.id)) {
        let Some(moving) = device.status.moving.as_ref().filter(|m| m.overdue) else { continue };
        tracing::warn!(
            "device {:?} ({}) still holds {} past the end of its lease, so it didn't follow to {}: it asked for no new \
             address, and its old one no longer answers; reconnecting or restarting it makes it ask",
            device.spec.name,
            device.status.hardware_addresses.join(", "),
            device.status.ip_address.as_deref().unwrap_or("no address"),
            moving.subnet,
        );
    }
}
