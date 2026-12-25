use serde::{Deserialize, Serialize};

/// Area: name filters. Which names the resolver refuses the devices of some access groups, and what it
/// answers them otherwise (`docs/design/hal.md`, "Name filters"). Every group in no filter is answered as
/// if there were none.
///
/// For a group in a filter the HAL also closes the ways past its resolver: DNS to any address, the
/// box's or not, is answered by the box as that group's, DNS over TLS and over QUIC (port 853) is
/// refused, and so is everything to the filter's `unreachable` addresses, open connections included.
///
/// The core hands it right after the networks area and before the reachability area, which opens the box
/// to its devices: so at boot no device of a filtered group is ever answered without its filter. A HAL that
/// was started again leaves the resolver as it is until it is handed. Filters the HAL can't carry leave it
/// answering everyone as before the call, and hold up no other area.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct NameFilters {
    // The filters. A group may be in several: a name is refused it when any of them refuses it, and
    // answered as another when one of them says so and none refuses it.
    #[serde(default)]
    pub filters: Vec<NameFilter>,
}

/// One filter. What it says of a name is what its nearest entry says: the one for the name itself, or
/// else for the closest name above it (`example.com` is above `www.example.com`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct NameFilter {
    // The ids of the access groups it is for.
    #[serde(default)]
    pub groups: Vec<String>,
    // The names refused, each with every name under it: sorted, one a line, as [`is_a_name`] has them.
    // One text and not a list, for there may be a million.
    #[serde(default)]
    pub refused: String,
    // The names answered as ever, each with every name under it, though a name above one is refused.
    // One that is refused too is answered.
    #[serde(default)]
    pub allowed: Vec<String>,
    // The names answered as another, each with every name under it but the other itself.
    #[serde(default)]
    pub instead: Vec<NameInstead>,
    // The IPv4 addresses the groups' devices can't reach: resolvers that take encrypted DNS at an
    // address of their own.
    #[serde(default)]
    pub unreachable: Vec<String>,
}

/// Names that are answered as another is, as a search engine's are to keep its safe search on.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct NameInstead {
    pub names: Vec<String>,
    // The name they are answered as.
    pub by: String,
}

/// What a group's devices are answered for a name ([`NameFilters::answer`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameAnswer {
    /// What everyone is.
    AsEver,
    /// That there is no such name.
    Refused,
    /// What this other name is answered.
    Instead(String),
}

impl NameFilters {
    /// The filters the access group `group` is in.
    pub fn of<'a>(&'a self, group: &'a str) -> impl Iterator<Item = &'a NameFilter> {
        self.filters.iter().filter(move |filter| filter.groups.iter().any(|id| id == group))
    }

    /// What a device in the access group `group` is answered for `name`: the rules above, for a HAL that
    /// resolves nothing itself.
    pub fn answer(&self, group: &str, name: &str) -> NameAnswer {
        let answers: Vec<NameAnswer> = self.of(group).map(|filter| filter.answer(name)).collect();
        if answers.contains(&NameAnswer::Refused) {
            return NameAnswer::Refused;
        }
        answers.into_iter().find(|answer| *answer != NameAnswer::AsEver).unwrap_or(NameAnswer::AsEver)
    }
}

impl NameFilter {
    /// What this filter alone says of `name`.
    pub fn answer(&self, name: &str) -> NameAnswer {
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        let refused: Vec<&str> = self.refused.lines().collect();
        for above in and_above(&name) {
            if self.allowed.iter().any(|allowed| allowed == above) || self.instead.iter().any(|i| i.by == above) {
                return NameAnswer::AsEver;
            }
            if let Some(instead) = self.instead.iter().find(|i| i.names.iter().any(|name| name == above)) {
                return NameAnswer::Instead(instead.by.clone());
            }
            if refused.binary_search(&above).is_ok() {
                return NameAnswer::Refused;
            }
        }
        NameAnswer::AsEver
    }
}

/// `name`, and then each name above it, the closest first: `www.example.com`, `example.com`, `com`.
pub fn and_above(name: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(name), |name| name.split_once('.').map(|(_, above)| above))
}

/// Whether `name` is a name a filter may have: as DNS has them, in lower case and without the dot at the
/// end, of two parts or more, each of `a-z`, `0-9`, `-` and `_`. One in another alphabet is written as
/// DNS carries it (`xn--…`). None of the box's own names is one, nor any other that is answered at home
/// alone (`home.arpa`, `local`).
pub fn is_a_name(name: &str) -> bool {
    let part = |part: &str| {
        (1..=63).contains(&part.len())
            && part.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_'))
            && !part.starts_with('-')
    };
    let at_home = |zone: &str| and_above(name).any(|above| above == zone);
    name.len() <= 253
        && name.contains('.')
        && name.split('.').all(part)
        // An address is no name.
        && !name.rsplit('.').next().is_some_and(|last| last.bytes().all(|b| b.is_ascii_digit()))
        && !["arpa", "local", "localhost"].into_iter().any(at_home)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filter(groups: &[&str], refused: &str, allowed: &[&str]) -> NameFilter {
        NameFilter {
            groups: groups.iter().map(ToString::to_string).collect(),
            refused: refused.into(),
            allowed: allowed.iter().map(ToString::to_string).collect(),
            ..NameFilter::default()
        }
    }

    #[test]
    fn the_nearest_entry_says_what_a_name_is_answered_and_only_in_the_filters_groups() {
        let filters =
            NameFilters { filters: vec![filter(&["kids"], "bad.example.com\nexample.net", &["ok.example.net"])] };

        for refused in ["bad.example.com", "www.bad.example.com", "BAD.example.com.", "example.net", "a.example.net"] {
            assert_eq!(filters.answer("kids", refused), NameAnswer::Refused, "{refused}");
            assert_eq!(filters.answer("home", refused), NameAnswer::AsEver, "{refused}");
        }
        for ever in ["example.com", "notbad.example.com", "ok.example.net", "www.ok.example.net", "com"] {
            assert_eq!(filters.answer("kids", ever), NameAnswer::AsEver, "{ever}");
        }
    }

    #[test]
    fn a_group_in_two_filters_is_refused_what_either_refuses() {
        let search = NameFilter {
            instead: vec![NameInstead { names: vec!["example.org".into()], by: "safe.example.org".into() }],
            ..filter(&["kids", "teens"], "", &["example.net"])
        };
        let filters = NameFilters { filters: vec![search, filter(&["kids"], "ads.example.org\nexample.net", &[])] };

        assert_eq!(filters.answer("kids", "example.net"), NameAnswer::Refused, "the other allows it only for itself");
        assert_eq!(filters.answer("teens", "example.net"), NameAnswer::AsEver);
        assert_eq!(filters.answer("kids", "www.example.org"), NameAnswer::Instead("safe.example.org".into()));
        assert_eq!(filters.answer("kids", "safe.example.org"), NameAnswer::AsEver, "never as itself, round and round");
        assert_eq!(filters.answer("kids", "ads.example.org"), NameAnswer::Refused);
    }

    #[test]
    fn a_name_is_one_that_dns_and_the_resolvers_file_take_and_never_one_of_the_homes() {
        for name in ["example.com", "a-b.c_d.example", "xn--bcher-kva.example", "1.example.com"] {
            assert!(is_a_name(name), "{name}");
        }
        let long = format!("{}.example.com", "a".repeat(64));
        for name in [
            "",
            "com",
            "Example.com",
            "example.com.",
            ".example.com",
            "a..b",
            "a b.com",
            "a\".com",
            "b\u{fc}cher.example",
            "192.0.2.1",
            "-a.example.com",
            "router.home.arpa",
            "arpa",
            "router.local",
            &long,
        ] {
            assert!(!is_a_name(name), "{name:?}");
        }
    }
}
