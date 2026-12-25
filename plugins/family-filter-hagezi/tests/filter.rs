//! What the family filter says to refuse, by the settings its `plugin.json` declares.

use std::{collections::BTreeMap, path::Path};

use serde_json::{Value, json};
use wrenway_hal::is_a_name;
use wrenway_plugin::{Configuration, Filter, Group, Health, INTERFACES, MOST_ANSWER, Plugin, Status};
use wrenway_plugin_family_filter_hagezi::{FamilyFilter, ID};
use wrenway_plugin_file::{Source, settings};

fn source() -> Source {
    let json = Path::new(env!("CARGO_MANIFEST_DIR")).join("plugin.json");
    Source::read(&std::fs::read(json).unwrap()).unwrap()
}

/// What it says once an owner set `set`, as the core sends it.
async fn says(set: Value) -> (Status, Filter) {
    let set: BTreeMap<_, _> = serde_json::from_value(set).unwrap();
    let settings::Effective { settings, groups } = settings::effective(&source().settings, &set);
    let named =
        |id: String| Group { name: id[..1].to_uppercase() + &id[1..], id, subnets: vec!["192.0.2.0/24".into()] };
    let groups = groups.into_iter().map(|(name, ids)| (name, ids.into_iter().map(named).collect()));
    let plugin = FamilyFilter::new("1.0.0");
    plugin.configure(Configuration { settings, groups: groups.collect() }).await.unwrap();
    let status = plugin.status().await.shown();
    let filter = status.filter.clone().expect("a filter");
    (status, filter)
}

fn text(status: &Status) -> (Health, &str) {
    (status.health, status.text.as_deref().unwrap_or_default())
}

#[tokio::test]
async fn it_is_what_its_manifest_says_and_its_answer_is_one_the_core_takes() {
    let source = source();
    assert_eq!((source.id.as_str(), FamilyFilter::new("1.2.3").info().version.as_str()), (ID, "1.2.3"));
    assert!(INTERFACES.contains(&source.interface));

    let (status, filter) = says(json!({ "groups": ["children"] })).await;

    assert_eq!(text(&status), (Health::Well, "On for Children"));
    assert!(serde_json::to_vec(&status).unwrap().len() < MOST_ANSWER / 4);
    assert!(source.settings.iter().any(|setting| setting.name == filter.groups));
    let names = filter.refused.iter().chain(&filter.allowed);
    let instead = filter.instead.iter().flat_map(|instead| instead.names.iter().chain([&instead.by]));
    assert_eq!(names.chain(instead).find(|name| !is_a_name(name)), None);
    assert!(filter.lists.iter().all(|list| list.urls.len() == 3), "each with its mirrors");
}

#[tokio::test]
async fn it_asks_for_a_group_until_one_is_chosen() {
    assert_eq!(text(&says(json!({})).await.0), (Health::Attention, "Choose the access groups"));
    let (status, _) = says(json!({ "groups": ["children", "teens", "visitors"] })).await;
    assert_eq!(text(&status), (Health::Well, "On for Children, Teens and Visitors"));
}

#[tokio::test]
async fn safe_search_is_a_switch_of_its_own() {
    let (_, on) = says(json!({ "groups": ["children"] })).await;
    let (_, off) = says(json!({ "groups": ["children"], "safe_search": false })).await;

    let by = |name: &str| {
        let instead = on.instead.iter().find(|instead| instead.names.iter().any(|n| n == name));
        instead.map(|instead| instead.by.as_str())
    };
    assert_eq!(by("www.google.com"), Some("forcesafesearch.google.com"));
    assert_eq!(by("www.google.co.uk"), Some("forcesafesearch.google.com"));
    assert_eq!(by("www.bing.com"), Some("strict.bing.com"));
    assert_eq!(by("duckduckgo.com"), Some("safe.duckduckgo.com"));
    assert_eq!((off.instead.len(), off.lists.len(), off.allowed.len()), (0, on.lists.len() - 1, 0));
    assert_eq!((off.refused, off.unreachable), (on.refused, on.unreachable), "the ways around stay closed");
}

#[tokio::test]
async fn an_owners_own_sites_win_over_everything_else() {
    let set = json!({
        "groups": ["children"],
        "blocked": "https://www.example.com/page, google.com duckduckgo.com",
        "allowed": "example.org, mask.icloud.com",
    });
    let (status, filter) = says(set).await;

    assert_eq!(status.health, Health::Well);
    let has = |names: &[String], name: &str| names.iter().any(|n| n == name);
    assert!(has(&filter.refused, "example.com") && has(&filter.refused, "google.com"));
    assert_eq!(filter.allowed, ["example.org", "mask.icloud.com"]);
    assert!(!has(&filter.refused, "mask.icloud.com"));
    let searched: Vec<&String> = filter.instead.iter().flat_map(|instead| &instead.names).collect();
    assert!(!searched.iter().any(|name| name.as_str() == "www.google.com" || name.as_str() == "duckduckgo.com"));
    assert!(searched.iter().any(|name| name.as_str() == "www.google.se"), "only the one blocked");
}

#[tokio::test]
async fn what_is_no_site_is_told_and_the_rest_holds() {
    let (status, filter) = says(json!({ "groups": ["children"], "blocked": "example.com, bad site" })).await;
    assert_eq!(text(&status), (Health::Attention, "Write bad as a site, like example.com"));
    assert!(filter.refused.iter().any(|name| name == "example.com"));
}
