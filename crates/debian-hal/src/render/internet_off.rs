//! Internet off (pure): the marks of the groups whose internet is off now in, one set and one
//! chain of the HAL's `inet` table ([`super::nftables`]) out.
//!
//! - **`internet_off`**, a set of marks: the groups whose internet is off, by the mark each puts
//!   on the connections its devices open ([`mark`]). The HAL's own timers take a group out when its
//!   `until` comes ([`crate::internet_off`]), never an nft timeout.
//! - **`internet_off`**, a chain hooked on `forward` just before the reachability's own
//!   (priority -10): it drops every packet routed through the box whose connection carries such a
//!   mark, both ways, open connections included, but what it routes between the LAN's own subnets,
//!   from one group to another (#454). So nothing but the internet is touched: what reaches the box
//!   (management, DNS, DHCP) and what passes between devices at home follow the reachability area
//!   alone.
//! - **`internet_off_tunnel`**, a chain hooked on `input` just before the reachability's own: it drops
//!   what comes from such a group's devices through a tunnel to a VPN's plugin ([`TUNNEL`]), which would
//!   take them to the internet as the box's own traffic, where the plugin is let ("Use home's internet
//!   from outside" of Tailscale's). A device at home needs no tunnel to reach the box or its peers.
//!
//! Who is off is the set's elements, added and deleted like the groups', so turning a group's
//! internet off or on changes nothing else and loads no rules.
//!
//! [`mark`]: super::nftables::mark

use std::collections::BTreeSet;

use serde_json::json;

use super::nftables::{Chain, Element, Hook, LanSide, MARK, Set, TUNNEL, Table, accept, drop, is, payload};
use crate::drift::Area;

/// The name of the set, and of the chain.
pub const NAME: &str = "internet_off";

/// The name of the chain that cuts the tunnels.
const TUNNELS: &str = "internet_off_tunnel";

/// The priority of the chains: on `forward` and `input`, before the reachability's chain (0), so a reply it
/// would let through is dropped first.
const CUTTING: i32 = -10;

/// Adds the set of the groups whose internet is off (`marks`) and the chains that cut them off to
/// the HAL's `inet` table, on the `lan` side.
pub fn add(inet: &mut Table, lan: &LanSide, marks: &BTreeSet<u32>) {
    inet.sets.push(Set {
        name: NAME.into(),
        area: Area::InternetOff,
        key: MARK,
        map: None,
        elements: marks.iter().map(|m| Element::mark(*m)).collect(),
    });
    let off = || is(json!({"ct": {"key": "mark"}}), json!(format!("@{NAME}")));
    let mut cut = |name: &str, hook: &'static str, rules| {
        inet.chains.push(Chain {
            name: name.into(),
            hook: Some(Hook { kind: "filter", hook, priority: CUTTING, policy: "accept", device: None }),
            rules,
        });
    };
    let at_home = vec![lan.matches("iifname"), lan.matches("oifname"), accept()];
    cut(NAME, "forward", vec![at_home, vec![off(), drop()]]);
    cut(TUNNELS, "input", vec![vec![is(payload("udp", "dport"), json!(TUNNEL)), off(), drop()]]);
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::{
        converge::nftables::{Loaded, must_load, plan},
        readback::nftables::{firewall, listing},
        render::nftables::{Family, Ruleset, mark, ruleset, tests::reachability},
    };

    /// What nft listed in the behaviour suite's box with Home's internet off.
    const RECORDED: &str = include_str!("../../testdata/nft-internet-off.json");

    fn rendered(marks: &[u32]) -> Ruleset {
        let mut ruleset = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let inet = ruleset.tables.iter_mut().find(|t| t.family == Family::Inet).unwrap();
        add(inet, &Default::default(), &marks.iter().copied().collect());
        ruleset
    }

    #[test]
    fn the_groups_whose_internet_is_off_are_a_set_of_their_marks_whose_connections_are_dropped_when_routed() {
        let ruleset = rendered(&[mark("home")]);
        let inet = ruleset.tables.iter().find(|t| t.family == Family::Inet).unwrap();

        let set = inet.sets.iter().find(|s| s.name == "internet_off").unwrap();
        assert_eq!(set.key, MARK);
        assert_eq!(set.elements, [Element::mark(mark("home"))].into());
        let chain = inet.chains.iter().find(|c| c.name == "internet_off").unwrap();
        let hook = chain.hook.as_ref().unwrap();
        assert_eq!((hook.hook, hook.priority, hook.policy), ("forward", -10, "accept"), "before the forward chain");
        let off = is(json!({"ct": {"key": "mark"}}), json!("@internet_off"));
        let lan = |key: &str| is(json!({"meta": {"key": key}}), json!("lan"));
        let at_home = vec![lan("iifname"), lan("oifname"), accept()];
        assert_eq!(chain.rules, [at_home, vec![off.clone(), drop()]], "but between the LAN's own subnets");
        let tunnels = inet.chains.iter().find(|c| c.name == "internet_off_tunnel").unwrap();
        let hook = tunnels.hook.as_ref().unwrap();
        assert_eq!((hook.hook, hook.priority, hook.policy), ("input", -10, "accept"), "before the input chain");
        assert_eq!(tunnels.rules, [vec![is(payload("udp", "dport"), json!(41641)), off, drop()]]);
        assert_eq!(
            set.declaration(Family::Inet),
            json!({"set": {"family": "inet", "table": "wrenway", "name": "internet_off", "type": "mark"}})
        );
    }

    #[test]
    fn the_box_as_recorded_is_as_rendered() {
        let seen = listing(RECORDED).unwrap();

        assert_eq!(firewall(&rendered(&[mark("home")]), Some(&seen.structure), &seen), Vec::<String>::new());
    }

    #[test]
    fn turning_a_groups_internet_off_or_on_adds_or_deletes_its_mark_and_loads_no_rules() {
        let seen = listing(RECORDED).unwrap();
        let loaded = Loaded { rendered: rendered(&[mark("home")]).structure(), baseline: seen.structure.clone() };
        let element = |verb: &str, mark: u32| json!({verb: {"element": {"family": "inet", "table": "wrenway", "name": "internet_off", "elem": [mark]}}});

        let on = rendered(&[]);
        let both = rendered(&[mark("home"), mark("iot")]);

        assert!(!must_load(&on, Some(&loaded), &seen));
        assert_eq!(plan(&on, false, &seen), [element("delete", mark("home"))]);
        assert!(!must_load(&both, Some(&loaded), &seen));
        assert_eq!(plan(&both, false, &seen), [element("add", mark("iot"))]);
        assert_eq!(plan(&rendered(&[mark("home")]), false, &seen), Vec::<Value>::new());
    }
}
