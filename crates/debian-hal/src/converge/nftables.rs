//! The nftables converger: brings the ruleset to what the renderer says in one `nft -j`
//! transaction, with the smallest change, and changes nothing when it already is so.
//!
//! - Every table that isn't the HAL's is deleted.
//! - The HAL's rules are loaded again only when they would change: when the rendered ones differ
//!   from those the HAL loaded last in this run, when nft lists other rules than the baseline taken
//!   then (someone changed them), or when the HAL hasn't loaded them since it started. Its tables are
//!   flushed and their chains and rules added again, in the same transaction, which keeps every set
//!   element and every connection. A base chain nft lists hooked otherwise than the HAL hooks it
//!   (on kernel 6.12, a port's chain that lost its device to a replug) is deleted after the flush
//!   and added again, in the same transaction: an `add chain` can't always change its hook.
//! - Set and map elements are added and deleted one by one, never flushed: a pause, a resume or a
//!   move changes only them.
//!
//! [`plan`] works out the commands (pure); [`converge`] carries them out and reads the ruleset back.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::{
    readback::nftables::{self as readback, Listing, Structure, listed_key},
    render::nftables::{Element, Family, PLACED, Ruleset, TABLE, placed},
    tools,
};

/// What the HAL remembers of its last load of the rules, in this run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    /// The structure it rendered and loaded ([`Ruleset::structure`]).
    pub rendered: Vec<Value>,
    /// nft's listing of it right after.
    pub baseline: Structure,
}

/// Whether the rules must be loaded again, for `rendered` over what nft lists now (`seen`).
pub fn must_load(rendered: &Ruleset, loaded: Option<&Loaded>, seen: &Listing) -> bool {
    match loaded {
        None => true,
        Some(loaded) => loaded.rendered != rendered.structure() || loaded.baseline != seen.structure,
    }
}

/// The commands, in one transaction, that bring what nft lists now (`seen`) to `rendered`; with the
/// rules loaded again when `load`. None when there is nothing to change.
pub fn plan(rendered: &Ruleset, load: bool, seen: &Listing) -> Vec<Value> {
    let mut commands = Vec::new();
    let ours: BTreeSet<(String, String)> =
        rendered.tables.iter().map(|t| (t.family.as_str().to_string(), TABLE.to_string())).collect();
    for (family, name) in seen.tables.difference(&ours) {
        commands.push(json!({"delete": {"table": {"family": family, "name": name}}}));
    }
    if load {
        let structure = rendered.structure();
        let (tables, rest): (Vec<Value>, Vec<Value>) =
            structure.into_iter().partition(|c| c["add"].get("table").is_some());
        commands.extend(tables);
        for table in &rendered.tables {
            if seen.tables.contains(&(table.family.as_str().to_string(), TABLE.to_string())) {
                commands.push(json!({"flush": {"table": table.id()}}));
            }
        }
        // A chain hooked otherwise than the HAL hooks it is deleted, once flushed, and added again.
        for chain in rest.iter().filter_map(|c| c["add"].get("chain")) {
            let key = |c: &Value| {
                let text = |k: &str| c[k].as_str().unwrap_or_default().to_string();
                (text("family"), text("table"), text("name"))
            };
            if let Some(listed) = seen.structure.chains.get(&key(chain))
                && rehooked(chain, listed)
            {
                let (family, table, name) = key(chain);
                commands.push(json!({"delete": {"chain": {"family": family, "table": table, "name": name}}}));
            }
        }
        commands.extend(rest);
    }
    let rendered_elements = rendered.elements();
    for (key, desired) in &rendered_elements {
        let at = listed_key(key);
        let empty = BTreeSet::new();
        let listed = seen.elements.get(&at).unwrap_or(&empty);
        let (family, table, name) = &at;
        let gone: Vec<&Element> = listed.difference(desired).collect();
        if !gone.is_empty() {
            // A map's element is deleted by its key alone.
            let elem: Vec<Value> = gone.iter().map(|e| e.key()).collect();
            commands
                .push(json!({"delete": {"element": {"family": family, "table": table, "name": name, "elem": elem}}}));
        }
        let new: Vec<Value> = desired.difference(listed).map(Element::to_json).collect();
        if !new.is_empty() {
            commands.push(json!({"add": {"element": {"family": family, "table": table, "name": name, "elem": new}}}));
        }
    }
    if load {
        // What the rules no longer use goes last, once nothing refers to it.
        let wanted_chains: BTreeSet<(String, String, String)> = rendered
            .tables
            .iter()
            .flat_map(|t| {
                t.chains.iter().map(move |c| (t.family.as_str().to_string(), TABLE.to_string(), c.name.clone()))
            })
            .collect();
        let wanted_sets: BTreeSet<(String, String, String)> =
            rendered_elements.keys().chain(&rendered.filled()).map(listed_key).collect();
        let ours = |family: &String, table: &String| ours.contains(&(family.clone(), table.clone()));
        for key @ (family, table, name) in seen.structure.chains.keys() {
            if ours(family, table) && !wanted_chains.contains(key) {
                commands.push(json!({"delete": {"chain": {"family": family, "table": table, "name": name}}}));
            }
        }
        for (key @ (family, table, name), declaration) in &seen.structure.sets {
            if ours(family, table) && !wanted_sets.contains(key) {
                let kind = if declaration.get("map").is_some() { "map" } else { "set" };
                commands.push(json!({"delete": {kind: {"family": family, "table": table, "name": name}}}));
            }
        }
    }
    commands
}

/// Whether the base chain the HAL adds (`chain`, as it adds it) is hooked otherwise than the chain
/// nft lists by its name (`listed`): another hook, priority or device, or none. An `add chain` can't
/// always put that right. On kernel 6.12 a netdev chain whose device goes away stays, with its
/// rules, but hooks nothing, and doesn't hook the interface again when it is back; updating two such
/// chains to the same device in one transaction (a port's ingress and egress) fails with "File
/// exists". Deleted and added again, it is hooked as the HAL says.
fn rehooked(chain: &Value, listed: &Value) -> bool {
    chain.get("hook").is_some() && ["type", "hook", "prio", "dev"].iter().any(|k| chain.get(*k) != listed.get(*k))
}

/// Converges the ruleset to `rendered`, then reads it back. Fails, saying how it still differs, when
/// it doesn't match.
pub async fn converge(rendered: &Ruleset, loaded: &mut Option<Loaded>) -> Result<(), String> {
    let seen = tools::nft_listing().await?;
    let load = must_load(rendered, loaded.as_ref(), &seen);
    let commands = plan(rendered, load, &seen);
    if !commands.is_empty() {
        if load {
            tracing::info!("loading the nftables rules");
        }
        tools::nft_apply(&json!({"nftables": commands})).await?;
    }
    let after = tools::nft_listing().await?;
    let baseline = match (load, loaded.take()) {
        (false, Some(loaded)) => loaded.baseline,
        _ => after.structure.clone(),
    };
    let differences = readback::firewall(rendered, Some(&baseline), &after);
    *loaded = Some(Loaded { rendered: rendered.structure(), baseline });
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("the firewall didn't converge: {}", differences.join("; ")))
    }
}

/// Forgets which of `groups` had devices on the port `link` of the bridge ([`placed`]), until they are heard
/// there again.
pub async fn forget_port(link: &str, groups: impl Iterator<Item = &str>) -> Result<(), String> {
    let forget = |set: String| {
        let family = Family::Bridge.as_str();
        json!({"destroy": {"element": {"family": family, "table": TABLE, "name": set, "elem": [link]}}})
    };
    let commands: Vec<Value> = groups.map(placed).chain([PLACED.to_string()]).map(forget).collect();
    tools::nft_apply(&json!({"nftables": commands})).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        readback::nftables::listing,
        render::nftables::{ruleset, tests::reachability},
    };

    const RECORDED: &str = include_str!("../../testdata/nft-ruleset.json");

    fn recorded() -> (Ruleset, Listing, Loaded) {
        let rendered = ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap();
        let seen = listing(RECORDED).unwrap();
        let loaded = Loaded { rendered: rendered.structure(), baseline: seen.structure.clone() };
        (rendered, seen, loaded)
    }

    fn kinds(commands: &[Value]) -> Vec<String> {
        commands
            .iter()
            .map(|c| {
                let (verb, body) = c.as_object().unwrap().iter().next().unwrap();
                format!("{verb} {}", body.as_object().unwrap().keys().next().unwrap())
            })
            .collect()
    }

    #[test]
    fn the_same_state_again_changes_nothing() {
        let (rendered, seen, loaded) = recorded();

        assert!(!must_load(&rendered, Some(&loaded), &seen));
        assert_eq!(plan(&rendered, false, &seen), Vec::<Value>::new());
    }

    #[test]
    fn a_pause_and_a_resume_add_and_delete_one_element() {
        let (_, seen, loaded) = recorded();
        let mut paused = reachability();
        paused.paused = vec!["02:00:00:00:00:03".into()];
        let rendered = ruleset(Some("wp1"), &Default::default(), &paused).unwrap();

        assert!(!must_load(&rendered, Some(&loaded), &seen), "the rules stay");
        assert_eq!(
            plan(&rendered, false, &seen),
            [
                json!({"delete": {"element": {"family": "bridge", "table": "wrenway", "name": "paused", "elem": ["02:00:00:00:00:02"]}}}),
                json!({"add": {"element": {"family": "bridge", "table": "wrenway", "name": "paused", "elem": ["02:00:00:00:00:03"]}}}),
            ]
        );
    }

    #[test]
    fn a_move_replaces_the_devices_element_in_each_map_and_nothing_else() {
        let (_, seen, loaded) = recorded();
        let mut moved = reachability();
        moved.groups[0].devices.retain(|d| d != "02:00:00:00:00:01");
        moved.groups[1].devices.push("02:00:00:00:00:01".into());
        let rendered = ruleset(Some("wp1"), &Default::default(), &moved).unwrap();

        let commands = plan(&rendered, must_load(&rendered, Some(&loaded), &seen), &seen);

        assert_eq!(
            kinds(&commands),
            ["delete element", "add element", "delete element", "add element", "delete element", "add element"]
        );
        assert_eq!(
            commands[1]["add"]["element"]["elem"],
            json!([["02:00:00:00:00:01", {"jump": {"target": "group_iot"}}]])
        );
    }

    #[test]
    fn a_groups_new_rules_load_the_rules_again_after_flushing_the_tables_and_keep_the_elements() {
        let (_, seen, loaded) = recorded();
        let mut changed = reachability();
        changed.groups[1].internet = true;
        let rendered = ruleset(Some("wp1"), &Default::default(), &changed).unwrap();

        let load = must_load(&rendered, Some(&loaded), &seen);
        let commands = plan(&rendered, load, &seen);

        assert!(load);
        let kinds = kinds(&commands);
        assert_eq!(&kinds[..4], ["add table", "add table", "flush table", "flush table"]);
        assert!(!kinds.contains(&"delete element".to_string()) && !kinds.contains(&"add element".to_string()));
        assert!(!kinds.iter().any(|k| k.starts_with("delete")));
    }

    #[test]
    fn rules_changed_by_hand_are_loaded_again_and_a_foreign_table_deleted_first() {
        let (rendered, mut seen, loaded) = recorded();
        let input = ("inet".to_string(), "wrenway".to_string(), "input".to_string());
        seen.structure.rules.get_mut(&input).unwrap().insert(0, json!([{"accept": null}]));
        seen.tables.insert(("ip".into(), "filter".into()));

        let load = must_load(&rendered, Some(&loaded), &seen);
        let commands = plan(&rendered, load, &seen);

        assert!(load);
        assert_eq!(commands[0], json!({"delete": {"table": {"family": "ip", "name": "filter"}}}));
    }

    #[test]
    fn a_group_that_is_gone_loses_its_elements_before_its_chains() {
        let (_, seen, loaded) = recorded();
        let mut fewer = reachability();
        fewer.groups.truncate(1);
        fewer.default_group = "home".into();
        let rendered = ruleset(Some("wp1"), &Default::default(), &fewer).unwrap();

        let kinds = kinds(&plan(&rendered, must_load(&rendered, Some(&loaded), &seen), &seen));

        let last_element = kinds.iter().rposition(|k| k.ends_with("element")).unwrap();
        let first_chain_deleted = kinds.iter().position(|k| k == "delete chain").unwrap();
        assert!(last_element < first_chain_deleted, "{kinds:?}");
        assert_eq!(kinds.iter().filter(|k| *k == "delete chain").count(), 3, "group_iot twice and to_iot");
    }

    #[test]
    fn activate_loads_the_rules_again_in_one_transaction_and_deletes_the_captive_chain_last() {
        let (rendered, mut seen, _) = recorded();
        let captive = ("inet".to_string(), "wrenway".to_string(), "captive".to_string());
        seen.structure.chains.insert(captive.clone(), json!({"family": "inet", "table": "wrenway", "name": "captive"}));
        let before =
            ruleset(Some("wp1"), &Default::default(), &crate::render::nftables::tests::before_activate()).unwrap();
        let loaded = Loaded { rendered: before.structure(), baseline: seen.structure.clone() };

        let load = must_load(&rendered, Some(&loaded), &seen);
        let commands = plan(&rendered, load, &seen);

        assert!(load);
        assert_eq!(
            commands.last(),
            Some(&json!({"delete": {"chain": {"family": "inet", "table": "wrenway", "name": "captive"}}}))
        );
    }

    #[test]
    fn after_a_restart_the_rules_are_loaded_once_since_the_hal_remembers_none() {
        let (rendered, seen, _) = recorded();

        assert!(must_load(&rendered, None, &seen));
        assert!(!plan(&rendered, true, &seen).iter().any(|c| c.get("delete").is_some()), "nothing is deleted");
    }
}
