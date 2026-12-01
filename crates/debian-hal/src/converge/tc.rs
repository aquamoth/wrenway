//! The tc converger: brings each interface's qdiscs, classes and filters to the HAL's shaping in one
//! `tc -batch`, with the smallest change, and changes nothing when they already are so.
//!
//! - An interface without the HAL's HTB gets it (`qdisc replace`); an HTB of another form is
//!   deleted first. Either way its classes are made afresh.
//! - A class with a new limit is changed in place (`class change`), keeping its queue; a new one is
//!   added with its fq_codel leaf; one nobody needs goes, after the filter that sends to it.
//! - An `fw` filter per class on the WAN port; any other filter there goes.
//! - An HTB left on a port the HAL no longer shapes (the WAN moved) is deleted.
//!
//! [`plan`] works out the commands (pure); [`converge`] carries them out and reads tc back.

use std::collections::BTreeMap;

use crate::{
    readback::tc::{self as readback, Filter, Listing},
    render::rate_limits::{Shaper, Shaping, class_id},
    tools,
};

/// The `tc -batch` lines that bring what tc lists on each interface now (`seen`, by name) to
/// `desired`. None when there is nothing to change.
pub fn plan(desired: &Shaping, seen: &BTreeMap<String, Listing>) -> Vec<String> {
    let mut lines = Vec::new();
    let nothing = Listing::default();
    for (interface, shaper) in &desired.shapers {
        lines.extend(shaper_plan(interface, shaper, seen.get(interface).unwrap_or(&nothing)));
    }
    for interface in &desired.unshaped {
        if seen.get(interface).and_then(|l| l.root.as_ref()).is_some_and(|r| r.kind == "htb") {
            lines.push(format!("qdisc del dev {interface} root"));
        }
    }
    lines
}

fn shaper_plan(dev: &str, shaper: &Shaper, seen: &Listing) -> Vec<String> {
    let mut lines = Vec::new();
    let fresh = Listing::default();
    let seen = match &seen.root {
        Some(root) if root.is_the_hals() => seen,
        root => {
            if root.as_ref().is_some_and(|r| r.kind == "htb") {
                lines.push(format!("qdisc del dev {dev} root"));
            }
            lines.push(format!("qdisc replace dev {dev} root handle 1: htb default 0"));
            &fresh
        }
    };
    let filters = readback::filters(shaper);
    for filter in seen.filters.difference(&filters) {
        let handle = filter.mark.map(|m| format!(" handle {m:#x} {}", filter.kind)).unwrap_or_default();
        lines.push(format!("filter del dev {dev} parent 1: protocol {} prio {}{handle}", filter.protocol, filter.pref));
    }
    for class in seen.classes.keys().filter(|c| !shaper.classes.contains_key(c)) {
        lines.push(format!("class del dev {dev} classid {}", class_id(*class)));
    }
    for (class, kbps) in &shaper.classes {
        let id = class_id(*class);
        let limit = format!("htb rate {kbps}kbit ceil {kbps}kbit");
        let bytes = u64::from(*kbps) * 125;
        match seen.classes.get(class) {
            None => lines.push(format!("class add dev {dev} parent 1: classid {id} {limit}")),
            Some(c) if c.rate != bytes || c.ceil != bytes => {
                lines.push(format!("class change dev {dev} parent 1: classid {id} {limit}"))
            }
            Some(_) => {}
        }
        if seen.leaves.get(class).map(String::as_str) != Some("fq_codel") {
            lines.push(format!("qdisc replace dev {dev} parent {id} handle {class:x}: fq_codel"));
        }
    }
    for filter in filters.difference(&seen.filters) {
        lines.push(add_filter(dev, filter));
    }
    lines
}

fn add_filter(dev: &str, filter: &Filter) -> String {
    format!(
        "filter add dev {dev} parent 1: protocol {} prio {} handle {:#x} {} classid {}",
        filter.protocol,
        filter.pref,
        filter.mark.unwrap_or_default(),
        filter.kind,
        filter.class.as_deref().unwrap_or_default()
    )
}

/// Converges every interface to `desired`, then reads tc back. Fails, saying how it still differs,
/// when it doesn't match.
pub async fn converge(desired: &Shaping) -> Result<(), String> {
    let seen = listings(desired).await?;
    let lines = plan(desired, &seen);
    if !lines.is_empty() {
        tracing::info!("shaping: {}", lines.join("; "));
        tools::tc_batch(&lines).await?;
    }
    let differences = readback::shaping(desired, &listings(desired).await?);
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("the rate limits didn't converge: {}", differences.join("; ")))
    }
}

/// How the HTBs differ from `desired` now, for the drift loop.
pub async fn drifted(desired: &Shaping) -> Result<Vec<String>, String> {
    Ok(readback::shaping(desired, &listings(desired).await?))
}

/// What tc lists on each interface the HAL shapes, and on each it doesn't that is there now.
async fn listings(desired: &Shaping) -> Result<BTreeMap<String, Listing>, String> {
    let mut seen = BTreeMap::new();
    for interface in desired.shapers.keys() {
        seen.insert(interface.clone(), tools::tc_listing(interface).await?);
    }
    for interface in &desired.unshaped {
        // A port being replugged may be gone for a moment: there is nothing on it then.
        if let Ok(listing) = tools::tc_listing(interface).await {
            seen.insert(interface.clone(), listing);
        }
    }
    Ok(seen)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::readback::tc::listing;

    const QDISCS: &str = include_str!("../../testdata/tc-qdisc-wan.json");
    const CLASSES: &str = include_str!("../../testdata/tc-class-wan.json");
    const FILTERS: &str = include_str!("../../testdata/tc-filter-wan.json");
    const NOQUEUE: &str = r#"[{"kind":"noqueue","handle":"0:","root":true,"refcnt":2,"options":{}}]"#;

    /// The WAN port as recorded: classes `1:100` and `1:200` at 1000 kbit/s, each with its filter.
    fn wan() -> Listing {
        listing(QDISCS, CLASSES, FILTERS).unwrap()
    }

    fn upload(classes: &[(u16, u32)]) -> Shaping {
        let shaper = Shaper { classes: classes.iter().copied().collect(), marked: true };
        Shaping { shapers: [("wp1".to_string(), shaper)].into(), unshaped: BTreeSet::new() }
    }

    fn on(interface: &str, listing: Listing) -> BTreeMap<String, Listing> {
        [(interface.to_string(), listing)].into()
    }

    #[test]
    fn the_same_shaping_again_changes_nothing() {
        assert_eq!(plan(&upload(&[(0x100, 1000), (0x200, 1000)]), &on("wp1", wan())), Vec::<String>::new());
    }

    #[test]
    fn a_bare_interface_gets_the_htb_then_each_class_with_its_leaf_then_its_filter() {
        let fresh = listing(NOQUEUE, "[]", "[]").unwrap();

        assert_eq!(
            plan(&upload(&[(0x1f3, 1000)]), &on("wp1", fresh)),
            [
                "qdisc replace dev wp1 root handle 1: htb default 0",
                "class add dev wp1 parent 1: classid 1:1f3 htb rate 1000kbit ceil 1000kbit",
                "qdisc replace dev wp1 parent 1:1f3 handle 1f3: fq_codel",
                "filter add dev wp1 parent 1: protocol all prio 1 handle 0x101f3 fw classid 1:1f3",
            ]
        );
    }

    #[test]
    fn a_new_limit_is_a_class_change_and_a_lifted_one_deletes_its_filter_before_its_class() {
        assert_eq!(
            plan(&upload(&[(0x100, 500)]), &on("wp1", wan())),
            [
                "filter del dev wp1 parent 1: protocol all prio 1 handle 0x10200 fw",
                "class del dev wp1 classid 1:200",
                "class change dev wp1 parent 1: classid 1:100 htb rate 500kbit ceil 500kbit",
            ]
        );
    }

    #[test]
    fn a_download_shaper_has_no_filters_so_any_there_goes() {
        let shaping = Shaping {
            shapers: [("lan".to_string(), Shaper { classes: [(0x100, 1000), (0x200, 1000)].into(), marked: false })]
                .into(),
            unshaped: BTreeSet::new(),
        };

        assert_eq!(
            plan(&shaping, &on("lan", wan())),
            [
                "filter del dev lan parent 1: protocol all prio 1 handle 0x10100 fw",
                "filter del dev lan parent 1: protocol all prio 1 handle 0x10200 fw",
            ]
        );
    }

    #[test]
    fn an_htb_of_another_form_is_deleted_and_made_afresh() {
        let mut other = wan();
        other.root.as_mut().unwrap().default = Some("10".into());

        let lines = plan(&upload(&[(0x100, 1000)]), &on("wp1", other));

        assert_eq!(&lines[..2], ["qdisc del dev wp1 root", "qdisc replace dev wp1 root handle 1: htb default 0"]);
        assert_eq!(lines.len(), 5, "the class, its leaf and its filter again: {lines:?}");
    }

    #[test]
    fn the_htb_on_a_port_that_is_no_longer_the_wan_is_deleted_and_nothing_else_is_touched() {
        let shaping = Shaping { shapers: BTreeMap::new(), unshaped: ["wp1".to_string(), "wp2".to_string()].into() };
        let seen = [("wp1".to_string(), wan()), ("wp2".to_string(), listing(NOQUEUE, "[]", "[]").unwrap())].into();

        assert_eq!(plan(&shaping, &seen), ["qdisc del dev wp1 root"]);
    }
}
