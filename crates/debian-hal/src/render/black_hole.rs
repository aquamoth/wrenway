//! The black hole (pure): the black-holed hardware addresses and the interfaces devices come in on
//! (the served ports', and the box's own radio's) in, the HAL's `netdev` table out, beside the
//! `inet` and `bridge` tables of [`super::nftables`].
//!
//! A black-holed device gets no answer of any kind, not even ARP, so its frames are dropped where
//! they enter the box, before the bridge, ARP or IP see them:
//!
//! - **`ingress_<port>`**, hooked on each served port's ingress: a frame from a black-holed
//!   address (`ether saddr @black_hole`) is logged (rate-limited, to the journal, with the prefix
//!   [`LOG_PREFIX`]) and dropped. Nothing behind the port hears it: not the box, not another device.
//! - **`egress_<port>`**, hooked on each served port's egress: a frame to a black-holed address
//!   (`ether daddr @black_hole`) is dropped, from the box or from another device. Broadcast and
//!   multicast still reach it, as they reach everyone, but it can't answer them.
//!
//! A port the core names in `black_hole_ports` (a switch or an access point in the Black hole is on
//! it, #180) carries nothing: its ingress chain logs (rate-limited, with the same prefix) and drops
//! every frame, whoever sent it, and its egress chain drops every frame. Its chains' rules change,
//! so the rules are loaded again, in one transaction with the rest.
//!
//! The box's own radio gets the same two chains on each of its interfaces (each network of it has
//! one), so a black-holed device on the box's own Wi-Fi is dropped at the radio, both ways, as one
//! on a port is at the port. The radio is never cut whole.
//!
//! From Activate on, each ingress chain but a cut port's also drops other DHCP servers' answers and
//! router advertisements, after the black hole's rules ([`super::other_servers`], #312).
//!
//! The black hole outranks every other rule: a black-holed address in a group, or paused, is
//! dropped here first. Who is black-holed is the set's elements, added and deleted like the
//! groups', so black-holing a device changes nothing else.
//!
//! Each port gets chains of its own, hooked on its interface alone, so a port that comes and goes
//! adds or deletes only its own chains. On kernel 6.12 a chain hooked on an interface that goes
//! away (a replugged USB NIC) stays, with its rules, but loses its device, and doesn't hook the
//! interface again when it is back; on 7.0 it stays, and hooks the new interface by its name. A
//! port with no interface now gets none, and while its NIC is gone its chains are none of the drift
//! loop's business ([`gone_chains`]), whichever kernel. When the NIC is back, a chain that lost its
//! device differs, and the converger deletes it and adds it again
//! ([`crate::converge::nftables`]); a chain the HAL left out of a load meanwhile is missing, and
//! the converger adds it. Either way the drift loop reports it.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::nftables::{
    Chain, Element, Family, HARDWARE_ADDRESS, Hook, Set, TABLE, Table, drop, ether, hardware_address, is,
};
use crate::{drift::Area, ports::Port};

/// The prefix of each line the black hole logs: it names the group, as the core does.
pub const LOG_PREFIX: &str = "wrenway black_hole: ";

/// How many of a black-holed device's frames each port logs, at most: [`LOG_PER_MINUTE`] a minute
/// after a burst of [`LOG_BURST`]. Enough to see what it tried, too few to fill the journal.
pub const LOG_PER_MINUTE: u32 = 10;
pub const LOG_BURST: u32 = 5;

/// The set of black-holed hardware addresses.
pub const SET: &str = "black_hole";

/// The netdev hooks come before everything else that may ever hook there.
const FIRST: i32 = -500;

/// The `netdev` table that black-holes `black_hole` on each interface in `served` (those of the
/// served ports plugged in now, and of the box's own radio), and every frame on those of them in
/// `cut`, which carry nothing. Refuses an address that isn't one.
pub fn table(served: &BTreeSet<String>, black_hole: &[String], cut: &BTreeSet<String>) -> Result<Table, String> {
    let elements = black_hole
        .iter()
        .map(|a| hardware_address(a).map(|address| Element { address, data: None }))
        .collect::<Result<BTreeSet<_>, _>>()?;
    let from = || is(ether("saddr"), json!(format!("@{SET}")));
    let to = || is(ether("daddr"), json!(format!("@{SET}")));
    let mut chains = Vec::new();
    for port in served {
        let (ingress_rules, egress_rules) = match cut.contains(port) {
            true => (vec![vec![limit(), log()], vec![drop()]], vec![vec![drop()]]),
            false => (vec![vec![from(), limit(), log()], vec![from(), drop()]], vec![vec![to(), drop()]]),
        };
        chains.push(Chain { name: ingress(port), hook: Some(on(port, "ingress")), rules: ingress_rules });
        chains.push(Chain { name: egress(port), hook: Some(on(port, "egress")), rules: egress_rules });
    }
    Ok(Table {
        family: Family::Netdev,
        sets: vec![Set { name: SET.into(), area: Area::Reachability, key: HARDWARE_ADDRESS, map: None, elements }],
        counted: vec![],
        chains,
    })
}

/// The chains of each port whose NIC is gone (by family, table and name, as nft lists them), which
/// the drift loop leaves out until it is back: kernel 6.12 kept them without their device, 7.0 kept
/// them hooked by its name.
pub fn gone_chains(ports: &[Port]) -> BTreeSet<(String, String, String)> {
    let key = |chain: String| (Family::Netdev.as_str().to_string(), TABLE.to_string(), chain);
    ports
        .iter()
        .filter(|p| p.gone())
        .filter_map(|p| p.name.as_deref())
        .flat_map(|name| [key(ingress(name)), key(egress(name))])
        .collect()
}

/// The chain on `port`'s ingress.
pub fn ingress(port: &str) -> String {
    format!("ingress_{port}")
}

/// The chain on `port`'s egress.
pub fn egress(port: &str) -> String {
    format!("egress_{port}")
}

fn on(port: &str, hook: &'static str) -> Hook {
    Hook { kind: "filter", hook, priority: FIRST, policy: "accept", device: Some(port.into()) }
}

fn limit() -> Value {
    json!({"limit": {"rate": LOG_PER_MINUTE, "per": "minute", "burst": LOG_BURST}})
}

fn log() -> Value {
    json!({"log": {"prefix": LOG_PREFIX}})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        converge::nftables::{Loaded, must_load, plan},
        readback::nftables::{Listing, firewall, listing},
        render::nftables::Ruleset,
    };

    /// What nft listed in the behaviour suite's box with `02:00:00:00:00:66` black-holed.
    const RECORDED: &str = include_str!("../../testdata/nft-black-hole.json");

    /// The behaviour suite's box with the WAN on `wp1`: `wp2` and `wp3` served.
    fn served() -> BTreeSet<String> {
        ["wp2".to_string(), "wp3".to_string()].into()
    }

    fn chain<'a>(table: &'a Table, name: &str) -> &'a Chain {
        table.chains.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no chain {name}"))
    }

    #[test]
    fn each_served_port_drops_frames_from_a_black_holed_address_after_logging_them_and_frames_to_one() {
        let table = table(&served(), &["02:00:00:00:00:66".into()], &BTreeSet::new()).unwrap();

        let names: Vec<&str> = table.chains.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ingress_wp2", "egress_wp2", "ingress_wp3", "egress_wp3"]);
        let ingress = chain(&table, "ingress_wp3");
        assert_eq!(ingress.hook.as_ref().and_then(|h| h.device.as_deref()), Some("wp3"));
        assert_eq!(ingress.hook.as_ref().map(|h| (h.hook, h.policy)), Some(("ingress", "accept")));
        assert_eq!(
            ingress.rules,
            [
                vec![
                    is(ether("saddr"), json!("@black_hole")),
                    json!({"limit": {"rate": 10, "per": "minute", "burst": 5}}),
                    json!({"log": {"prefix": "wrenway black_hole: "}}),
                ],
                vec![is(ether("saddr"), json!("@black_hole")), drop()],
            ]
        );
        assert_eq!(chain(&table, "egress_wp3").rules, [vec![is(ether("daddr"), json!("@black_hole")), drop()]]);
    }

    #[test]
    fn the_black_holed_addresses_are_the_sets_elements_lowercased() {
        let table =
            table(&served(), &["02:00:00:00:00:AB".into(), "02:00:00:00:00:66".into()], &BTreeSet::new()).unwrap();

        let elements: Vec<String> = table.sets[0].elements.iter().map(ToString::to_string).collect();
        assert_eq!(elements, ["02:00:00:00:00:66", "02:00:00:00:00:ab"]);
    }

    #[test]
    fn with_no_served_port_plugged_in_there_is_the_set_and_no_chain() {
        let table = table(&BTreeSet::new(), &[], &BTreeSet::new()).unwrap();

        assert!(table.chains.is_empty());
        assert_eq!(table.sets.len(), 1);
    }

    #[test]
    fn the_firewall_black_holes_on_the_served_ports_plugged_in_and_never_on_the_wan() {
        let mut desired = crate::render::tests::desired(Some(1), &[1, 2, 3]);
        desired.reachability = Some(wrenway_hal::Reachability {
            black_hole: vec!["02:00:00:00:00:66".into()],
            ..crate::render::nftables::tests::reachability()
        });
        let mut ports = crate::render::tests::ports();
        ports[2].interface = None;

        let firewall = crate::render::render(&desired, &ports).unwrap().firewall.unwrap();

        let netdev = firewall.tables.iter().find(|t| t.family == Family::Netdev).expect("the netdev table");
        let names: Vec<&str> = netdev.chains.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ingress_wp2", "egress_wp2"], "port 1 is the WAN, and port 3 is unplugged");
        assert_eq!(netdev.sets[0].elements.len(), 1);
    }

    #[test]
    fn a_black_holed_device_is_dropped_at_the_boxs_own_radio_both_ways_on_each_of_its_networks() {
        let mut desired = crate::render::tests::desired(Some(1), &[1, 2, 3]);
        desired.radio = ["wlan0".to_string(), "wwowe5412".to_string()].into();
        desired.reachability = Some(wrenway_hal::Reachability {
            black_hole: vec!["02:00:00:00:00:66".into()],
            black_hole_ports: vec![3],
            ..crate::render::nftables::tests::reachability()
        });

        let firewall = crate::render::render(&desired, &crate::render::tests::ports()).unwrap().firewall.unwrap();

        let netdev = firewall.tables.iter().find(|t| t.family == Family::Netdev).expect("the netdev table");
        for radio in ["wlan0", "wwowe5412"] {
            let ingress = chain(netdev, &ingress(radio));
            assert_eq!(ingress.hook.as_ref().and_then(|h| h.device.as_deref()), Some(radio));
            assert_eq!(ingress.hook.as_ref().map(|h| h.hook), Some("ingress"));
            assert_eq!(
                ingress.rules.last(),
                Some(&vec![is(ether("saddr"), json!("@black_hole")), drop()]),
                "what it sends is dropped as it comes in on the radio"
            );
            let egress = chain(netdev, &egress(radio));
            assert_eq!(egress.hook.as_ref().map(|h| h.hook), Some("egress"));
            assert_eq!(
                egress.rules,
                [vec![is(ether("daddr"), json!("@black_hole")), drop()]],
                "what is sent to it is dropped as it leaves by the radio, and a cut port cuts no radio"
            );
        }
        assert_eq!(chain(netdev, "egress_wp3").rules, [vec![drop()]], "the cut port is still cut");
    }

    #[test]
    fn an_address_that_isnt_one_is_refused() {
        assert_eq!(
            table(&served(), &["tablet".into()], &BTreeSet::new()),
            Err("\"tablet\" isn't a hardware address".into())
        );
    }

    #[test]
    fn a_cut_port_logs_and_drops_every_frame_in_and_drops_every_frame_out_and_the_others_keep_the_black_hole() {
        let table = table(&served(), &["02:00:00:00:00:66".into()], &["wp3".to_string()].into()).unwrap();

        assert_eq!(
            chain(&table, "ingress_wp3").rules,
            [
                vec![
                    json!({"limit": {"rate": 10, "per": "minute", "burst": 5}}),
                    json!({"log": {"prefix": "wrenway black_hole: "}}),
                ],
                vec![drop()],
            ]
        );
        assert_eq!(chain(&table, "egress_wp3").rules, [vec![drop()]]);
        assert_eq!(chain(&table, "ingress_wp2").rules[1], vec![is(ether("saddr"), json!("@black_hole")), drop()]);
        assert_eq!(table.sets[0].elements.len(), 1, "the black-holed addresses stay the set's elements");
    }

    #[test]
    fn the_firewall_cuts_the_served_ports_the_core_names_and_never_the_wan() {
        let mut desired = crate::render::tests::desired(Some(1), &[1, 2, 3]);
        desired.reachability = Some(wrenway_hal::Reachability {
            black_hole_ports: vec![1, 3],
            ..crate::render::nftables::tests::reachability()
        });

        let firewall = crate::render::render(&desired, &crate::render::tests::ports()).unwrap().firewall.unwrap();

        let netdev = firewall.tables.iter().find(|t| t.family == Family::Netdev).expect("the netdev table");
        assert_eq!(chain(netdev, "egress_wp3").rules, [vec![drop()]], "port 3 is cut");
        assert_eq!(chain(netdev, "egress_wp2").rules[0][0], is(ether("daddr"), json!("@black_hole")), "port 2 isn't");
        assert!(!netdev.chains.iter().any(|c| c.name.ends_with("wp1")), "port 1 is the WAN: no chain cuts it");
    }

    #[test]
    fn cutting_a_port_loads_the_rules_again() {
        let (seen, loaded) = recorded();
        let cut = Ruleset {
            tables: vec![table(&served(), &["02:00:00:00:00:66".into()], &["wp2".to_string()].into()).unwrap()],
        };

        assert!(must_load(&cut, Some(&loaded), &seen));
        let kinds = kinds(&plan(&cut, true, &seen));
        assert!(kinds.iter().any(|k| k.starts_with("add rule")), "{kinds:?}");
        assert!(!kinds.iter().any(|k| k.starts_with("delete")), "the chains keep their hooks: {kinds:?}");
    }

    // The table as the readback and the converger see it.

    fn rendered(served: &BTreeSet<String>, black_hole: &[&str]) -> Ruleset {
        let black_hole: Vec<String> = black_hole.iter().map(|a| a.to_string()).collect();
        Ruleset { tables: vec![table(served, &black_hole, &BTreeSet::new()).unwrap()] }
    }

    fn recorded() -> (Listing, Loaded) {
        let seen = listing(RECORDED).unwrap();
        let rendered = rendered(&served(), &["02:00:00:00:00:66"]);
        (seen.clone(), Loaded { rendered: rendered.structure(), baseline: seen.structure })
    }

    fn kinds(commands: &[Value]) -> Vec<String> {
        commands
            .iter()
            .map(|c| {
                let (verb, body) = c.as_object().unwrap().iter().next().unwrap();
                let (kind, body) = body.as_object().unwrap().iter().next().unwrap();
                format!("{verb} {kind} {}", body["name"].as_str().unwrap_or_default())
            })
            .collect()
    }

    #[test]
    fn the_box_as_recorded_is_as_rendered() {
        let (seen, _) = recorded();
        let rendered = rendered(&served(), &["02:00:00:00:00:66"]);

        assert_eq!(firewall(&rendered, Some(&seen.structure), &seen), Vec::<String>::new());
        assert_eq!(firewall(&rendered, None, &seen), Vec::<String>::new());
    }

    #[test]
    fn black_holing_another_device_adds_one_element_and_loads_no_rules() {
        let (seen, loaded) = recorded();
        let rendered = rendered(&served(), &["02:00:00:00:00:66", "02:00:00:00:00:67"]);

        assert!(!must_load(&rendered, Some(&loaded), &seen));
        assert_eq!(
            plan(&rendered, false, &seen),
            [json!({"add": {"element": {
                "family": "netdev", "table": "wrenway", "name": "black_hole", "elem": ["02:00:00:00:00:67"]
            }}})]
        );
    }

    #[test]
    fn a_chain_gone_with_its_interface_is_a_difference_and_is_added_again() {
        // The chains deleted, by hand or by a kernel that deletes them with their interface.
        let (mut seen, loaded) = recorded();
        for chain in ["ingress_wp2", "egress_wp2"] {
            let key = ("netdev".to_string(), "wrenway".to_string(), chain.to_string());
            seen.structure.chains.remove(&key);
            seen.structure.rules.remove(&key);
        }
        let rendered = rendered(&served(), &["02:00:00:00:00:66"]);

        assert_eq!(
            firewall(&rendered, Some(&loaded.baseline), &seen),
            [
                "the chain netdev wrenway egress_wp2 is missing",
                "the chain netdev wrenway ingress_wp2 is missing",
                "the rules of netdev wrenway egress_wp2 aren't as the HAL loaded them",
                "the rules of netdev wrenway ingress_wp2 aren't as the HAL loaded them",
            ]
        );
        assert!(must_load(&rendered, Some(&loaded), &seen));
        let kinds = kinds(&plan(&rendered, true, &seen));
        assert!(kinds.contains(&"add chain ingress_wp2".to_string()), "{kinds:?}");
        assert!(!kinds.iter().any(|k| k.starts_with("delete")), "{kinds:?}");
    }

    /// The suite's ports, `wp2`'s NIC gone.
    fn wp2_gone() -> Vec<Port> {
        let mut ports = crate::render::tests::ports();
        ports[1].interface = None;
        ports
    }

    fn without_wp2(structure: &crate::readback::nftables::Structure) -> crate::readback::nftables::Structure {
        structure.without(&gone_chains(&wp2_gone()))
    }

    #[test]
    fn while_a_ports_nic_is_gone_its_chains_are_left_out_whether_the_kernel_kept_them_or_not() {
        let (kept, loaded) = recorded();
        let mut taken = kept.clone();
        taken.structure = without_wp2(&kept.structure);
        let rendered = rendered(&["wp3".to_string()].into(), &["02:00:00:00:00:66"]);

        assert_eq!(
            gone_chains(&wp2_gone()).into_iter().map(|(_, _, c)| c).collect::<Vec<_>>(),
            ["egress_wp2", "ingress_wp2"]
        );
        for (chains, seen) in [("kept", &kept), ("deleted", &taken)] {
            let mut seen = seen.clone();
            seen.structure = without_wp2(&seen.structure);
            let differences = firewall(&rendered, Some(&without_wp2(&loaded.baseline)), &seen);
            assert_eq!(differences, Vec::<String>::new(), "the chains {chains}");
        }
    }

    #[test]
    fn a_port_back_after_the_rules_were_loaded_without_it_misses_its_chains() {
        // The rules loaded while wp2's NIC was gone, then wp2 back.
        let (mut seen, _) = recorded();
        seen.structure = without_wp2(&seen.structure);
        let while_gone = rendered(&["wp3".to_string()].into(), &["02:00:00:00:00:66"]);
        let loaded = Loaded { rendered: while_gone.structure(), baseline: seen.structure.clone() };
        let back = rendered(&served(), &["02:00:00:00:00:66"]);

        assert_eq!(
            firewall(&back, Some(&loaded.baseline), &seen),
            ["the chain netdev wrenway ingress_wp2 is missing", "the chain netdev wrenway egress_wp2 is missing"]
        );
        assert!(must_load(&back, Some(&loaded), &seen));
        let kinds = kinds(&plan(&back, true, &seen));
        assert!(kinds.contains(&"add chain ingress_wp2".to_string()), "{kinds:?}");
    }

    // The lab's box on kernel 6.12, port 2 (`enp2s0`) served, before and after its NIC was
    // unplugged and plugged in again: the kernel kept both chains with their rules, but each lost
    // its device, and didn't hook the interface again when it was back.

    /// nft's listing of the lab box's netdev table as the HAL loaded it.
    const LOADED_6_12: &str = include_str!("../../testdata/nft-netdev-6.12-loaded.json");
    /// The same after the replug.
    const REPLUGGED_6_12: &str = include_str!("../../testdata/nft-netdev-6.12-replugged.json");

    /// The lab box's netdev table: the black hole on `enp2s0`, nobody in it, and the rate limits'
    /// chain on the bridge, nobody throttled.
    fn lab() -> Ruleset {
        let mut ruleset = rendered(&["enp2s0".to_string()].into(), &[]);
        crate::render::rate_limits::firewall(&mut ruleset, &Default::default(), &Default::default());
        ruleset.tables.retain(|t| t.family == Family::Netdev);
        ruleset
    }

    #[test]
    fn the_lab_box_as_loaded_on_6_12_is_as_rendered() {
        let loaded = listing(LOADED_6_12).unwrap();

        assert_eq!(firewall(&lab(), Some(&loaded.structure), &loaded), Vec::<String>::new());
        assert!(!plan(&lab(), true, &loaded).iter().any(|c| c.get("delete").is_some()), "nothing is deleted");
    }

    #[test]
    fn on_6_12_a_replugged_ports_chains_lose_their_device_which_is_a_difference() {
        let baseline = listing(LOADED_6_12).unwrap().structure;
        let replugged = listing(REPLUGGED_6_12).unwrap();

        assert_eq!(
            firewall(&lab(), Some(&baseline), &replugged),
            [
                "the chain netdev wrenway egress_enp2s0 isn't as the HAL loaded it",
                "the chain netdev wrenway ingress_enp2s0 isn't as the HAL loaded it",
            ]
        );
        let loaded = Loaded { rendered: lab().structure(), baseline };
        assert!(must_load(&lab(), Some(&loaded), &replugged));
    }

    #[test]
    fn a_chain_that_lost_its_device_is_deleted_after_the_flush_and_added_again_with_it() {
        // An `add chain` would update the chain in place, but 6.12 refuses a second chain updated to
        // the same device in one transaction ("File exists"): the ingress and egress chains are.
        let replugged = listing(REPLUGGED_6_12).unwrap();

        let kinds = kinds(&plan(&lab(), true, &replugged));

        let at = |kind: &str| kinds.iter().position(|k| k == kind).unwrap_or_else(|| panic!("no {kind}: {kinds:?}"));
        let deleted: Vec<&String> = kinds.iter().filter(|k| k.starts_with("delete")).collect();
        assert_eq!(deleted, ["delete chain ingress_enp2s0", "delete chain egress_enp2s0"], "{kinds:?}");
        assert!(at("flush table wrenway") < at("delete chain ingress_enp2s0"), "{kinds:?}");
        assert!(at("delete chain egress_enp2s0") < at("add chain ingress_enp2s0"), "{kinds:?}");
        assert!(at("delete chain egress_enp2s0") < at("add chain egress_enp2s0"), "{kinds:?}");
        let commands = plan(&lab(), true, &replugged);
        let added = commands.iter().find(|c| c["add"]["chain"]["name"] == "egress_enp2s0").unwrap();
        assert_eq!(added["add"]["chain"]["dev"], "enp2s0");
    }

    #[test]
    fn a_port_no_longer_served_loses_its_chains_and_the_others_keep_theirs() {
        let (seen, loaded) = recorded();
        let rendered = rendered(&["wp2".to_string()].into(), &["02:00:00:00:00:66"]);

        assert!(must_load(&rendered, Some(&loaded), &seen));
        let kinds = kinds(&plan(&rendered, true, &seen));
        let deleted: Vec<&String> = kinds.iter().filter(|k| k.starts_with("delete")).collect();
        assert_eq!(deleted, ["delete chain egress_wp3", "delete chain ingress_wp3"]);
    }

    #[test]
    fn a_chain_declares_the_interface_it_hooks_on() {
        let ruleset =
            crate::render::nftables::Ruleset { tables: vec![table(&served(), &[], &BTreeSet::new()).unwrap()] };

        assert_eq!(
            ruleset.structure()[2],
            json!({"add": {"chain": {
                "family": "netdev", "table": "wrenway", "name": "ingress_wp2",
                "type": "filter", "hook": "ingress", "prio": -500, "policy": "accept", "dev": "wp2"
            }}})
        );
    }
}
