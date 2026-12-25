//! Which site a server belongs to, by its name (pure).

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::LazyLock,
};

/// The id that marks the domains no site is told of, in `services.tab`.
const OTHER: &str = "other";

/// The site a server belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Site {
    /// A well-known service's id, such as `youtube`, or the domain, such as `example.com`. A service's has
    /// no dot, a domain's always has.
    pub(super) id: String,
    /// Which of a service's domains it is; `None` for a server known by its address alone, and for a site
    /// that is a domain itself.
    pub(super) domain: Option<String>,
}

/// The well-known services, by what names them.
struct Services {
    /// Each one's name, by its id.
    names: BTreeMap<&'static str, &'static str>,
    /// The id by a domain, by `google.*`, or by `svt-*.akamaized.net`.
    domains: BTreeMap<&'static str, &'static str>,
    /// The id by an address block: its first address, and how many of its bits count.
    blocks: Vec<(Ipv4Addr, u32, &'static str)>,
}

static SERVICES: LazyLock<Services> = LazyLock::new(|| {
    let mut services = Services { names: BTreeMap::new(), domains: BTreeMap::new(), blocks: Vec::new() };
    for line in rows(include_str!("services.tab")) {
        let mut columns = line.split('\t');
        let (id, name) = (columns.next().unwrap_or_default(), columns.next().unwrap_or_default());
        services.names.insert(id, name);
        for its in columns.flat_map(|its| its.split(' ')) {
            match its.split_once('/').and_then(|(from, bits)| Some((from.parse().ok()?, bits.parse().ok()?))) {
                Some((from, bits)) => services.blocks.push((from, bits, id)),
                None => {
                    services.domains.insert(its, id);
                }
            }
        }
    }
    services
});

static SUFFIXES: LazyLock<BTreeSet<&'static str>> = LazyLock::new(|| rows(include_str!("suffixes.txt")).collect());

/// The lines of a table, past its comments.
fn rows(table: &'static str) -> impl Iterator<Item = &'static str> {
    table.lines().filter(|line| !line.is_empty() && !line.starts_with('#'))
}

/// The site `server` belongs to, a host name in lower case or an IPv4 address; `None` for one that gets no
/// site of its own: an advert's, or a server without a name that is no service's.
pub(super) fn site_of(server: &str) -> Option<Site> {
    if let Ok(address) = server.parse::<Ipv4Addr>() {
        let its = |(from, bits, _): &&(Ipv4Addr, u32, _)| {
            u32::from(address).checked_shr(32 - bits) == u32::from(*from).checked_shr(32 - bits)
        };
        return SERVICES.blocks.iter().find(its).map(|(_, _, id)| Site { id: id.to_string(), domain: None });
    }
    let domain = registrable(server)?;
    let known = suffixes_of(server).find_map(|name| {
        let (label, parent) = name.split_once('.').unwrap_or((name, ""));
        let starts_so = || format!("{}-*.{parent}", label.split('-').next().unwrap_or_default());
        SERVICES.domains.get(name).or_else(|| SERVICES.domains.get(starts_so().as_str()))
    });
    let known = known.or_else(|| {
        // Only one there is, or a country's: a device can make up any number.
        let is_one = |suffix: &str| suffix == "com" || suffix.len() == 2 || SUFFIXES.contains(suffix);
        let (label, _) = domain.split_once('.').filter(|(_, suffix)| is_one(suffix))?;
        SERVICES.domains.get(format!("{label}.*").as_str())
    });
    match known {
        Some(&OTHER) => None,
        Some(id) => Some(Site { id: id.to_string(), domain: Some(domain.to_string()) }),
        None => Some(Site { id: domain.to_string(), domain: None }),
    }
}

/// What a site is called: a service's name, or the domain itself.
pub(super) fn name_of(site: &str) -> &str {
    SERVICES.names.get(site).unwrap_or(&site)
}

/// The domain someone registered that `host` is in: `example.co.uk` for `www.example.co.uk`. `None` for a
/// name that is in none, such as `localhost`.
fn registrable(host: &str) -> Option<&str> {
    let mut before = None;
    for name in suffixes_of(host) {
        if is_suffix(name) {
            return before;
        }
        before = Some(name);
        // The list says of a few names that they are no suffix, though the rest under theirs are.
        if SUFFIXES.contains(format!("!{name}").as_str()) {
            return before;
        }
    }
    None
}

/// Whether anyone can register a name right under `name`, by the Public Suffix List's rules: every
/// top-level domain is one, whatever its name.
fn is_suffix(name: &str) -> bool {
    let Some((_, parent)) = name.split_once('.') else { return true };
    let excepted = || SUFFIXES.contains(format!("!{name}").as_str());
    SUFFIXES.contains(name) || (SUFFIXES.contains(format!("*.{parent}").as_str()) && !excepted())
}

/// `host` and every domain it is in, the longest first.
fn suffixes_of(host: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(Some(host), |name| name.split_once('.').map(|(_, parent)| parent))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(id: &str, domain: &str) -> Option<Site> {
        Some(Site { id: id.into(), domain: Some(domain.into()) })
    }

    fn site(domain: &str) -> Option<Site> {
        Some(Site { id: domain.into(), domain: None })
    }

    #[test]
    fn a_site_is_the_domain_someone_registered_under_a_suffix_of_the_list() {
        for (host, domain) in [
            ("www.example.com", Some("example.com")),
            ("example.com", Some("example.com")),
            ("a.b.example.co.uk", Some("example.co.uk")),
            ("co.uk", None),
            ("shop.example.anything", Some("example.anything")),
            ("www.city.kobe.jp", Some("city.kobe.jp")),
            ("www.example.other.kobe.jp", Some("example.other.kobe.jp")),
            ("localhost", None),
            ("", None),
        ] {
            assert_eq!(registrable(host), domain, "for {host:?}");
        }
        assert_eq!(site_of("www.example.co.uk"), site("example.co.uk"));
        assert_eq!(site_of("localhost"), None);
    }

    #[test]
    fn a_domain_of_a_well_known_service_is_that_services_the_longest_that_fits_first() {
        assert_eq!(site_of("rr3---sn-abc.googlevideo.com"), service("youtube", "googlevideo.com"));
        assert_eq!(site_of("youtubei.googleapis.com"), service("youtube", "googleapis.com"));
        assert_eq!(site_of("fonts.googleapis.com"), service("google", "googleapis.com"));
        for domain in ["google.com", "google.se", "google.co.nz"] {
            assert_eq!(site_of(&format!("www.{domain}")), service("google", domain));
        }
        assert_eq!(site_of("svt-vod-1a.akamaized.net"), service("svt", "akamaized.net"));
        assert_eq!(site_of("other-vod-1a.akamaized.net"), site("akamaized.net"));
        assert_eq!(site_of("www.google.anything"), site("google.anything"));
        assert_eq!(site_of("notyoutube.com"), site("notyoutube.com"));
        assert_eq!(name_of("youtube"), "YouTube");
        assert_eq!(name_of("example.com"), "example.com");
    }

    #[test]
    fn a_server_without_a_name_is_a_services_only_in_its_own_address_blocks() {
        assert_eq!(site_of("128.116.5.3"), Some(Site { id: "roblox".into(), domain: None }));
        assert_eq!(site_of("128.116.128.1"), None);
        assert_eq!(site_of("192.0.2.1"), None);
    }

    #[test]
    fn an_adverts_server_gets_no_site() {
        assert_eq!(site_of("stats.g.doubleclick.net"), None);
        assert_eq!(site_of("adservice.google.com"), None);
    }

    #[test]
    fn the_table_names_each_service_and_each_domain_once() {
        let (mut ids, mut its) = (BTreeSet::new(), BTreeSet::new());
        for line in rows(include_str!("services.tab")) {
            let columns: Vec<&str> = line.split('\t').collect();
            let [id, name, all] = columns[..] else { panic!("{line:?} has three columns") };
            assert!(ids.insert(id) && !id.contains('.'), "{id}");
            assert!(id == OTHER || !name.is_empty(), "{id} has a name");
            for one in all.split(' ') {
                assert!(its.insert(one), "{one} is there twice");
                assert_eq!(one, one.to_ascii_lowercase());
                match one.split_once('/') {
                    Some((from, bits)) => {
                        let (from, bits): (Ipv4Addr, u32) = (from.parse().unwrap(), bits.parse().unwrap());
                        assert_eq!(u32::from(from) << bits, 0, "{one} starts at its first address");
                    }
                    None => assert!(one.ends_with(".*") || registrable(&one.replace('*', "a")).is_some(), "{one}"),
                }
            }
        }
    }
}
