//! Name filters (pure): the area in, what Unbound and the firewall do for the filtered groups out.
//!
//! - **In Unbound** each name of a filter is a local zone, tagged with the groups it is for, in a file of
//!   its own ([`Filtered::zones`]) that Unbound's own configuration includes: a list may be a million
//!   names. A filtered group has a listener of its own, on the box's address in its subnet at port
//!   [`PORT`], which carries the group's tags ([`listeners`]), so every other listener answers as if there were no
//!   filter. Unbound takes the closest zone above a name whose tags are the listener's, which is the
//!   area's rule.
//! - **A group has a tag for each answer**, which its listener gives for it, whatever the zone is of:
//!   `<id>.no` for the names refused it, `<id>.ever` for those it is answered though one above them isn't, and
//!   `<id>.as0`, `<id>.as1`… for those answered as another, by which other ([`Filtered::instead`]).
//! - **In the firewall** ([`add`]) the DNS of a filtered group that the box takes in, to any address, goes to
//!   the group's listener, by the connection's mark, so it holds for a device on the LAN untagged and on the
//!   group's VLAN alike. So does what the box itself sends to the group's address ([`FROM_THE_BOX`]): a VPN's
//!   plugin hands on as the box's own what a device looks up there through its tunnel, also a device of the
//!   group that is at home (#470). A chain on `forward`, before the reachability's own, refuses DNS over TLS and over
//!   QUIC and the filters' unreachable addresses, open connections included. It refuses rather than drops, so
//!   that a device goes on to the box's own resolver at once.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt::Write,
    net::Ipv4Addr,
};

use serde::{Deserialize, Serialize};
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

/// The name of the chain that sends the box's own DNS to a filtered group's address to the group's listener.
pub const FROM_THE_BOX: &str = "filtered_names_box";

/// The name of the chain that keeps the filtered groups from other resolvers.
pub const CLOSED: &str = "other_resolvers";

/// The most access groups the filters may name, and the most unreachable addresses of one.
const MOST_GROUPS: usize = 64;
const MOST_ADDRESSES: usize = 4096;

/// The name filters area, rendered: everything but the lists themselves, which are in the file of the zones.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Filtered {
    /// The ids of the groups in any filter.
    pub groups: BTreeSet<String>,
    /// The names that others are answered as, sorted.
    pub instead: Vec<String>,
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
    let instead: BTreeSet<&str> = filters.iter().flat_map(|filter| filter.instead.values()).copied().collect();
    let instead: Vec<String> = instead.into_iter().map(str::to_owned).collect();
    let zones = zones(&filters, &ids, &instead);
    Ok((Filtered { groups, instead, zones: String::new(), unreachable }, zones))
}

/// The zones of `filters`, whose groups are `ids` by their bits, and which answer names as those of `instead`.
fn zones(filters: &[Checked], ids: &[&str], instead: &[String]) -> String {
    let mut zones = String::new();
    // Its type is never used: the listener's tags have an answer of their own, and to a listener without
    // them there is no such zone.
    let mut zone = |name: &str, tags: &str| {
        let _ = writeln!(zones, "local-zone: \"{name}.\" always_nxdomain\nlocal-zone-tag: \"{name}.\" \"{tags}\"");
    };
    // A name some filter allows, or answers as another, may be answered each group another way.
    let special: BTreeSet<&str> =
        filters.iter().flat_map(|filter| filter.allowed.iter().chain(filter.instead.keys())).copied().collect();
    for name in &special {
        let tag = |(at, id): (usize, &&str)| {
            let said: Vec<Says> = filters.iter().filter(|f| f.groups >> at & 1 == 1).map(|f| f.says(name)).collect();
            let other = said.iter().find_map(|says| if let Says::Instead(by) = says { Some(*by) } else { None });
            match other.and_then(|by| instead.iter().position(|name| name == by)) {
                _ if said.contains(&Says::Refused) => format!("{id}.no"),
                Some(by) => format!("{id}.as{by}"),
                None => format!("{id}.ever"),
            }
        };
        zone(name, &ids.iter().enumerate().map(tag).collect::<Vec<_>>().join(" "));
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
        let tags = tagged.entry(groups).or_insert_with(|| {
            let these = ids.iter().enumerate().filter(|(at, _)| groups >> at & 1 == 1);
            these.map(|(_, id)| format!("{id}.no")).collect::<Vec<_>>().join(" ")
        });
        zone(name, tags);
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
    let tags = |id: &String| {
        let others = (0..filtered.instead.len()).map(|by| format!(" {id}.as{by}"));
        format!("{id}.no {id}.ever{}", others.collect::<String>())
    };
    let all: Vec<String> = filtered.groups.iter().map(tags).collect();
    let mut text = format!("\t# The name filters.\n\tdefine-tag: \"{}\"\n", all.join(" "));
    for (id, address) in filtered.groups.iter().filter_map(|id| Some((id, addresses.get(id)?))) {
        let at = format!("{address}@{PORT}");
        let _ = write!(
            text,
            "\t# Where the firewall sends the DNS of access group {id}.\n\
             \tinterface: {at}\n\
             \tinterface-action: {at} allow\n\
             \tinterface-tag: {at} \"{}\"\n\
             \tinterface-tag-action: {at} \"{id}.no\" always_nxdomain\n\
             \tinterface-tag-action: {at} \"{id}.ever\" always_transparent\n",
            tags(id)
        );
        for (by, name) in filtered.instead.iter().enumerate() {
            let _ = writeln!(text, "\tinterface-tag-action: {at} \"{id}.as{by}\" redirect");
            let _ = writeln!(text, "\tinterface-tag-data: {at} \"{id}.as{by}\" \"CNAME {name}.\"");
        }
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
    let handed_on = answered.values().flat_map(|address| {
        protocols.map(|protocol| {
            vec![
                is(payload("ip", "daddr"), json!(address.to_string())),
                is(payload(protocol, "dport"), json!(DNS)),
                json!({"dnat": {"family": "ip", "addr": address.to_string(), "port": PORT}}),
            ]
        })
    });
    inet.chains.push(Chain {
        name: FROM_THE_BOX.into(),
        hook: Some(Hook { kind: "nat", hook: "output", priority: -101, policy: "accept", device: None }),
        rules: handed_on.collect(),
    });
    let all = marks(&mut answered.keys().copied());
    if let Some(input) = inet.chains.iter_mut().find(|chain| chain.name == "input") {
        // Each its own alone, for another's may refuse less.
        input.rules.extend(answered.iter().flat_map(|(id, address)| {
            protocols.map(|protocol| {
                let to = is(payload("ip", "daddr"), json!(address.to_string()));
                let there = is(payload(protocol, "dport"), json!(PORT));
                vec![from_the_lan(), to, there, is(ct("mark"), json!(mark(id))), json!({"accept": null})]
            })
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

    /// What Unbound answers a filtered group's listener for `name`, by `zones`: as unbound.conf(5) has it, the
    /// closest zone above the name with one of the listener's tags, and what the listener has for the tag.
    fn answered((filtered, zones): &(Filtered, String), group: &str, name: &str) -> NameAnswer {
        let addresses = [(group.to_string(), address(1))].into();
        let listener = listeners(filtered, &addresses, &BTreeMap::new());
        // What the lines that start with `key` have between their quotes.
        let quoted = |text: &str, key: &str| -> Vec<Vec<String>> {
            let lines = text.lines().map(str::trim).filter(|line| line.starts_with(&format!("{key}: ")));
            lines.map(|line| line.split('"').map(|field| field.trim().to_owned()).collect()).collect()
        };
        let zones: HashMap<String, String> =
            quoted(zones, "local-zone-tag").into_iter().map(|line| (line[1].clone(), line[3].clone())).collect();
        let actions: HashMap<String, String> =
            quoted(&listener, "interface-tag-action").into_iter().map(|l| (l[1].clone(), l[2].clone())).collect();
        let data: HashMap<String, String> =
            quoted(&listener, "interface-tag-data").into_iter().map(|l| (l[1].clone(), l[3].clone())).collect();
        for above in and_above(name) {
            let Some(tags) = zones.get(&format!("{above}.")) else { continue };
            let Some(tag) = tags.split(' ').find(|tag| actions.contains_key(*tag)) else { continue };
            return match actions[tag].as_str() {
                "always_nxdomain" => NameAnswer::Refused,
                "always_transparent" => NameAnswer::AsEver,
                "redirect" => {
                    NameAnswer::Instead(data[tag].strip_prefix("CNAME ").unwrap().trim_end_matches('.').into())
                }
                other => panic!("{other}"),
            };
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
            // One name answered another group as yet another, and one so that a third group is only allowed.
            NameFilter {
                instead: vec![NameInstead {
                    names: all(&["example.org", "www.example.net"]),
                    by: "other.example.com".into(),
                }],
                ..filter(&["cousins"], &["example.net"], &[])
            },
            filter(&["pets"], &["example.net"], &["www.example.net"]),
        ];
        let area = NameFilters { filters: filters.clone() };
        let rendered = rendered(filters);

        for group in ["kids", "teens", "guests", "pets", "cousins", "home"] {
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
                "other.example.com",
                "elsewhere.example",
            ] {
                let answered = answered(&rendered, group, name);
                assert_eq!(answered, area.answer(group, name), "{name} for {group} in:\n{}", rendered.1);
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
                "define-tag: \"gone.no gone.ever gone.as0 home.no home.ever home.as0 kids.no kids.ever kids.as0\"",
                "interface: 192.168.42.1@5054",
                "interface-action: 192.168.42.1@5054 allow",
                "interface-tag: 192.168.42.1@5054 \"home.no home.ever home.as0\"",
                "interface-tag-action: 192.168.42.1@5054 \"home.no\" always_nxdomain",
                "interface-tag-action: 192.168.42.1@5054 \"home.ever\" always_transparent",
                "interface-tag-action: 192.168.42.1@5054 \"home.as0\" redirect",
                "interface-tag-data: 192.168.42.1@5054 \"home.as0\" \"CNAME safe.example.org.\"",
                "interface: 192.168.42.2@5054",
                "interface-action: 192.168.42.2@5054 allow",
                "interface-tag: 192.168.42.2@5054 \"kids.no kids.ever kids.as0\"",
                "interface-tag-action: 192.168.42.2@5054 \"kids.no\" always_nxdomain",
                "interface-tag-action: 192.168.42.2@5054 \"kids.ever\" always_transparent",
                "interface-tag-action: 192.168.42.2@5054 \"kids.as0\" redirect",
                "interface-tag-data: 192.168.42.2@5054 \"kids.as0\" \"CNAME safe.example.org.\"",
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
        assert!(
            !plain.iter().any(|c| [LISTENERS, FROM_THE_BOX, CLOSED].contains(&c.name.as_str())),
            "nothing without a filter"
        );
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
        let handed_on = rules(FROM_THE_BOX);
        assert_eq!(handed_on.len(), 2, "over UDP and TCP: {handed_on:?}");
        assert!(handed_on.iter().all(|rule| rule.matches("192.168.42.1\"").count() == 2), "{handed_on:?}");
        let closed = rules(CLOSED).join("\n");
        assert!(closed.contains("853") && closed.contains("192.0.2.53"), "{closed}");
        assert!(!closed.contains(&mark("visitors").to_string()), "{closed}");
        let taken: Vec<String> = rules("input").into_iter().filter(|rule| rule.contains("5054")).collect();
        assert_eq!(taken.len(), 2, "{taken:?}");
        let its_own = |rule: &String| rule.contains(&mark("home").to_string()) && rule.contains("192.168.42.1");
        assert!(taken.iter().all(its_own), "no group asks another's listener: {taken:?}");
    }
}
