//! The names some access groups are refused, as plugins say them (#383, `docs/design/plugins.md`,
//! "Filters"): the lists a filter names, and what the HAL is handed of it.
//!
//! **The router fetches the lists by itself**, for a plugin only says where they are: every night, or by
//! day once one is [`TOO_OLD`]. A list is read, checked and written again as names alone, one a line and
//! sorted, before it takes the place of the one before, so one that can't be used changes nothing.
//!
//! **They are kept in a folder of their own beside the store, [`DIR`]**, a file for each list. So a router
//! that starts without the internet has them, and an upgrade takes them along; no revision and no
//! configuration file holds them, and a factory reset erases them.

use std::{
    collections::{BTreeMap, HashSet},
    io::{self, BufRead, Write},
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

use jiff::{SignedDuration, Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use wrenway_hal::{NameFilter, NameFilters, NameInstead, and_above, is_a_name};
use wrenway_plugin::{Filter, NameList};
use wrenway_upgrade_file::Sha256;

use crate::{
    releases::{at_night, until_night},
    state::PluginId,
};

/// The folder's name, beside the store.
pub const DIR: &str = "name-lists";

/// The most names the lists of one filter may have together. Unbound takes about 0.6 KiB for each.
pub const MOST_NAMES: usize = 1_000_000;

/// The largest list the core fetches, in bytes.
pub const MOST_BYTES: u64 = 32 * 1024 * 1024;

/// How old a list is once it is fetched again, at night.
const OLD: SignedDuration = SignedDuration::from_hours(20);

/// How old one is once it is fetched whatever the hour, as on a router that is off at night.
const TOO_OLD: SignedDuration = SignedDuration::from_hours(3 * 24);

/// Which list it is, whatever plugin names it: the SHA-256 of its first address, and its file's name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ListId(String);

impl ListId {
    pub fn of(list: &NameList) -> ListId {
        let mut sha256 = Sha256::default();
        sha256.update(list.urls.first().map_or("", String::as_str).as_bytes());
        ListId(sha256.finish())
    }
}

/// What is known of a list the router has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub names: usize,
    /// When it was fetched, by the clock then.
    pub fetched: Timestamp,
}

impl Kept {
    /// The first line of its file.
    fn heading(&self) -> String {
        format!("# {} names, fetched {}", self.names, self.fetched)
    }

    fn read(heading: &str) -> Option<Kept> {
        let (names, fetched) = heading.trim_end().strip_prefix("# ")?.split_once(" names, fetched ")?;
        Some(Kept { names: names.parse().ok()?, fetched: fetched.parse().ok()? })
    }

    /// How long from `now`, the time at home, until it is fetched again: none once it is due.
    pub fn due_in(&self, now: &Zoned) -> std::time::Duration {
        let age = now.timestamp().duration_since(self.fetched);
        // One of a later time was fetched while the clock was wrong.
        if age.is_negative() || age >= TOO_OLD || (age >= OLD && at_night(now)) {
            return std::time::Duration::ZERO;
        }
        let left = |until: SignedDuration| (until - age).max(SignedDuration::ZERO).unsigned_abs();
        let night = left(OLD) + if age >= OLD { until_night(now) } else { std::time::Duration::ZERO };
        night.min(left(TOO_OLD))
    }
}

/// What the router keeps of a plugin's filter.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct KeptFilter {
    /// What the plugin last said.
    #[serde(flatten)]
    pub said: Filter,
    /// The lists it named before and doesn't now, as after its update: they hold until all of those it names
    /// have come.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<NameList>,
}

impl KeptFilter {
    /// What is kept in place of `was` once the plugin says `said`, on a router that has the lists `have`.
    pub fn after(was: Option<&KeptFilter>, said: &Filter, have: &BTreeMap<ListId, Kept>) -> KeptFilter {
        let named = |list: &NameList| said.lists.iter().any(|now| ListId::of(now) == ListId::of(list));
        let before = was.into_iter().flat_map(|was| was.holding(have)).filter(|list| !named(list));
        KeptFilter { before: before.cloned().collect(), said: said.clone() }
    }

    /// The lists that hold now, of those the router has, `have`.
    pub fn holding(&self, have: &BTreeMap<ListId, Kept>) -> Vec<&NameList> {
        let here = |list: &&NameList| have.contains_key(&ListId::of(list));
        let whole = self.said.lists.iter().all(|list| here(&list));
        let before = self.before.iter().filter(|_| !whole);
        self.said.lists.iter().chain(before).filter(here).collect()
    }
}

/// What one plugin has refused, and of which lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub filter: Filter,
    pub groups: Vec<String>,
    pub lists: Vec<(ListId, Kept)>,
}

impl Made {
    /// Of what is `kept` of its filter, for the access groups `groups`, on a router that has the lists `have`.
    pub fn of(kept: &KeptFilter, groups: Vec<String>, have: &BTreeMap<ListId, Kept>) -> Made {
        let holding = kept.holding(have).into_iter().map(ListId::of);
        let lists = holding.filter_map(|id| Some((id.clone(), *have.get(&id)?))).collect();
        Made { filter: kept.said.clone(), groups, lists }
    }

    /// Whether it is the same as `other`, but for how new the lists are.
    pub fn is_as(&self, other: &Made) -> bool {
        let ids = |made: &Made| made.lists.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        (&self.filter, &self.groups, ids(self)) == (&other.filter, &other.groups, ids(other))
    }
}

/// What the HAL is handed for the filters of all plugins, and what each is made of.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AllMade {
    pub of: BTreeMap<PluginId, Made>,
    pub filters: NameFilters,
}

impl AllMade {
    /// Whether it is the same as `other`, but for how new the lists are.
    pub fn is_as(&self, other: &AllMade) -> bool {
        self.of.len() == other.of.len()
            && self.of.iter().all(|(id, made)| other.of.get(id).is_some_and(|other| made.is_as(other)))
    }
}

/// The folder the lists are kept in.
#[derive(Debug, Clone)]
pub struct Folder(PathBuf);

impl Folder {
    /// The one at `path`, which need not be there yet.
    pub fn at(path: &Path) -> Folder {
        Folder(path.into())
    }

    /// Every list there. One that can't be read isn't there: it is fetched again.
    pub fn all(&self) -> BTreeMap<ListId, Kept> {
        let entries = std::fs::read_dir(&self.0).into_iter().flatten().flatten();
        let kept = |path: PathBuf| {
            let id = ListId(path.file_name()?.to_str()?.to_owned());
            let mut heading = String::new();
            io::BufReader::new(std::fs::File::open(&path).ok()?).read_line(&mut heading).ok()?;
            Some((id, Kept::read(&heading)?))
        };
        entries.filter_map(|entry| kept(entry.path())).collect()
    }

    /// The names of the list `id`, one a line, sorted.
    pub fn names(&self, id: &ListId) -> io::Result<String> {
        let text = std::fs::read_to_string(self.0.join(&id.0))?;
        Ok(text.split_once('\n').map(|(_, names)| names.to_owned()).unwrap_or_default())
    }

    /// Keeps `names` as the list `id`, on the disk before it returns, in place of the one before.
    pub fn keep(&self, id: &ListId, kept: &Kept, names: &str) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        let new = self.0.join(format!("{}.new", id.0));
        let mut file = std::fs::File::create(&new)?;
        writeln!(file, "{}", kept.heading())?;
        file.write_all(names.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&new, self.0.join(&id.0))
    }

    /// Deletes every file but those of `used`.
    pub fn sweep(&self, used: &[ListId]) {
        for entry in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            if !used.iter().any(|id| entry.file_name().to_str() == Some(&id.0)) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// The names in `bytes`, a list as it came: one a line, sorted, each once, and how many. Refused when
/// there are none, or more than `most`, or when it isn't a list of names but a page, say.
pub fn names_in(bytes: &[u8], most: usize) -> Result<(String, usize), String> {
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let lines = text.lines().map(|line| line.split('#').next().unwrap_or_default().trim());
    let mut others = 0;
    let mut names: Vec<&str> = Vec::new();
    for line in lines.filter(|line| !line.is_empty()) {
        let name = line.strip_prefix("*.").unwrap_or(line).trim_end_matches('.');
        match is_a_name(name) {
            true => names.push(name),
            false => others += 1,
        }
    }
    names.sort();
    names.dedup();
    if names.is_empty() || others > names.len() {
        return Err("it isn't a list of names".into());
    }
    if names.len() > most {
        return Err(format!("it has {} names, and there may be {most}", names.len()));
    }
    Ok((lines_of(&names), names.len()))
}

fn lines_of(names: &[&str]) -> String {
    let mut text = String::with_capacity(names.iter().map(|name| name.len() + 1).sum());
    for name in names {
        text.push_str(name);
        text.push('\n');
    }
    text
}

/// What the HAL is handed of `filter` for the access groups `groups`, with the names of its `lists`. A
/// name on a list is left out when it is one the filter allows, or under one, for what is allowed is so
/// with all under it; the names the filter itself refuses stay. Whatever isn't what it should be is left
/// out.
pub fn handed(filter: &Filter, groups: Vec<String>, lists: &[String]) -> NameFilter {
    let names = |from: &[String]| -> Vec<String> {
        let clean = from.iter().map(|name| name.trim().trim_end_matches('.').to_ascii_lowercase());
        clean.filter(|name| is_a_name(name)).collect()
    };
    let (allowed, own) = (names(&filter.allowed), names(&filter.refused));
    let above: HashSet<&str> = allowed.iter().map(String::as_str).collect();
    let listed = lists.iter().flat_map(|list| list.lines());
    let mut refused: Vec<&str> =
        listed.filter(|name| above.is_empty() || !and_above(name).any(|name| above.contains(name))).collect();
    refused.extend(own.iter().map(String::as_str));
    // The lists are sorted already, which this sort is quick about.
    refused.sort();
    refused.dedup();
    let instead = filter.instead.iter().filter_map(|instead| {
        let by = names(std::slice::from_ref(&instead.by)).pop()?;
        Some(NameInstead { names: names(&instead.names), by })
    });
    let public = |text: &&String| text.parse().is_ok_and(is_public);
    NameFilter {
        groups,
        refused: lines_of(&refused).trim_end().to_owned(),
        instead: instead.collect(),
        unreachable: filter.unreachable.iter().filter(public).cloned().collect(),
        allowed,
    }
}

/// Whether `address` is one on the internet, and none a home may have for itself.
fn is_public(address: Ipv4Addr) -> bool {
    let [a, b, ..] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_broadcast()
        || a == 0
        || a >= 240
        // Shared by a provider and its customers.
        || (a == 100 && (64..128).contains(&b)))
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{NameAnswer, NameFilters};
    use wrenway_plugin::Instead;

    use super::*;

    fn texts(texts: &[&str]) -> Vec<String> {
        texts.iter().map(ToString::to_string).collect()
    }

    fn list(url: &str) -> NameList {
        NameList { urls: vec![url.into()] }
    }

    #[test]
    fn a_list_is_read_as_the_names_in_it_sorted_and_each_once() {
        let came = "# Title: A list\n\n*.b.example.com\r\nA.example.com.\nb.example.com # why\nnot a name\n";
        assert_eq!(names_in(came.as_bytes(), 2), Ok(("a.example.com\nb.example.com\n".into(), 2)));
        assert_eq!(names_in(came.as_bytes(), 1), Err("it has 2 names, and there may be 1".into()));
        for none in ["", "# nothing\n", "<html>\n<p>Not found: example.com\n</html>", "a.example.com\n<p>\n</p>\n"] {
            assert_eq!(names_in(none.as_bytes(), 9), Err("it isn't a list of names".into()), "{none:?}");
        }
    }

    #[test]
    fn a_list_is_kept_and_read_again_until_no_filter_names_it() {
        let folder = tempfile::tempdir().unwrap();
        let lists = Folder::at(&folder.path().join(DIR));
        assert_eq!(lists.all(), BTreeMap::new(), "no folder yet");
        let (one, two) =
            (ListId::of(&list("https://example.com/one.txt")), ListId::of(&list("https://example.com/two.txt")));
        let kept = Kept { names: 2, fetched: "2030-01-01T03:00:00Z".parse().unwrap() };

        lists.keep(&one, &kept, "a.example.com\nb.example.com\n").unwrap();
        lists.keep(&two, &kept, "c.example.com\n").unwrap();
        std::fs::write(folder.path().join(DIR).join("damaged"), "a.example.com\n").unwrap();

        assert_eq!(lists.all(), BTreeMap::from([(one.clone(), kept), (two.clone(), kept)]));
        assert_eq!(lists.names(&one).unwrap(), "a.example.com\nb.example.com\n");
        lists.sweep(std::slice::from_ref(&two));
        assert_eq!(lists.all().into_keys().collect::<Vec<_>>(), [two]);
        assert!(lists.names(&one).is_err());
    }

    #[test]
    fn a_list_is_fetched_again_at_night_and_by_day_once_it_is_days_old() {
        let kept = Kept { names: 1, fetched: "2030-01-01T03:30:00Z".parse().unwrap() };
        let due_in = |now: &str| {
            let now = now.parse::<Timestamp>().unwrap().to_zoned(jiff::tz::TimeZone::UTC);
            kept.due_in(&now).as_secs() / 3600
        };
        assert_eq!(due_in("2030-01-01T04:30:00Z"), 19, "looked at again once it is old");
        assert!(due_in("2030-01-01T23:35:00Z") <= 4, "then the night is waited for");
        assert_eq!(due_in("2030-01-02T03:35:00Z"), 0);
        assert!(due_in("2030-01-02T12:00:00Z") > 0, "a night was missed");
        assert_eq!(due_in("2030-01-04T12:00:00Z"), 0, "too old");
        assert_eq!(due_in("2029-12-31T12:00:00Z"), 0, "the clock was wrong when it came");
    }

    #[test]
    fn what_is_allowed_is_so_with_all_under_it_and_what_an_owner_refuses_stays() {
        let filter = Filter {
            refused: texts(&["Ads.example.net.", "own.example", "no name"]),
            allowed: texts(&["example.net"]),
            instead: vec![Instead { names: texts(&["www.example.org", "x"]), by: "safe.example.org".into() }],
            unreachable: texts(&["192.0.2.1", "192.168.1.1", "10.0.0.1", "example.com"]),
            ..Filter::default()
        };
        let lists = texts(&["a.example.com\nwww.example.net\n", "a.example.com\nb.example.com\nexample.net\n"]);

        let handed = handed(&filter, vec!["kids".into()], &lists);

        assert_eq!(handed.refused, "a.example.com\nads.example.net\nb.example.com\nown.example");
        assert_eq!(handed.unreachable, ["192.0.2.1"], "nothing at home");
        let filters = NameFilters { filters: vec![handed] };
        for (name, answer) in [
            ("a.example.com", NameAnswer::Refused),
            ("www.example.net", NameAnswer::AsEver),
            ("ads.example.net", NameAnswer::Refused),
            ("www.example.org", NameAnswer::Instead("safe.example.org".into())),
        ] {
            assert_eq!(filters.answer("kids", name), answer, "{name}");
        }
    }
}
