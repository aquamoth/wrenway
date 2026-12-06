//! What the appliance worked out or did by itself, logged: the platform's log (on Debian, the
//! journal) holds it, and History holds every change people made (#186). These lines say what;
//! journald stamps when, since the core's log lines carry no time of their own.

use jiff::Zoned;

use super::Shown;
use crate::{
    derive,
    resources::{Block, Infrastructure, Link, LinkSource},
    state::{InfrastructureKind, ItemPort, State},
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

/// The switches and access points found on the network that no link reaches.
fn unplaced(shown: &Shown) -> Vec<&Infrastructure> {
    shown
        .infrastructure
        .iter()
        .filter(|i| matches!(i.spec.kind, InfrastructureKind::Switch | InfrastructureKind::AccessPoint))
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
