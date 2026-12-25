//! Name filters (pure): the area in, what Unbound and the firewall do for the filtered groups out.
//!
//! - **In Unbound** each name of a filter is a local zone, tagged with the groups it is for, in a file of
//!   its own ([`Filtered::zones`]) that Unbound's own configuration includes: a list may be a million
//!   names. A filtered group has a listener of its own, on the box's address in its subnet at port
//!   [`PORT`], which carries the group's tags ([`listeners`]), so every other listener answers as if there were no
//!   filter. Unbound takes the closest zone above a name whose tags are the listener's, which is the
//!   area's rule.
//! - **A group has two tags**: `<id>.no` for the names refused it, whatever the zone is of, and `<id>.yes` for
//!   the names it is answered though one above them isn't, or that are answered as another.
//! - **In the firewall** ([`add`]) the DNS of a filtered group that the box takes in, to any address, goes to
//!   the group's listener, by the connection's mark, so it holds for a device on the LAN untagged and on the
//!   group's VLAN alike. A chain on `forward`, before the reachability's own, refuses DNS over TLS and over
//!   QUIC and the filters' unreachable addresses, open connections included. It refuses rather than drops, so
//!   that a device goes on to the box's own resolver at once.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write,
    net::Ipv4Addr,
};

use serde_json::{Value, json};
use wrenway_hal::{NameFilter, NameFilters, and_above, is_a_name};

use super::{
    dnsmasq::valid_id,
    nftables::{Chain, DNS, Hook, LanSide, Table, ct, is, mark, payload, set},
};

/// The port of a filtered group's listener.
pub const PORT: u16 = 5054;

/// The port of DNS over TLS and of DNS over QUIC.
const ENCRYPTED: u16 = 853;

/// The name of the chain that sends the filtered groups' DNS to their listeners.
pub const LISTENERS: &str = "filtered_names";

/// The name of the chain that keeps the filtered groups from other resolvers.
pub const CLOSED: &str = "other_resolvers";

/// The most access groups the filters may name, and the most unreachable addresses of one.
const MOST_GROUPS: usize = 64;
const MOST_ADDRESSES: usize = 4096;

/// The name filters area, rendered: everything but the lists themselves, which are in the file of the zones.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Filtered {
    /// The ids of the groups in any filter.
    pub groups: BTreeSet<String>,
    /// Where the file of the zones is, once it is written.
    pub zones: String,
    /// Each filter's groups and the addresses they can't reach.
    pub unreachable: Vec<(BTreeSet<String>, BTreeSet<Ipv4Addr>)>,
}

/// A filter, checked, to look its names up in.
struct Checked<'a> {
    /// The groups it is for, a bit each.
    groups: u64,
    /// The names refused, sorted.
    refused: Vec<&'a str>,
    allowed: HashSet<&'a str>,
    /// Each name answered as another, with the other.
    instead: HashMap<&'a str, &'a str>,
}

/// What a filter says of a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says<'a> {
    AsEver,
    Refused,
    Instead(&'a str),
}

impl<'a> Checked<'a> {
    fn of(filter: &'a NameFilter, groups: &[&str]) -> Result<Checked<'a>, String> {
        let name = |name: &'a str| match is_a_name(name) {
            true => Ok(name),
            false => Err(format!("{name:?} is no name a filter may have")),
        };
        let mut refused = filter.refused.lines().map(name).collect::<Result<Vec<_>, _>>()?;
        refused.sort_unstable();
        refused.dedup();
        let mut allowed = filter.allowed.iter().map(|n| name(n)).collect::<Result<HashSet<_>, _>>()?;
        let mut instead = HashMap::new();
        for other in &filter.instead {
            // Itself it is answered as ever, for a name above it may be answered as it.
            allowed.insert(name(&other.by)?);
            for from in &other.names {
                instead.insert(name(from)?, other.by.as_str());
            }
        }
        let bit = |id: &String| groups.iter().position(|group| group == id).map_or(0, |at| 1 << at);
        Ok(Checked { groups: filter.groups.iter().map(bit).fold(0, |all, bit| all | bit), refused, allowed, instead })
    }

    fn says(&self, name: &str) -> Says<'a> {
        for above in and_above(name) {
            if self.allowed.contains(above) {
                return Says::AsEver;
            }
            if let Some(by) = self.instead.get(above) {
                return Says::Instead(by);
            }
            if self.refused.binary_search(&above).is_ok() {
                return Says::Refused;
            }
        }
        Says::AsEver
    }
}

/// `desired` rendered, but for where its zones are, and those zones for Unbound to include in its `server`
/// clause. Refuses a group's id that the resolver can't take, and a name or an address that isn't one.
pub fn render(desired: &NameFilters) -> Result<(Filtered, String), String> {
    let groups: BTreeSet<String> = desired.filters.iter().flat_map(|filter| &filter.groups).cloned().collect();
    if let Some(id) = groups.iter().find(|id| !valid_id(id)) {
        return Err(format!("the group id {id:?} isn't letters, digits, _ and - only"));
    }
    if groups.len() > MOST_GROUPS {
        return Err(format!("the name filters are for {} access groups, of {MOST_GROUPS} at most", groups.len()));
    }
    let ids: Vec<&str> = groups.iter().map(String::as_str).collect();
    let filters = desired.filters.iter().map(|filter| Checked::of(filter, &ids)).collect::<Result<Vec<_>, _>>()?;
    let unreachable = desired.filters.iter().filter(|f| !f.unreachable.is_empty()).map(|filter| {
        let addresses: Result<BTreeSet<Ipv4Addr>, String> = filter
            .unreachable
            .iter()
            .map(|a| a.parse().map_err(|_| format!("the address {a:?} isn't an IPv4 address")))
            .collect();
        let addresses = addresses?;
        match addresses.len() {
            ..=MOST_ADDRESSES => Ok((filter.groups.iter().cloned().collect(), addresses)),
            many => Err(format!("a name filter has {many} unreachable addresses, of {MOST_ADDRESSES} at most")),
        }
    });
    let unreachable = unreachable.collect::<Result<Vec<(BTreeSet<String>, _)>, _>>()?;
    let zones = zones(&filters, &ids);
    Ok((Filtered { groups, zones: String::new(), unreachable }, zones))
}

/// The zones of `filters`, whose groups are `ids` by their bits.
fn zones(filters: &[Checked], ids: &[&str]) -> String {
    let tags = |groups: u64, which: &str| -> Vec<String> {
        ids.iter().enumerate().filter(|(at, _)| groups >> at & 1 == 1).map(|(_, id)| format!("{id}.{which}")).collect()
    };
    let mut zones = String::new();
    // A name some filter allows, or answers as another, may be answered each group another way.
    let special: BTreeSet<&str> =
        filters.iter().flat_map(|filter| filter.allowed.iter().chain(filter.instead.keys())).copied().collect();
    for name in &special {
        let (mut refused, mut ever, mut instead, mut by) = (0u64, 0u64, 0u64, None);
        for group in (0..ids.len()).map(|at| 1u64 << at) {
            let said: Vec<Says> = filters.iter().filter(|f| f.groups & group != 0).map(|f| f.says(name)).collect();
            let other = said.iter().find_map(|says| if let Says::Instead(by) = says { Some(*by) } else { None });
            match other {
                _ if said.contains(&Says::Refused) => refused |= group,
                Some(other) => {
                    by.get_or_insert(other);
                    instead |= group;
                }
                None => ever |= group,
            }
        }
        // A zone answers in one way but for the refused: where some groups are answered as another, the rest have no
        // zone here, and are answered as for the name above.
        let (kind, yes) = match (by, ever) {
            (Some(_), _) => ("redirect", instead),
            (None, 0) => ("always_nxdomain", 0),
            (None, ever) => ("transparent", ever),
        };
        let _ = writeln!(zones, "local-zone: \"{name}.\" {kind}");
        if let Some(by) = by {
            let _ = writeln!(zones, "local-data: \"{name}. CNAME {by}.\"");
        }
        let _ = writeln!(
            zones,
            "local-zone-tag: \"{name}.\" \"{}\"",
            [tags(refused, "no"), tags(yes, "yes")].concat().join(" ")
        );
    }

    // Every other name is refused the groups of each filter that lists it.
    let mut refused: Vec<(&str, u64)> =
        filters.iter().flat_map(|filter| filter.refused.iter().map(|name| (*name, filter.groups))).collect();
    refused.sort_unstable();
    let mut tagged: HashMap<u64, String> = HashMap::new();
    for same in refused.chunk_by(|a, b| a.0 == b.0) {
        let name = same[0].0;
        let groups = same.iter().fold(0, |all, (_, groups)| all | groups);
        if groups == 0 || special.contains(name) {
            continue;
        }
        let tags = tagged.entry(groups).or_insert_with(|| tags(groups, "no").join(" "));
        let _ = writeln!(zones, "local-zone: \"{name}.\" always_nxdomain\nlocal-zone-tag: \"{name}.\" \"{tags}\"");
    }
    zones
}

/// What Unbound's `server` clause starts with for `filtered`: the tags, a listener for each filtered group,
/// at the box's address in its subnet as `addresses` has them, answering the box's own names as the
/// group's view does (`views`, by the group's id), and the zones. Empty while no group is filtered.
pub fn listeners(
    filtered: &Filtered,
    addresses: &BTreeMap<String, Ipv4Addr>,
    views: &BTreeMap<String, String>,
) -> String {
    if filtered.groups.is_empty() {
        return String::new();
    }
    let tags: Vec<String> = filtered.groups.iter().map(|id| format!("{id}.no {id}.yes")).collect();
    let mut text = format!("\t# The name filters.\n\tdefine-tag: \"{}\"\n", tags.join(" "));
    for (id, address) in filtered.groups.iter().filter_map(|id| Some((id, addresses.get(id)?))) {
        let at = format!("{address}@{PORT}");
        let _ = write!(
            text,
            "\t# Where the firewall sends the DNS of access group {id}.\n\
             \tinterface: {at}\n\
             \tinterface-action: {at} allow\n\
             \tinterface-tag: {at} \"{id}.no {id}.yes\"\n\
             \tinterface-tag-action: {at} \"{id}.no\" always_nxdomain\n"
        );
        if let Some(view) = views.get(id) {
            let _ = writeln!(text, "\tinterface-view: {at} {view}");
        }
    }
    let _ = writeln!(text, "\tinclude: \"{}\"", filtered.zones);
    text
}

/// Adds to the HAL's `inet` table what keeps the filtered groups to their listeners, at `addresses`, and from
/// other resolvers. A group with no address there, or that is `captive`, has no listener.
pub fn add(
    inet: &mut Table,
    lan: &LanSide,
    filtered: &Filtered,
    addresses: &BTreeMap<String, Ipv4Addr>,
    captive: &BTreeSet<&str>,
) {
    let answered: BTreeMap<&String, &Ipv4Addr> =
        addresses.iter().filter(|(id, _)| filtered.groups.contains(*id) && !captive.contains(id.as_str())).collect();
    if answered.is_empty() {
        return;
    }
    let marks = |ids: &mut dyn Iterator<Item = &String>| -> Vec<u32> {
        let mut marks: Vec<u32> = ids.filter(|id| answered.contains_key(id)).map(|id| mark(id)).collect();
        marks.sort();
        marks
    };
    let protocols = ["udp", "tcp"];
    let from_the_lan = || lan.matches("iifname");
    let sent = answered.iter().flat_map(|(id, address)| {
        protocols.map(|protocol| {
            vec![
                from_the_lan(),
                is(ct("mark"), json!(mark(id))),
                is(payload(protocol, "dport"), json!(DNS)),
                json!({"dnat": {"family": "ip", "addr": address.to_string(), "port": PORT}}),
            ]
        })
    });
    inet.chains.push(Chain {
        name: LISTENERS.into(),
        // Before the chain that sends a group VLAN's DNS to the group's plain listener.
        hook: Some(Hook { kind: "nat", hook: "prerouting", priority: -101, policy: "accept", device: None }),
        rules: sent.collect(),
    });
    let all = marks(&mut answered.keys().copied());
    if let Some(input) = inet.chains.iter_mut().find(|chain| chain.name == "input") {
        input.rules.extend(protocols.map(|protocol| {
            let there = is(payload(protocol, "dport"), json!(PORT));
            vec![from_the_lan(), there, is(ct("mark"), set(&all)), json!({"accept": null})]
        }));
    }

    let reset = || json!({"reject": {"type": "tcp reset"}});
    let refuse = || json!({"reject": {"type": "icmp", "expr": "port-unreachable"}});
    let mut closed = vec![
        vec![is(ct("mark"), set(&all)), is(payload("tcp", "dport"), json!(ENCRYPTED)), reset()],
        vec![is(ct("mark"), set(&all)), is(payload("udp", "dport"), json!(ENCRYPTED)), refuse()],
    ];
    for (groups, addresses) in &filtered.unreachable {
        let marks = marks(&mut groups.iter());
        if marks.is_empty() {
            continue;
        }
        let addresses: Vec<Value> = addresses.iter().map(|address| json!(address.to_string())).collect();
        let there = is(payload("ip", "daddr"), json!({"set": addresses}));
        let tcp = is(json!({"meta": {"key": "l4proto"}}), json!("tcp"));
        closed.push(vec![is(ct("mark"), set(&marks)), there.clone(), tcp, reset()]);
        closed.push(vec![is(ct("mark"), set(&marks)), there, refuse()]);
    }
    inet.chains.push(Chain {
        name: CLOSED.into(),
        hook: Some(Hook { kind: "filter", hook: "forward", priority: -10, policy: "accept", device: None }),
        rules: closed,
    });
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{NameAnswer, NameInstead};

    use super::*;
    use crate::render::nftables::{Family, ruleset, tests::reachability};

    fn all(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn filter(groups: &[&str], refused: &[&str], allowed: &[&str]) -> NameFilter {
        // As the core hands them.
        let mut refused = refused.to_vec();
        refused.sort_unstable();
        NameFilter { groups: all(groups), refused: refused.join("\n"), allowed: all(allowed), ..NameFilter::default() }
    }

    fn search(groups: &[&str]) -> NameFilter {
        let instead = vec![NameInstead { names: all(&["example.org"]), by: "safe.example.org".into() }];
        NameFilter { instead, unreachable: all(&["192.0.2.53"]), ..filter(groups, &[], &[]) }
    }

    fn rendered(filters: Vec<NameFilter>) -> (Filtered, String) {
        render(&NameFilters { filters }).unwrap()
    }

    /// What Unbound answers a listener with the tags of `group` for `name`, by `zones`: as unbound.conf(5) has
    /// it, the closest zone above the name with one of the listener's tags, and the tag's own action first.
    fn answered(zones: &str, group: &str, name: &str) -> NameAnswer {
        let field = |line: &str| line.split('"').nth(1).unwrap().trim_end_matches('.').to_string();
        let (mut kinds, mut tags, mut data) = (HashMap::new(), HashMap::new(), HashMap::new());
        for line in zones.lines() {
            if line.starts_with("local-zone-tag:") {
                tags.insert(field(line), line.split('"').nth(3).unwrap().to_string());
            } else if line.starts_with("local-zone:") {
                assert!(kinds.insert(field(line), line.rsplit(' ').next().unwrap().to_string()).is_none(), "{line}");
            } else if let Some(at) = line.strip_prefix("local-data: ") {
                let fields: Vec<&str> = at.trim_matches('"').split(' ').collect();
                data.insert(fields[0].trim_end_matches('.').to_string(), fields[2].trim_end_matches('.').to_string());
            }
        }
        for above in and_above(name) {
            let Some(tags) = tags.get(above) else { continue };
            let has = |which: &str| tags.split(' ').any(|tag| tag == format!("{group}.{which}"));
            if has("no") {
                return NameAnswer::Refused;
            }
            if has("yes") {
                return match kinds[above].as_str() {
                    "redirect" => NameAnswer::Instead(data[above].clone()),
                    "transparent" => NameAnswer::AsEver,
                    other => panic!("{above} is {other} for a group it isn't refused"),
                };
            }
        }
        NameAnswer::AsEver
    }

    #[test]
    fn each_name_of_a_list_is_a_zone_tagged_with_the_groups_it_is_refused() {
        let (filtered, zones) = rendered(vec![
            filter(&["kids"], &["b.example.com", "a.example.com"], &[]),
            filter(&["teens", "kids"], &["b.example.com", "c.example.com"], &[]),
        ]);

        assert_eq!(filtered.groups, ["kids".to_string(), "teens".into()].into());
        assert_eq!(
            zones,
            "local-zone: \"a.example.com.\" always_nxdomain\n\
             local-zone-tag: \"a.example.com.\" \"kids.no\"\n\
             local-zone: \"b.example.com.\" always_nxdomain\n\
             local-zone-tag: \"b.example.com.\" \"kids.no teens.no\"\n\
             local-zone: \"c.example.com.\" always_nxdomain\n\
             local-zone-tag: \"c.example.com.\" \"kids.no teens.no\"\n"
        );
    }

    #[test]
    fn unbound_answers_each_group_what_the_area_says_whatever_filters_it_is_in() {
        let filters = vec![
            search(&["kids", "teens"]),
            filter(&["kids"], &["example.net", "ads.example.org", "cdn.ok.example.net"], &["ok.example.net"]),
            filter(&["kids", "guests"], &["ok.example.net", "www.example.org"], &["example.com"]),
            filter(&["guests"], &["x.example.org", "example.com"], &[]),
        ];
        let area = NameFilters { filters: filters.clone() };
        let (_, zones) = rendered(filters);

        for group in ["kids", "teens", "guests", "home"] {
            for name in [
                "example.net",
                "www.example.net",
                "ok.example.net",
                "www.ok.example.net",
                "cdn.ok.example.net",
                "example.org",
                "www.example.org",
                "ads.example.org",
                "safe.example.org",
                "x.example.org",
                "example.com",
                "www.example.com",
                "elsewhere.example",
            ] {
                assert_eq!(answered(&zones, group, name), area.answer(group, name), "{name} for {group} in:\n{zones}");
            }
        }
    }

    #[test]
    fn a_name_that_would_break_the_resolvers_file_and_an_address_that_isnt_one_are_refused() {
        for bad in ["example.com\" always_null", "Example.com", "router.home.arpa", ""] {
            let area = |filter| render(&NameFilters { filters: vec![filter] });
            assert!(area(filter(&["kids"], &["example.net", bad, "example.org"], &[])).is_err(), "{bad:?} refused");
            assert!(area(filter(&["kids"], &[], &[bad])).is_err(), "{bad:?} allowed");
            let instead = vec![NameInstead { names: all(&["example.org"]), by: bad.into() }];
            assert!(area(NameFilter { instead, ..filter(&["kids"], &[], &[]) }).is_err(), "{bad:?} instead");
        }
        let nowhere = NameFilter { unreachable: all(&["example.com"]), ..filter(&["kids"], &[], &[]) };
        assert!(render(&NameFilters { filters: vec![nowhere] }).is_err());
        assert!(render(&NameFilters { filters: vec![filter(&["ki ds"], &[], &[])] }).is_err());
    }

    fn address(last: u8) -> Ipv4Addr {
        Ipv4Addr::new(192, 168, 42, last)
    }

    #[test]
    fn a_filtered_group_has_a_listener_of_its_own_that_names_the_box_as_the_groups_view_does() {
        let (mut filtered, _) = rendered(vec![search(&["kids", "home", "gone"])]);
        filtered.zones = "/run/names.conf".into();
        let addresses = [("home".to_string(), address(1)), ("kids".into(), address(2))].into();

        let text = listeners(&filtered, &addresses, &[("kids".to_string(), "group-kids".to_string())].into());

        let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.starts_with('#')).collect();
        assert_eq!(
            lines,
            [
                "define-tag: \"gone.no gone.yes home.no home.yes kids.no kids.yes\"",
                "interface: 192.168.42.1@5054",
                "interface-action: 192.168.42.1@5054 allow",
                "interface-tag: 192.168.42.1@5054 \"home.no home.yes\"",
                "interface-tag-action: 192.168.42.1@5054 \"home.no\" always_nxdomain",
                "interface: 192.168.42.2@5054",
                "interface-action: 192.168.42.2@5054 allow",
                "interface-tag: 192.168.42.2@5054 \"kids.no kids.yes\"",
                "interface-tag-action: 192.168.42.2@5054 \"kids.no\" always_nxdomain",
                "interface-view: 192.168.42.2@5054 group-kids",
                "include: \"/run/names.conf\"",
            ]
        );
        assert_eq!(listeners(&Filtered::default(), &addresses, &BTreeMap::new()), "", "nothing without a filter");
    }

    #[test]
    fn the_firewall_sends_a_filtered_groups_dns_to_its_listener_and_refuses_other_resolvers() {
        let (filtered, _) = rendered(vec![search(&["home"])]);
        let addresses = [("home".to_string(), address(1)), ("visitors".into(), address(2))].into();
        let add = |filtered: &Filtered, captive: &[&str]| {
            let mut ruleset = ruleset(Some("wp1"), &LanSide::default(), &reachability()).unwrap();
            let inet = ruleset.tables.iter_mut().find(|t| t.family == Family::Inet).unwrap();
            super::add(inet, &LanSide::default(), filtered, &addresses, &captive.iter().copied().collect());
            inet.chains.clone()
        };
        let plain = add(&Filtered::default(), &[]);
        assert!(!plain.iter().any(|c| [LISTENERS, CLOSED].contains(&c.name.as_str())), "nothing without a filter");
        assert_eq!(add(&filtered, &["home"]), plain, "nor for a captive group, whose DNS goes elsewhere");

        let chains = add(&filtered, &[]);

        let rules = |name: &str| {
            let chain = chains.iter().find(|c| c.name == name).unwrap_or_else(|| panic!("no chain {name}"));
            chain.rules.iter().map(|rule| json!(rule).to_string()).collect::<Vec<_>>()
        };
        let sent = rules(LISTENERS);
        assert_eq!(sent.len(), 2, "over UDP and TCP: {sent:?}");
        for rule in &sent {
            assert!(rule.contains(&mark("home").to_string()) && rule.contains(r#""addr":"192.168.42.1""#), "{rule}");
        }
        let closed = rules(CLOSED).join("\n");
        assert!(closed.contains("853") && closed.contains("192.0.2.53"), "{closed}");
        assert!(!closed.contains(&mark("visitors").to_string()), "{closed}");
        assert_eq!(rules("input").iter().filter(|rule| rule.contains("5054")).count(), 2);
    }
}
