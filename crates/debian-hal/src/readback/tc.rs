//! What `tc -j` lists on an interface, and how it differs from the HAL's shaping (pure).
//!
//! Only what the HAL sets is compared: the root qdisc (an HTB, `1:`, sending what no class takes
//! straight on), each class's rate and ceiling, each class's fq_codel leaf, and each `fw` filter's
//! mark and class. tc works out bursts and quantums, and fq_codel's settings are its defaults, so
//! they never count, and nor do statistics: the HAL never passes `-s`. This needs iproute2 6.15 or
//! later, whose `-j` lists classes and `fw` filters as JSON.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;

use crate::render::rate_limits::{MAJOR, Shaper, Shaping, class_id, class_mark};

/// An interface's qdiscs, classes and filters, as listed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// The root qdisc: its kind, its handle (`1:`), and for an HTB, its `default` class.
    pub root: Option<Root>,
    /// Each HTB class under `1:`, by its minor.
    pub classes: BTreeMap<u16, Class>,
    /// The kind of the qdisc under each class `1:N`, by `N`.
    pub leaves: BTreeMap<u16, String>,
    /// Every filter on `1:`.
    pub filters: BTreeSet<Filter>,
}

/// A root qdisc.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub kind: String,
    pub handle: String,
    pub default: Option<String>,
}

/// An HTB class's rate and ceiling, in bytes per second, as tc lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Class {
    pub rate: u64,
    pub ceil: u64,
}

/// A filter, as tc would delete it: by its protocol, its preference, its kind and handle (an `fw`
/// filter's handle is the mark it matches), and the class it sends to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Filter {
    pub protocol: String,
    pub pref: u32,
    pub kind: String,
    pub mark: Option<u32>,
    pub class: Option<String>,
}

impl Filter {
    /// The `fw` filter that sends `class`'s mark to it, as the HAL adds it.
    pub fn for_class(class: u16) -> Self {
        Filter {
            protocol: "all".into(),
            pref: 1,
            kind: "fw".into(),
            mark: Some(class_mark(class)),
            class: Some(class_id(class)),
        }
    }
}

impl Root {
    /// Whether it is the HAL's: an HTB at `1:` that sends what no class takes straight on.
    pub fn is_the_hals(&self) -> bool {
        self.kind == "htb" && self.handle == format!("{MAJOR:x}:") && self.default.as_deref() == Some("0")
    }
}

#[derive(Deserialize)]
struct ListedQdisc {
    kind: String,
    handle: String,
    #[serde(default)]
    root: bool,
    parent: Option<String>,
    options: Option<Value>,
}

#[derive(Deserialize)]
struct ListedClass {
    class: String,
    handle: String,
    #[serde(default)]
    rate: u64,
    #[serde(default)]
    ceil: u64,
}

#[derive(Deserialize)]
struct ListedFilter {
    parent: String,
    protocol: String,
    pref: u32,
    kind: String,
    options: Option<ListedFilterOptions>,
}

#[derive(Deserialize)]
struct ListedFilterOptions {
    fw: Option<ListedFw>,
    classid: Option<String>,
}

#[derive(Deserialize)]
struct ListedFw {
    mark: String,
}

/// The listing in `tc -j qdisc show dev X`, `tc -j class show dev X` and `tc -j filter show dev X`'s
/// outputs.
pub fn listing(qdiscs: &str, classes: &str, filters: &str) -> Result<Listing, String> {
    let qdiscs: Vec<ListedQdisc> = serde_json::from_str(qdiscs).map_err(|e| format!("tc's qdiscs: {e}"))?;
    let classes: Vec<ListedClass> = serde_json::from_str(classes).map_err(|e| format!("tc's classes: {e}"))?;
    let filters: Vec<ListedFilter> = serde_json::from_str(filters).map_err(|e| format!("tc's filters: {e}"))?;
    let mut listing = Listing::default();
    for qdisc in qdiscs {
        if qdisc.root {
            let default = qdisc.options.as_ref().and_then(|o| o["default"].as_str()).map(String::from);
            listing.root = Some(Root { kind: qdisc.kind, handle: qdisc.handle, default });
        } else if let Some(class) = qdisc.parent.as_deref().and_then(minor) {
            listing.leaves.insert(class, qdisc.kind);
        }
    }
    for class in classes.into_iter().filter(|c| c.class == "htb") {
        let Some(minor) = minor(&class.handle) else { continue };
        listing.classes.insert(minor, Class { rate: class.rate, ceil: class.ceil });
    }
    let root = format!("{MAJOR:x}:");
    // The bare entry for each preference is its chain's head; the filters have options.
    for filter in filters.into_iter().filter(|f| f.parent == root) {
        let Some(options) = filter.options else { continue };
        let mark = match options.fw {
            Some(fw) => Some(hexadecimal(&fw.mark).ok_or_else(|| format!("tc listed the mark {:?}", fw.mark))?),
            None => None,
        };
        listing.filters.insert(Filter {
            protocol: filter.protocol,
            pref: filter.pref,
            kind: filter.kind,
            mark,
            class: options.classid,
        });
    }
    Ok(listing)
}

/// How what tc lists on each interface (`seen`, by name) differs from `desired`, in the HAL's
/// words; empty when it doesn't. An interface that isn't listed has nothing on it.
pub fn shaping(desired: &Shaping, seen: &BTreeMap<String, Listing>) -> Vec<String> {
    let mut differences = Vec::new();
    let nothing = Listing::default();
    for (interface, shaper) in &desired.shapers {
        differences.extend(
            shaper_differences(shaper, seen.get(interface).unwrap_or(&nothing))
                .into_iter()
                .map(|d| format!("{interface}: {d}")),
        );
    }
    for interface in &desired.unshaped {
        if seen.get(interface).and_then(|l| l.root.as_ref()).is_some_and(|r| r.kind == "htb") {
            differences.push(format!("{interface}: an HTB the HAL no longer shapes with is left"));
        }
    }
    differences
}

fn shaper_differences(shaper: &Shaper, seen: &Listing) -> Vec<String> {
    match &seen.root {
        Some(root) if root.is_the_hals() => {}
        Some(root) => return vec![format!("the root qdisc is {} {}, not the HAL's HTB", root.kind, root.handle)],
        None => return vec!["it has no root qdisc".into()],
    }
    let mut differences = Vec::new();
    for (class, kbps) in &shaper.classes {
        let bytes = u64::from(*kbps) * 125;
        match seen.classes.get(class) {
            None => differences.push(format!("the class {} is missing", class_id(*class))),
            Some(c) if c.rate != bytes || c.ceil != bytes => differences.push(format!(
                "the class {} goes at {} kbit/s (ceiling {}), not {kbps}",
                class_id(*class),
                c.rate / 125,
                c.ceil / 125
            )),
            Some(_) => {}
        }
        if seen.classes.contains_key(class) && seen.leaves.get(class).map(String::as_str) != Some("fq_codel") {
            differences.push(format!("the class {} has no fq_codel leaf", class_id(*class)));
        }
    }
    for class in seen.classes.keys().filter(|c| !shaper.classes.contains_key(c)) {
        differences.push(format!("the class {} isn't the HAL's", class_id(*class)));
    }
    let filters = filters(shaper);
    for filter in filters.difference(&seen.filters) {
        differences.push(format!("the filter for {} is missing", filter.class.as_deref().unwrap_or_default()));
    }
    for filter in seen.filters.difference(&filters) {
        differences.push(format!(
            "a {} filter to {} isn't the HAL's",
            filter.kind,
            filter.class.as_deref().unwrap_or("no class")
        ));
    }
    differences
}

/// The filters `shaper` needs: an `fw` filter per class when it is marked.
pub fn filters(shaper: &Shaper) -> BTreeSet<Filter> {
    if shaper.marked { shaper.classes.keys().map(|c| Filter::for_class(*c)).collect() } else { BTreeSet::new() }
}

/// The minor of a class id under the HAL's HTB: `0x1f3` for `1:1f3`.
fn minor(id: &str) -> Option<u16> {
    let (major, minor) = id.split_once(':')?;
    (u16::from_str_radix(major, 16).ok()? == MAJOR).then_some(())?;
    u16::from_str_radix(minor, 16).ok().filter(|m| *m != 0)
}

/// `0x101f3`.
fn hexadecimal(text: &str) -> Option<u32> {
    u32::from_str_radix(text.strip_prefix("0x")?, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const QDISCS: &str = include_str!("../../testdata/tc-qdisc-wan.json");
    const CLASSES: &str = include_str!("../../testdata/tc-class-wan.json");
    const FILTERS: &str = include_str!("../../testdata/tc-filter-wan.json");
    const BRIDGE_QDISCS: &str = include_str!("../../testdata/tc-qdisc-lan.json");
    const BRIDGE_CLASSES: &str = include_str!("../../testdata/tc-class-lan.json");

    /// The WAN port as recorded: two devices throttled at 1000 kbit/s up, in classes `1:100` and
    /// `1:200`.
    fn wan() -> Listing {
        listing(QDISCS, CLASSES, FILTERS).unwrap()
    }

    fn shaper(classes: &[(u16, u32)], marked: bool) -> Shaper {
        Shaper { classes: classes.iter().copied().collect(), marked }
    }

    fn one(interface: &str, shaper: Shaper, seen: Listing) -> Vec<String> {
        let desired = Shaping { shapers: [(interface.to_string(), shaper)].into(), unshaped: BTreeSet::new() };
        self::shaping(&desired, &[(interface.to_string(), seen)].into())
    }

    #[test]
    fn the_recorded_wan_port_is_read_as_the_hal_shaped_it() {
        let seen = wan();

        assert!(seen.root.as_ref().unwrap().is_the_hals());
        assert_eq!(seen.classes[&0x100], Class { rate: 125_000, ceil: 125_000 });
        assert_eq!(seen.leaves.get(&0x100).map(String::as_str), Some("fq_codel"));
        assert_eq!(seen.filters, [Filter::for_class(0x100), Filter::for_class(0x200)].into());
        assert_eq!(one("wp1", shaper(&[(0x100, 1000), (0x200, 1000)], true), seen), Vec::<String>::new());
    }

    #[test]
    fn the_recorded_bridge_has_no_filters_and_its_leaves_own_flows_never_count() {
        let seen = listing(BRIDGE_QDISCS, BRIDGE_CLASSES, "[]").unwrap();

        assert_eq!(seen.classes.keys().collect::<Vec<_>>(), [&0x100, &0x200], "fq_codel's flows are no classes");
        assert_eq!(one("lan", shaper(&[(0x100, 2000), (0x200, 2000)], false), seen), Vec::<String>::new());
    }

    #[test]
    fn a_new_rate_a_missing_class_and_one_left_over_differ() {
        assert_eq!(
            one("wp1", shaper(&[(0x100, 500), (0x300, 1000)], true), wan()),
            [
                "wp1: the class 1:100 goes at 1000 kbit/s (ceiling 1000), not 500",
                "wp1: the class 1:300 is missing",
                "wp1: the class 1:200 isn't the HAL's",
                "wp1: the filter for 1:300 is missing",
                "wp1: a fw filter to 1:200 isn't the HAL's",
            ]
        );
    }

    #[test]
    fn a_device_with_its_root_qdisc_reset_differs_in_that_alone() {
        let reset = listing(r#"[{"kind":"noqueue","handle":"0:","root":true,"refcnt":2,"options":{}}]"#, "[]", "[]");

        assert_eq!(
            one("wp1", shaper(&[(0x100, 1000)], true), reset.unwrap()),
            ["wp1: the root qdisc is noqueue 0:, not the HAL's HTB"]
        );
        assert_eq!(one("lan", shaper(&[], false), Listing::default()), ["lan: it has no root qdisc"]);
    }

    #[test]
    fn a_leaf_that_isnt_fq_codel_differs() {
        let mut seen = wan();
        seen.leaves.insert(0x100, "pfifo".into());

        assert_eq!(
            one("wp1", shaper(&[(0x100, 1000), (0x200, 1000)], true), seen),
            ["wp1: the class 1:100 has no fq_codel leaf"]
        );
    }

    #[test]
    fn an_htb_left_on_a_port_the_hal_no_longer_shapes_differs_and_its_own_qdisc_doesnt() {
        let desired = Shaping { shapers: BTreeMap::new(), unshaped: ["wp1".to_string(), "wp2".to_string()].into() };
        let noqueue = listing(r#"[{"kind":"noqueue","handle":"0:","root":true,"refcnt":2,"options":{}}]"#, "[]", "[]");
        let seen = [("wp1".to_string(), wan()), ("wp2".to_string(), noqueue.unwrap())].into();

        assert_eq!(shaping(&desired, &seen), ["wp1: an HTB the HAL no longer shapes with is left"]);
    }
}
