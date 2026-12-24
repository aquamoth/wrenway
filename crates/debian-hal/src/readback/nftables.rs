//! What `nft -j list ruleset` lists, and how it differs from the HAL's ruleset (pure).
//!
//! nft rewrites rules when it loads them (it drops dependencies it adds itself, sorts anonymous
//! sets, prints a policy nobody set), so rules are never compared with what the HAL wrote. They are
//! compared with a **baseline**: nft's own listing of them right after the HAL loaded them, without
//! handles and counter values. Set and map elements are data, compared with the desired state as
//! sets. What the kernel adds to a set from the packets it sees (the counters', flagged `dynamic`)
//! is neither: only its declaration counts. Every table that isn't the HAL's is a difference: the HAL owns the whole ruleset.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::{
    drift::Area,
    render::nftables::{Data, Element, Ruleset, SetKey, TABLE},
};

/// The ruleset as listed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listing {
    /// Every table, by family and name.
    pub tables: BTreeSet<(String, String)>,
    /// Its chains, rules and set declarations.
    pub structure: Structure,
    /// The elements of each set and map, by family, table and name.
    pub elements: BTreeMap<(String, String, String), BTreeSet<Element>>,
}

/// The shape of a ruleset: what a baseline holds. Handles and counter values are left out, and
/// sets are declared without their elements.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Structure {
    /// Each chain's declaration, by family, table and name.
    pub chains: BTreeMap<(String, String, String), Value>,
    /// Each chain's rules in order, by family, table and chain.
    pub rules: BTreeMap<(String, String, String), Vec<Value>>,
    /// Each set's or map's declaration, by family, table and name.
    pub sets: BTreeMap<(String, String, String), Value>,
}

/// The listing in `nft -j list ruleset`'s output.
pub fn listing(json: &str) -> Result<Listing, String> {
    let listed: Value = serde_json::from_str(json).map_err(|e| format!("nft's listing: {e}"))?;
    let objects = listed["nftables"].as_array().ok_or("nft's listing has no \"nftables\" array")?;
    let mut listing = Listing::default();
    for object in objects {
        let Some((kind, body)) = object.as_object().and_then(|o| o.iter().next()) else { continue };
        let text = |key: &str| body[key].as_str().unwrap_or_default().to_string();
        let key = || (text("family"), text("table"), text("name"));
        match kind.as_str() {
            "table" => {
                listing.tables.insert((text("family"), text("name")));
            }
            "chain" => {
                listing.structure.chains.insert(key(), plain(body));
            }
            "rule" => {
                let chain = (text("family"), text("table"), text("chain"));
                listing.structure.rules.entry(chain).or_default().push(plain(&body["expr"]));
            }
            "set" | "map" => {
                let mut declaration = plain(body);
                let elements = declaration.as_object_mut().and_then(|d| d.remove("elem"));
                // What the kernel fills from the packets is no state of the HAL's: the counters.
                let filled = declaration["flags"].as_array().is_some_and(|f| f.contains(&"dynamic".into()));
                listing.structure.sets.insert(key(), serde_json::json!({ kind: declaration }));
                let elements = match elements {
                    Some(Value::Array(elements)) if !filled => {
                        elements.iter().map(element).collect::<Result<_, _>>()?
                    }
                    _ => BTreeSet::new(),
                };
                listing.elements.insert(key(), elements);
            }
            // metainfo; and counters, quotas and the like, which the HAL makes none of yet.
            _ => {}
        }
    }
    Ok(listing)
}

/// How the ruleset as listed (`seen`) differs from `rendered`, in the HAL's words; empty when it
/// doesn't. Chains, rules and set declarations are compared with `baseline` when there is one.
pub fn firewall(rendered: &Ruleset, baseline: Option<&Structure>, seen: &Listing) -> Vec<String> {
    by_set(rendered, baseline, seen).into_iter().map(|(_, difference)| difference).collect()
}

/// As [`firewall`], each difference with the area it is reported in, which the drift loop tells
/// the areas that share the ruleset apart by: the area of the set or map it is about (the one that
/// rendered it), or the reachability area's for a difference in the tables, chains or rules, which
/// the reachability area's rules make up most of.
pub fn by_set(rendered: &Ruleset, baseline: Option<&Structure>, seen: &Listing) -> Vec<(Area, String)> {
    let mut differences = Vec::new();
    let mut about_sets = Vec::new();
    let ours: BTreeSet<(String, String)> =
        rendered.tables.iter().map(|t| (t.family.as_str().to_string(), TABLE.to_string())).collect();
    for (family, name) in seen.tables.difference(&ours) {
        differences.push(format!("the table {family} {name} isn't the HAL's"));
    }
    for (family, name) in ours.difference(&seen.tables) {
        differences.push(format!("the table {family} {name} is missing"));
    }
    if let Some(baseline) = baseline {
        // A table that is missing, or isn't the HAL's, says it all: not each of its chains again.
        let present: BTreeSet<&(String, String)> = ours.intersection(&seen.tables).collect();
        let counts = |(family, table, _): &(String, String, String)| present.contains(&(family.clone(), table.clone()));
        let seen = &seen.structure;
        differ("chain", &baseline.chains, &seen.chains, counts, &mut differences);
        differ("set", &baseline.sets, &seen.sets, counts, &mut differences);
        let chains = baseline.rules.keys().chain(seen.rules.keys()).filter(|c| counts(c));
        for chain in chains.collect::<BTreeSet<_>>() {
            if baseline.rules.get(chain) != seen.rules.get(chain) {
                differences.push(format!("the rules of {} aren't as the HAL loaded them", name(chain)));
            }
        }
        // A chain the HAL wants now but loaded with neither: one hooked on a port whose NIC came
        // back since the HAL last loaded the rules.
        for table in &rendered.tables {
            for chain in &table.chains {
                let key = (table.family.as_str().to_string(), TABLE.to_string(), chain.name.clone());
                if counts(&key) && !baseline.chains.contains_key(&key) && !seen.chains.contains_key(&key) {
                    differences.push(format!("the chain {} is missing", name(&key)));
                }
            }
        }
    }
    for (key, set) in rendered.sets() {
        let (at, desired) = (listed_key(&key), &set.elements);
        let mut about = |difference: String| about_sets.push((set.area, difference));
        let Some(listed) = seen.elements.get(&at) else {
            if baseline.is_none() {
                about(format!("the set {} is missing", name(&at)));
            }
            continue;
        };
        for element in desired.difference(listed) {
            about(format!("{} lacks {element}", name(&at)));
        }
        for element in listed.difference(desired) {
            about(format!("{} has {element}, which isn't the HAL's", name(&at)));
        }
    }
    differences.into_iter().map(|d| (Area::Reachability, d)).chain(about_sets).collect()
}

impl Structure {
    /// The same, without `chains` (by family, table and name) and their rules.
    pub fn without(&self, chains: &BTreeSet<(String, String, String)>) -> Structure {
        let keep = |key: &(String, String, String)| !chains.contains(key);
        Structure {
            chains: self.chains.iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
            rules: self.rules.iter().filter(|(k, _)| keep(k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
            sets: self.sets.clone(),
        }
    }
}

/// The family, table and name of a set, as listed.
pub fn listed_key((family, table, name): &SetKey) -> (String, String, String) {
    (family.as_str().to_string(), table.clone(), name.clone())
}

fn differ(
    what: &str,
    baseline: &BTreeMap<(String, String, String), Value>,
    seen: &BTreeMap<(String, String, String), Value>,
    counts: impl Fn(&(String, String, String)) -> bool,
    differences: &mut Vec<String>,
) {
    for key in baseline.keys().chain(seen.keys()).filter(|k| counts(k)).collect::<BTreeSet<_>>() {
        match (baseline.get(key), seen.get(key)) {
            (Some(_), None) => differences.push(format!("the {what} {} is missing", name(key))),
            (None, Some(_)) => differences.push(format!("the {what} {} isn't the HAL's", name(key))),
            (Some(a), Some(b)) if a != b => {
                differences.push(format!("the {what} {} isn't as the HAL loaded it", name(key)))
            }
            _ => {}
        }
    }
}

fn name((family, table, name): &(String, String, String)) -> String {
    format!("{family} {table} {name}")
}

/// `value` without its handles, and with each counter's values left out.
fn plain(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut plain = serde_json::Map::new();
            for (key, value) in object {
                match key.as_str() {
                    "handle" => {}
                    "counter" if value.is_object() => {
                        plain.insert(key.clone(), Value::Null);
                    }
                    _ => {
                        plain.insert(key.clone(), self::plain(value));
                    }
                }
            }
            Value::Object(plain)
        }
        Value::Array(values) => Value::Array(values.iter().map(plain).collect()),
        other => other.clone(),
    }
}

/// One element as listed: a bare value, an object with its value in `val` (with a counter, say),
/// or a map's `[key, value]` pair, whose value is a verdict, a mark or a tc class. A key is a
/// hardware address, or a mark, which nft lists as a number.
fn element(listed: &Value) -> Result<Element, String> {
    let address = |value: &Value| -> Result<String, String> {
        let value = value.get("elem").and_then(|e| e.get("val")).unwrap_or(value);
        let key = value.as_str().map(str::to_ascii_lowercase);
        let key = key.or_else(|| value.as_u64().filter(|n| u32::try_from(*n).is_ok()).map(|n| n.to_string()));
        key.ok_or_else(|| format!("an element nft lists as {value}"))
    };
    match listed {
        Value::Array(pair) if pair.len() == 2 => {
            let data = match &pair[1] {
                Value::Object(verdict) if verdict.contains_key("jump") => {
                    Data::Jump(verdict["jump"]["target"].as_str().unwrap_or_default().to_string())
                }
                Value::Number(mark) if mark.as_u64().is_some_and(|m| m <= u64::from(u32::MAX)) => {
                    Data::Mark(mark.as_u64().unwrap_or_default() as u32)
                }
                Value::String(class) => Data::Class(class.clone()),
                // Nothing the HAL writes: it differs from every element the HAL wants.
                other => Data::Class(other.to_string()),
            };
            Ok(Element { address: address(&pair[0])?, data: Some(data) })
        }
        single => Ok(Element { address: address(single)?, data: None }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::nftables::{ruleset, tests::reachability};

    /// The behaviour suite's box after the HAL converged [`reachability`] with the WAN on `wp1`.
    const RECORDED: &str = include_str!("../../testdata/nft-ruleset.json");

    fn recorded() -> (Ruleset, Listing) {
        (ruleset(Some("wp1"), &Default::default(), &reachability()).unwrap(), listing(RECORDED).unwrap())
    }

    #[test]
    fn the_box_as_recorded_is_as_rendered_against_its_own_baseline() {
        let (rendered, seen) = recorded();

        assert_eq!(firewall(&rendered, Some(&seen.structure), &seen), Vec::<String>::new());
        assert_eq!(firewall(&rendered, None, &seen), Vec::<String>::new());
    }

    #[test]
    fn handles_and_counter_values_never_count() {
        let (_, seen) = recorded();
        let counted = RECORDED
            .replace("\"handle\": 1", "\"handle\": 91")
            .replace("{\"accept\": null}", "{\"counter\": {\"packets\": 3, \"bytes\": 180}}, {\"accept\": null}");
        let baseline =
            RECORDED.replace("{\"accept\": null}", "{\"counter\": {\"packets\": 0, \"bytes\": 0}}, {\"accept\": null}");

        assert_eq!(listing(&counted).unwrap().tables, seen.tables);
        assert_eq!(listing(&counted).unwrap().structure, listing(&baseline).unwrap().structure);
    }

    #[test]
    fn each_form_of_element_is_read() {
        let bare = element(&serde_json::json!("02:00:00:00:00:AA")).unwrap();
        let counted =
            element(&serde_json::json!({"elem": {"val": "02:00:00:00:00:aa", "counter": {"packets": 0, "bytes": 0}}}));
        let mapped = element(&serde_json::json!(["02:00:00:00:00:aa", {"jump": {"target": "group_home"}}])).unwrap();
        let marked = element(&serde_json::json!(["02:00:00:00:00:aa", 65792])).unwrap();
        let classed = element(&serde_json::json!(["02:00:00:00:00:aa", "1:100"])).unwrap();

        let at = |data| Element { address: "02:00:00:00:00:aa".into(), data };
        assert_eq!(bare, at(None));
        assert_eq!(counted.unwrap(), bare);
        assert_eq!(mapped, at(Some(Data::Jump("group_home".into()))));
        assert_eq!(marked, at(Some(Data::Mark(0x10100))));
        assert_eq!(classed, at(Some(Data::Class("1:100".into()))));
        assert_eq!(element(&serde_json::json!(3735928559_u32)).unwrap(), Element::mark(3735928559));
    }

    #[test]
    fn a_rule_added_by_hand_and_a_foreign_table_are_differences() {
        let (rendered, seen) = recorded();
        let mut edited = seen.clone();
        let input = ("inet".to_string(), "wrenway".to_string(), "input".to_string());
        edited.structure.rules.get_mut(&input).unwrap().insert(0, serde_json::json!([{"accept": null}]));
        edited.tables.insert(("ip".into(), "filter".into()));

        assert_eq!(
            firewall(&rendered, Some(&seen.structure), &edited),
            ["the table ip filter isn't the HAL's", "the rules of inet wrenway input aren't as the HAL loaded them"]
        );
    }

    #[test]
    fn a_device_paused_or_resumed_by_hand_differs() {
        let (_, seen) = recorded();
        let mut resumed = reachability();
        resumed.paused.clear();
        let mut more = reachability();
        more.paused.push("02:00:00:00:00:03".into());

        assert_eq!(
            firewall(&ruleset(Some("wp1"), &Default::default(), &resumed).unwrap(), Some(&seen.structure), &seen),
            ["bridge wrenway paused has 02:00:00:00:00:02, which isn't the HAL's"]
        );
        assert_eq!(
            firewall(&ruleset(Some("wp1"), &Default::default(), &more).unwrap(), Some(&seen.structure), &seen),
            ["bridge wrenway paused lacks 02:00:00:00:00:03"]
        );
    }

    #[test]
    fn a_flushed_ruleset_is_its_missing_tables_and_nothing_more() {
        let (rendered, seen) = recorded();

        assert_eq!(
            firewall(&rendered, Some(&seen.structure), &Listing::default()),
            ["the table bridge wrenway is missing", "the table inet wrenway is missing",]
        );
    }

    #[test]
    fn a_difference_is_reported_in_the_area_of_its_set_and_one_in_the_rules_in_reachability() {
        let (rendered, seen) = recorded();
        let mut edited = seen.clone();
        let input = ("inet".to_string(), "wrenway".to_string(), "input".to_string());
        edited.structure.rules.get_mut(&input).unwrap().clear();
        edited.elements.get_mut(&("bridge".into(), "wrenway".into(), "paused".into())).unwrap().clear();

        assert_eq!(
            by_set(&rendered, Some(&seen.structure), &edited),
            [
                (Area::Reachability, "the rules of inet wrenway input aren't as the HAL loaded them".to_string()),
                (Area::Reachability, "bridge wrenway paused lacks 02:00:00:00:00:02".to_string()),
            ]
        );
    }

    #[test]
    fn a_device_in_another_group_differs_in_each_map() {
        let (_, seen) = recorded();
        let mut moved = reachability();
        moved.groups[0].devices.retain(|d| d != "02:00:00:00:00:01");
        moved.groups[1].devices.push("02:00:00:00:00:01".into());

        let differences =
            firewall(&ruleset(Some("wp1"), &Default::default(), &moved).unwrap(), Some(&seen.structure), &seen);

        assert_eq!(differences.len(), 6, "{differences:?}");
        assert!(differences.contains(&"inet wrenway groups lacks 02:00:00:00:00:01 : jump group_iot".to_string()));
        assert!(differences.contains(
            &"bridge wrenway destinations has 02:00:00:00:00:01 : jump to_home, which isn't the HAL's".to_string()
        ));
    }
}
