//! The resolver as Unbound reports it over its control socket: where it forwards (`unbound-control
//! forward`), its local data (`unbound-control list_local_data`), its captive view's
//! (`unbound-control view_list_local_data captive`) and each group's view's, compared with what the
//! renderer says.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
};

use crate::render::unbound::{Record, Unbound, VIEW, ZONE};

/// Where Unbound forwards every lookup, from `unbound-control forward`: its addresses on one line,
/// or `off (using root hints)` (none: it resolves from the root itself).
pub fn forwarders(text: &str) -> Result<BTreeSet<Ipv4Addr>, String> {
    let text = text.trim();
    if text.starts_with("off") {
        return Ok(BTreeSet::new());
    }
    text.split_whitespace()
        .map(|word| word.parse().map_err(|_| format!("Unbound forwards to {word:?}, which isn't an IPv4 address")))
        .collect()
}

/// Unbound's local data, from `unbound-control list_local_data`: one record a line, `name TTL class
/// type data`, with blank lines between.
pub fn local_data(text: &str) -> Result<Vec<Record>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields.as_slice() {
                [name, ttl, _class, kind, data @ ..] if !data.is_empty() && ttl.parse::<u32>().is_ok() => {
                    Ok(Record { name: (*name).into(), kind: (*kind).into(), data: data.join(" ") })
                }
                _ => Err(format!("Unbound's local data has a line the HAL can't read: {line:?}")),
            }
        })
        .collect()
}

/// How Unbound differs from `unbound`, in the HAL's words; empty when it doesn't. `local_data` is
/// its global local data, `captive_data` its captive view's, and `group_data` each group view's, by
/// the view's name. Only the local data in [`ZONE`]
/// (and in the captive view, at the root) is the HAL's; Unbound's own (`localhost.` and the like)
/// is left alone.
pub fn resolver(
    unbound: &Unbound,
    forwarders: &BTreeSet<Ipv4Addr>,
    local_data: &[Record],
    captive_data: &[Record],
    group_data: &BTreeMap<String, Vec<Record>>,
) -> Vec<String> {
    let mut differences = Vec::new();
    if forwarders != &unbound.forwarders {
        differences.push(format!("Unbound forwards to {}, not {}", servers(forwarders), servers(&unbound.forwarders)));
    }
    compare("", &unbound.local_data, local_data.iter().filter(|r| in_zone(&r.name)), &mut differences);
    let captive = captive_data.iter().filter(|r| r.name == "." || in_zone(&r.name));
    compare(&format!(" in its {VIEW} view"), &unbound.captive_data, captive, &mut differences);
    for (view, desired) in &unbound.group_data {
        let seen = group_data.get(view).into_iter().flatten().filter(|r| in_zone(&r.name));
        compare(&format!(" in its {view} view"), desired, seen, &mut differences);
    }
    differences
}

fn compare<'a>(
    in_view: &str,
    desired: &BTreeSet<Record>,
    seen: impl Iterator<Item = &'a Record>,
    differences: &mut Vec<String>,
) {
    let seen: BTreeSet<&Record> = seen.collect();
    for record in &seen {
        if !desired.contains(record) {
            differences.push(format!("Unbound answers {record}{in_view}, which isn't the HAL's"));
        }
    }
    for record in desired {
        if !seen.contains(record) {
            differences.push(format!("Unbound doesn't answer {record}{in_view}"));
        }
    }
}

/// The settings in Unbound's file, as Unbound reads them: each line trimmed, without comments and
/// blank lines.
pub fn settings(text: &str) -> Vec<&str> {
    text.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).collect()
}

fn in_zone(name: &str) -> bool {
    name.eq_ignore_ascii_case(ZONE) || name.to_ascii_lowercase().ends_with(&format!(".{ZONE}"))
}

fn servers(forwarders: &BTreeSet<Ipv4Addr>) -> String {
    if forwarders.is_empty() {
        return "the root itself".into();
    }
    forwarders.iter().map(Ipv4Addr::to_string).collect::<Vec<_>>().join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::unbound::render;

    const LOCAL_DATA: &str = include_str!("../../testdata/unbound-list-local-data.txt");
    const CAPTIVE_DATA: &str = include_str!("../../testdata/unbound-view-list-local-data-captive.txt");

    fn isp(last: u8) -> Ipv4Addr {
        Ipv4Addr::new(198, 51, 100, last)
    }

    fn recorded() -> Unbound {
        render("192.168.37.1".parse().unwrap(), &[], &[isp(53)])
    }

    fn captive() -> Vec<Record> {
        local_data(CAPTIVE_DATA).unwrap()
    }

    #[test]
    fn the_forwarders_read_in_any_order_and_off_is_none() {
        assert_eq!(forwarders("198.51.100.53\n"), Ok([isp(53)].into()));
        assert_eq!(forwarders("198.51.100.55 198.51.100.54\n"), Ok([isp(54), isp(55)].into()));
        assert_eq!(forwarders("off (using root hints)\n"), Ok(BTreeSet::new()));
        assert!(forwarders("ns.example.com. 198.51.100.53\n").is_err());
    }

    #[test]
    fn the_local_data_and_the_captive_views_as_recorded_read_and_are_as_rendered() {
        let records = local_data(LOCAL_DATA).unwrap();

        assert!(records.iter().any(|r| r.name == "localhost." && r.kind == "A" && r.data == "127.0.0.1"));
        assert!(records.iter().any(|r| r.kind == "SOA" && r.data.starts_with("localhost. nobody.invalid. 1")));
        assert!(captive().iter().any(|r| r.name == "." && r.data == "192.168.37.1"));
        assert_eq!(
            resolver(&recorded(), &[isp(53)].into(), &records, &captive(), &BTreeMap::new()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn other_forwarders_and_a_name_in_the_zone_added_or_missing_are_differences() {
        let mut records = local_data(LOCAL_DATA).unwrap();
        records.retain(|r| r.name != "router.home.arpa.");
        records.push(Record { name: "Printer.Home.Arpa.".into(), kind: "A".into(), data: "192.168.37.9".into() });

        let differences = resolver(&recorded(), &BTreeSet::new(), &records, &captive(), &BTreeMap::new());

        assert_eq!(
            differences,
            [
                "Unbound forwards to the root itself, not 198.51.100.53",
                "Unbound answers Printer.Home.Arpa. A 192.168.37.9, which isn't the HAL's",
                "Unbound doesn't answer router.home.arpa. A 192.168.37.1",
            ]
        );
    }

    #[test]
    fn a_captive_view_that_answers_otherwise_or_is_missing_differs() {
        let records = local_data(LOCAL_DATA).unwrap();
        let mut moved = captive();
        moved.retain(|r| r.name != ".");
        moved.push(Record { name: ".".into(), kind: "A".into(), data: "192.168.38.1".into() });

        assert_eq!(
            resolver(&recorded(), &[isp(53)].into(), &records, &moved, &BTreeMap::new()),
            [
                "Unbound answers . A 192.168.38.1 in its captive view, which isn't the HAL's",
                "Unbound doesn't answer . A 192.168.37.1 in its captive view",
            ]
        );
        assert_eq!(resolver(&recorded(), &[isp(53)].into(), &records, &[], &BTreeMap::new()).len(), 2, "no view");
    }

    #[test]
    fn a_group_view_that_names_the_appliance_elsewhere_or_is_missing_differs() {
        let records = local_data(LOCAL_DATA).unwrap();
        let unbound = render("192.168.37.1".parse().unwrap(), &[("home".into(), "192.168.42.1".parse().unwrap())], &[]);
        let at = |name: &str, data: &str| Record { name: name.into(), kind: "A".into(), data: data.into() };
        let seen = |data: &str| {
            let records = vec![at("router.home.arpa.", data), at("wrenway.home.arpa.", data)];
            BTreeMap::from([("group-home".to_string(), records)])
        };

        assert_eq!(
            resolver(&unbound, &BTreeSet::new(), &records, &captive(), &seen("192.168.42.1")),
            Vec::<String>::new()
        );
        assert_eq!(
            resolver(&unbound, &BTreeSet::new(), &records, &captive(), &seen("192.168.37.1")),
            [
                "Unbound answers router.home.arpa. A 192.168.37.1 in its group-home view, which isn't the HAL's",
                "Unbound answers wrenway.home.arpa. A 192.168.37.1 in its group-home view, which isn't the HAL's",
                "Unbound doesn't answer router.home.arpa. A 192.168.42.1 in its group-home view",
                "Unbound doesn't answer wrenway.home.arpa. A 192.168.42.1 in its group-home view",
            ]
        );
        assert_eq!(resolver(&unbound, &BTreeSet::new(), &records, &captive(), &BTreeMap::new()).len(), 2, "no view");
    }

    #[test]
    fn a_comment_in_the_file_is_no_change_and_a_line_added_by_hand_is() {
        let config = recorded().config;

        assert_eq!(
            settings(&format!(
                "# a note

{config}"
            )),
            settings(&config)
        );
        assert_ne!(
            settings(&format!(
                "{config}server:
	interface: 0.0.0.0
"
            )),
            settings(&config)
        );
    }

    #[test]
    fn a_line_without_its_fields_is_refused() {
        assert!(local_data("router.home.arpa.\t3600\tIN\n").is_err());
        assert!(local_data("no view with name: captive\n").is_err(), "a view that isn't there");
    }
}
