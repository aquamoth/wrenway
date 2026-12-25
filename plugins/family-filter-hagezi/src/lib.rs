//! The family filter (#383): adult sites, and the ways around the filter, are refused to the access groups
//! an owner chooses, and search engines answer them with safe search on.
//!
//! **It filters nothing itself**: it says what to refuse ([`FamilyFilter::filter`]), and the router
//! fetches the lists and has its own resolver go by them. So it holds no list, and what it says follows
//! from its settings alone.
//!
//! **The lists are HaGeZi's** (<https://github.com/hagezi/dns-blocklists>, GPL-3.0). The router fetches
//! them from there; neither this program nor Wrenway carries them.
//!
//! It is a library too, so that the hardware simulator runs this very plugin.

mod search;

use std::sync::Mutex;

use wrenway_plugin::{Configuration, Filter, Info, NameList, Plugin, Status, async_trait};

pub const ID: &str = "family-filter-hagezi";

/// Where HaGeZi's lists are: the repository, then the mirrors it names itself.
const SOURCES: [&str; 3] = [
    "https://raw.githubusercontent.com/hagezi/dns-blocklists/main/wildcard/",
    "https://gitlab.com/hagezi/mirror/-/raw/main/dns-blocklists/wildcard/",
    "https://codeberg.org/hagezi/mirror2/raw/branch/main/dns-blocklists/wildcard/",
];

/// The list of adult sites.
const ADULT: &str = "nsfw-onlydomains.txt";

/// The list of what leads around the filter: resolvers over HTTPS, VPNs, proxies and Tor.
const AROUND: &str = "doh-vpn-proxy-bypass-onlydomains.txt";

/// The list of search engines that have no safe search.
const UNSAFE_SEARCH: &str = "nosafesearch-onlydomains.txt";

/// Names that lead around the filter, whether the list has them or not: Firefox leaves the router's
/// resolver alone while the first doesn't exist, and Apple's Private Relay is off while its names don't.
const ALWAYS_AROUND: [&str; 5] =
    ["use-application-dns.net", "mask.icloud.com", "mask-h2.icloud.com", "dns.google", "cloudflare-dns.com"];

/// Resolvers that take encrypted DNS at an address of their own, with no name to refuse: Cloudflare's,
/// Google's, Quad9's, OpenDNS's and AdGuard's.
const RESOLVERS: [&str; 20] = [
    "1.1.1.1",
    "1.0.0.1",
    "1.1.1.2",
    "1.0.0.2",
    "1.1.1.3",
    "1.0.0.3",
    "8.8.8.8",
    "8.8.4.4",
    "9.9.9.9",
    "149.112.112.112",
    "9.9.9.10",
    "149.112.112.10",
    "9.9.9.11",
    "149.112.112.11",
    "208.67.222.222",
    "208.67.220.220",
    "94.140.14.14",
    "94.140.15.15",
    "94.140.14.140",
    "94.140.14.141",
];

pub struct FamilyFilter {
    version: String,
    configuration: Mutex<Configuration>,
}

impl FamilyFilter {
    /// The version `version` of it, with no group chosen yet.
    pub fn new(version: &str) -> FamilyFilter {
        FamilyFilter { version: version.into(), configuration: Mutex::default() }
    }

    /// What the router is to refuse with these settings.
    fn filter(configuration: &Configuration) -> Filter {
        let (blocked, allowed) = (sites(configuration.text("blocked")).0, sites(configuration.text("allowed")).0);
        let is_under = |name: &str, sites: &[String]| {
            sites
                .iter()
                .any(|site| name.strip_suffix(site.as_str()).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
        };
        let safe_search = configuration.switch("safe_search");
        let mut filter = Filter {
            groups: "groups".into(),
            lists: vec![list(ADULT), list(AROUND)],
            refused: ALWAYS_AROUND.map(String::from).to_vec(),
            allowed: allowed.clone(),
            instead: vec![],
            unreachable: RESOLVERS.map(String::from).to_vec(),
        };
        // An owner who allows a way around has it.
        filter.refused.retain(|name| !is_under(name, &allowed));
        if safe_search {
            filter.lists.push(list(UNSAFE_SEARCH));
            filter.instead = search::safe();
            filter.allowed.extend(search::KEPT.map(String::from));
        }
        // What an owner blocks is so, whatever else is said of it.
        for instead in &mut filter.instead {
            instead.names.retain(|name| !is_under(name, &blocked));
        }
        filter.allowed.retain(|name| allowed.contains(name) || !is_under(name, &blocked));
        filter.refused.extend(blocked);
        filter
    }
}

#[async_trait]
impl Plugin for FamilyFilter {
    fn info(&self) -> Info {
        Info { id: ID.into(), version: self.version.clone() }
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        *self.configuration.lock().expect("the configuration's lock") = configuration;
        Ok(())
    }

    async fn status(&self) -> Status {
        let configuration = self.configuration.lock().expect("the configuration's lock").clone();
        let wrong = ["blocked", "allowed"].into_iter().flat_map(|name| sites(configuration.text(name)).1).next();
        let groups: Vec<&str> = configuration.groups("groups").iter().map(|group| group.name.as_str()).collect();
        let status = match (groups.split_last(), wrong) {
            (None, _) => Status::attention("Choose the access groups"),
            (_, Some(wrong)) => Status::attention(format!("Write {wrong} as a site, like example.com")),
            (Some((one, [])), None) => Status::well(format!("On for {one}")),
            (Some((last, others)), None) => Status::well(format!("On for {} and {last}", others.join(", "))),
        };
        status.with_filter(FamilyFilter::filter(&configuration))
    }
}

fn list(name: &str) -> NameList {
    NameList { urls: SOURCES.iter().map(|source| format!("{source}{name}")).collect() }
}

/// Every list it may name: of adult sites, of ways around the filter, and of search engines that have no
/// safe search.
pub fn lists() -> [NameList; 3] {
    [ADULT, AROUND, UNSAFE_SEARCH].map(list)
}

/// The sites an owner wrote in `text`, by their names, and what of it is none. They are apart by commas or
/// spaces, and each may be written as a browser shows it: `https://www.example.com/page` is `example.com`.
fn sites(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut sites, mut others) = (vec![], vec![]);
    for written in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|w| !w.is_empty()) {
        match site(written) {
            Some(site) => sites.push(site),
            None => others.push(written.to_owned()),
        }
    }
    (sites, others)
}

fn site(written: &str) -> Option<String> {
    let rest = written.split_once("://").map_or(written, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#', ':']).next()?;
    let name = idna::domain_to_ascii_strict(host.trim_start_matches("*.").trim_end_matches('.')).ok()?;
    let name = name.strip_prefix("www.").filter(|rest| rest.contains('.')).unwrap_or(&name);
    let last = name.rsplit('.').next().unwrap_or_default();
    (name.contains('.') && !last.bytes().all(|b| b.is_ascii_digit())).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_taken_as_a_browser_shows_it() {
        for (written, name) in [
            ("example.com", "example.com"),
            ("https://www.Example.com/a?b#c", "example.com"),
            ("*.example.com.", "example.com"),
            ("shop.example.com:8443", "shop.example.com"),
            ("b\u{fc}cher.example", "xn--bcher-kva.example"),
            ("www.example", "www.example"),
        ] {
            assert_eq!(site(written).as_deref(), Some(name), "{written}");
        }
        for none in ["example", "192.0.2.1", "a..b", "https://", "a_b.example", ".", "http:///x"] {
            assert_eq!(site(none), None, "{none}");
        }
        let (named, others) = sites("example.com, example.org;x  example.net,");
        assert_eq!(
            (named, others),
            (vec!["example.com".into(), "example.org".into(), "example.net".into()], vec!["x".into()])
        );
    }
}
