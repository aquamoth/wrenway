//! The project's releases of Wrenway: which there are, which one a router takes, and its upgrade file
//! fetched (`docs/design/upgrades.md`).
//!
//! **The list isn't signed**, so it is trusted for nothing: a release's upgrade file is, and it must be
//! the version the list said, for this very router. The list may hide a newer version, but never bring
//! an older one: the HAL takes none.

use std::{
    cmp::Ordering,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use wrenway_upgrade_file::{Trust, box_name, compare, file_name_for, version_in};

pub use crate::fetching::Trouble;
use crate::{
    fetching::{Place, failed},
    state::{Ring, TimeOfDay},
};

/// The project's repository, as GitHub's API serves it.
pub const DEFAULT_SOURCE: &str = "https://api.github.com/repos/aquamoth/wrenway/";

/// The list there: the newest releases, as many as it gives at once. The project keeps far fewer.
const LIST: &str = "releases?per_page=100";

/// The list in a folder on this computer, in the same form.
pub const LIST_FILE: &str = "releases.json";

/// The largest list the core reads.
const MOST_LIST: u64 = 8 * 1024 * 1024;

/// The largest upgrade file the core fetches.
const MOST_FILE: u64 = 2 * 1024 * 1024 * 1024;

/// How much of the disk stays free beside an upgrade file.
pub(crate) const SPARE: u64 = 64 * 1024 * 1024;

/// How long a stable release is out before a router takes it by itself: one found to be bad is withdrawn
/// meanwhile. The other rings are for finding out, so they wait for nothing.
pub(crate) const STABLE_WAITS: jiff::SignedDuration = jiff::SignedDuration::from_hours(3 * 24);

/// How long after the time of day the owner chose the router goes on beginning updates by itself.
const UPDATES_FOR: jiff::SignedDuration = jiff::SignedDuration::from_hours(2);

/// How fast it all goes. Tests have it go faster.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// A download that brings no more than a trickle for this long is given up.
    pub stalled: Duration,
    /// How long the list last fetched does, when it is asked for again.
    pub fresh: Duration,
    /// How often the router looks, at night, whether it can update itself now.
    pub look_every: Duration,
    /// How long after a failure at night it is tried again: twice as long each time, up to the second.
    pub again: (Duration, Duration),
}

impl Timing {
    pub const REAL: Timing = Timing {
        stalled: Duration::from_secs(60),
        fresh: Duration::from_secs(60),
        look_every: Duration::from_secs(60),
        again: (Duration::from_secs(5 * 60), Duration::from_secs(40 * 60)),
    };
}

/// Where the releases come from, and whose signature is trusted.
pub struct Source {
    from: Place,
    trust: Trust,
}

/// A release of one ring. Its files are of the build it was published with and of its rebuilds: the same
/// Wrenway on packages with their security fixes, `0.2.0.1` after `0.2.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub ring: Ring,
    pub published_at: jiff::Timestamp,
    pub files: Vec<File>,
}

/// One of its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub size: u64,
    /// Its https:// address.
    pub address: String,
    /// Its SHA-256, when the list says it.
    pub sha256: Option<String>,
}

/// The newest version of a ring for one router.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newest {
    pub version: String,
    /// The release it is a build of: its own version, but for a rebuild's.
    pub release: String,
    /// When that release was.
    pub published_at: jiff::Timestamp,
    pub file: File,
}

/// A release as GitHub's API lists it.
#[derive(Deserialize)]
struct Listed {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    published_at: Option<jiff::Timestamp>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    #[serde(default)]
    browser_download_url: String,
    /// `sha256:` and the hash.
    #[serde(default)]
    digest: Option<String>,
}

impl Source {
    /// The source `text` names: the https:// address of a repository as GitHub's API serves it, or the
    /// absolute path of a folder on this computer ([`Place::named`]). `trust` is whose signatures are
    /// taken; of a folder the keys beside its files are too ([`Place::trust`]).
    pub fn named(text: &str, trust: Trust) -> Result<Source, String> {
        Ok(Source { from: Place::named(text)?, trust })
    }

    /// The repository at `base`, whose server shows a certificate one of `roots` stands for.
    pub fn web(base: &str, roots: rustls::RootCertStore, trust: Trust) -> Result<Source, String> {
        Ok(Source { from: Place::web(base, roots)?, trust })
    }

    /// The releases there are now.
    pub async fn list(&self, stalled: Duration) -> Result<Vec<Release>, Trouble> {
        let name = if self.from.is_web() { LIST } else { LIST_FILE };
        let bytes = self.from.bytes(name, MOST_LIST, stalled).await?;
        read(&bytes).map_err(|e| Trouble::Refused(format!("the list of releases: {e}")))
    }

    /// Fetches the file of `newest`, for a router called `takes` in its upgrade files' names, into the
    /// folder `cache`, checks whose it is, and answers where it is. `progress` hears how much of it is
    /// here, in percent. One that isn't whole and signed is deleted again.
    pub async fn file(
        &self,
        newest: &Newest,
        takes: &str,
        cache: &Path,
        stalled: Duration,
        progress: impl FnMut(u32),
    ) -> Result<PathBuf, Trouble> {
        let to = cache.join(file_name_for(&newest.version, takes));
        let fetched = self.whole(newest, takes, cache, &to, stalled, progress).await;
        if fetched.is_err() {
            let _ = tokio::fs::remove_file(&to).await;
        }
        fetched.map(|()| to)
    }

    async fn whole(
        &self,
        newest: &Newest,
        takes: &str,
        cache: &Path,
        to: &Path,
        stalled: Duration,
        progress: impl FnMut(u32),
    ) -> Result<(), Trouble> {
        let file = &newest.file;
        if file.size > MOST_FILE {
            return Err(Trouble::Refused(format!("{}: it is too large", file.name)));
        }
        if free(cache).is_some_and(|free| free < file.size + SPARE) {
            return Err(Trouble::Failed(format!("{}: there isn't enough room on the router's disk", file.name)));
        }
        let from = if self.from.is_web() { &file.address } else { &file.name };
        let sha256 = self.from.file(from, file.size, to, stalled, progress).await?;
        if file.sha256.as_ref().is_some_and(|listed| *listed != sha256) {
            return Err(Trouble::Refused(format!("{}: it isn't the file the list names", file.name)));
        }
        let (at, trust) = (to.to_owned(), self.from.trust(&self.trust));
        let opened = tokio::task::spawn_blocking(move || {
            let file = std::fs::File::open(&at).map_err(|e| failed(&at, &e))?;
            let refused = |why: &str| Trouble::Refused(format!("{}: it {why}", at.display()));
            wrenway_upgrade_file::open(std::io::BufReader::new(file), &trust)
                .map(|opened| opened.manifest)
                .map_err(|e| refused(e.text()))
        });
        let manifest = opened.await.unwrap_or_else(|e| Err(Trouble::Failed(e.to_string())))?;
        let holds = (manifest.version.as_str(), box_name(&manifest.platform, &manifest.profile));
        if holds != (newest.version.as_str(), takes.to_owned()) {
            return Err(Trouble::Refused(format!("{}: it holds {} for {}", file.name, holds.0, holds.1)));
        }
        Ok(())
    }
}

/// How much room there is in `folder`, when that can be told.
pub(crate) fn free(folder: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let disk = rustix::fs::statvfs(folder).ok()?;
        Some(disk.f_bavail.saturating_mul(disk.f_frsize))
    }
    #[cfg(not(unix))]
    {
        let _ = folder;
        None
    }
}

/// The releases in `list`, as GitHub's API gives it: those of a ring, and out.
fn read(list: &[u8]) -> Result<Vec<Release>, serde_json::Error> {
    let listed: Vec<Listed> = serde_json::from_slice(list)?;
    let release = |listed: Listed| {
        let version = listed.tag_name.strip_prefix('v')?.to_owned();
        let files = listed.assets.into_iter().map(|asset| File {
            name: asset.name,
            size: asset.size,
            address: asset.browser_download_url,
            sha256: asset.digest.and_then(|digest| digest.strip_prefix("sha256:").map(str::to_owned)),
        });
        Some(Release {
            ring: Ring::of(&version)?,
            version,
            published_at: listed.published_at.filter(|_| !listed.draft)?,
            files: files.collect(),
        })
    };
    Ok(listed.into_iter().filter_map(release).collect())
}

/// The newest version of `ring` among `releases` that has a file for a router called `takes` in its upgrade
/// files' names.
pub fn newest(releases: &[Release], ring: Ring, takes: &str) -> Option<Newest> {
    if takes.is_empty() {
        return None;
    }
    let builds = releases.iter().filter(|release| release.ring == ring).flat_map(|release| {
        release.files.iter().filter_map(|file| {
            let version = version_in(&file.name, takes).filter(|version| is_build_of(version, &release.version))?;
            Some(Newest {
                version: version.to_owned(),
                release: release.version.clone(),
                published_at: release.published_at,
                file: file.clone(),
            })
        })
    });
    builds.max_by(|a, b| compare(&a.version, &b.version))
}

/// Whether `version` is a build of `release`: the one it was published with, or a rebuild, which has a
/// number more.
fn is_build_of(version: &str, release: &str) -> bool {
    let rebuild = |rest: &str| rest.strip_prefix('.').is_some_and(|n| n.parse::<u64>().is_ok());
    version.strip_prefix(release).is_some_and(|rest| rest.is_empty() || rebuild(rest))
}

/// Whether a router that runs `running` takes `newest`, of `ring`, by itself at `now`: it is newer, its
/// release has been out long enough, and the router didn't fall back from it (`withheld`). One that fell
/// back from a release altogether, and so runs another, takes none of its rebuilds either: they hold the
/// same Wrenway.
pub fn takes_by_itself(newest: &Newest, ring: Ring, running: &str, withheld: &[String], now: jiff::Timestamp) -> bool {
    let out = ring != Ring::Stable || now.duration_since(newest.published_at) >= STABLE_WAITS;
    let runs_it = is_build_of(running, &newest.release);
    let fell_back = |version: &String| *version == newest.version || !runs_it && is_build_of(version, &newest.release);
    out && compare(&newest.version, running) == Ordering::Greater && !withheld.iter().any(fell_back)
}

/// When the two hours from `time` that `now`, the time at home, is in began: today, or yesterday when they
/// go past midnight. `None` outside them.
pub fn began(now: &jiff::Zoned, time: TimeOfDay) -> Option<jiff::Zoned> {
    let days = [Some(now.date()), now.date().yesterday().ok()];
    days.into_iter().flatten().filter_map(|day| begins(now, day, time)).find(|began| {
        let since = now.duration_since(began);
        !since.is_negative() && since < UPDATES_FOR
    })
}

/// How long it is from `now`, the time at home, until `time` comes next; nothing in the two hours from it.
pub fn until(now: &jiff::Zoned, time: TimeOfDay) -> Duration {
    if began(now, time).is_some() {
        return Duration::ZERO;
    }
    let today = begins(now, now.date(), time).filter(|at| at > now);
    let next = today.or_else(|| begins(now, now.date().tomorrow().ok()?, time));
    // A day whose time can't be told is looked at again in an hour.
    next.and_then(|at| Duration::try_from(at.duration_since(now)).ok()).unwrap_or(Duration::from_secs(3600))
}

/// `time` on `day`, by the clocks at home; one they skip as they go forward is as much later.
fn begins(now: &jiff::Zoned, day: jiff::civil::Date, time: TimeOfDay) -> Option<jiff::Zoned> {
    time.on(day).to_zoned(now.time_zone().clone()).ok()
}

/// Whether it is night at `now`, the time at home: when what the owner chose no time for is done.
pub fn at_night(now: &jiff::Zoned) -> bool {
    began(now, TimeOfDay::NIGHT).is_some()
}

/// How long it is from `now`, the time at home, until the night begins; nothing while it is night.
pub fn until_night(now: &jiff::Zoned) -> Duration {
    until(now, TimeOfDay::NIGHT)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn listed(tag: &str, published_at: &str, names: &[&str]) -> serde_json::Value {
        let assets: Vec<_> = names
            .iter()
            .map(|name| {
                json!({ "name": name, "size": 7, "browser_download_url": format!("https://example.com/{name}"),
                        "digest": "sha256:ab" })
            })
            .collect();
        json!({ "tag_name": tag, "draft": false, "published_at": published_at, "assets": assets, "body": "…" })
    }

    fn releases() -> Vec<Release> {
        let list = json!([
            listed("v0.2.9-canary", "2030-01-07T10:00:00Z", &["wrenway-0.2.9-canary-rpi5.img.zst"]),
            listed("v0.2.8-nightly.20300106", "2030-01-06T01:00:00Z", &["wrenway-0.2.8-nightly.20300106-rpi5.img.zst"]),
            listed("v0.2.8-nightly.20300105", "2030-01-05T01:00:00Z", &["wrenway-0.2.8-nightly.20300105-rpi5.img.zst"]),
            listed("v0.10.0", "2030-01-04T10:00:00Z", &["wrenway-0.10.0-x86-64.img.zst", "SHA256SUMS"]),
            listed("v0.9.0", "2030-01-01T10:00:00Z", &["wrenway-0.9.0-x86-64.img.zst", "wrenway-0.9.0-rpi5.img.zst"]),
            listed("v0.11.0-rc", "2030-01-05T10:00:00Z", &["wrenway-0.11.0-rc-rpi5.img.zst"]),
            listed("plugins", "2030-01-05T10:00:00Z", &["index.tar"]),
            json!({ "tag_name": "v1.0.0", "draft": true, "published_at": null, "assets": [] }),
        ]);
        read(list.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn a_router_is_offered_the_newest_of_its_ring_with_a_file_for_it() {
        let releases = releases();
        let version = |ring, takes| newest(&releases, ring, takes).map(|newest| newest.version);

        assert_eq!(version(Ring::Stable, "x86-64").as_deref(), Some("0.10.0"));
        assert_eq!(version(Ring::Stable, "rpi5").as_deref(), Some("0.9.0"), "0.10.0 has none for it");
        assert_eq!(version(Ring::Nightly, "rpi5").as_deref(), Some("0.2.8-nightly.20300106"));
        assert_eq!(version(Ring::Canary, "rpi5").as_deref(), Some("0.2.9-canary"));
        assert_eq!(version(Ring::Canary, "x86-64"), None);
        assert_eq!(version(Ring::Stable, "rpi5-debug"), None, "a debug image is of no release");
        assert_eq!(version(Ring::Stable, ""), None);
        let file = newest(&releases, Ring::Stable, "rpi5").unwrap().file;
        assert_eq!(file.address, "https://example.com/wrenway-0.9.0-rpi5.img.zst");
        assert_eq!((file.size, file.sha256.as_deref()), (7, Some("ab")));
    }

    #[test]
    fn what_isnt_a_list_is_refused() {
        assert!(read(b"{\"message\":\"API rate limit exceeded\"}").is_err());
        assert_eq!(read(b"[]").unwrap(), []);
    }

    #[test]
    fn a_router_takes_a_newer_version_by_itself_but_for_one_withheld_or_just_out() {
        let releases = releases();
        let stable = newest(&releases, Ring::Stable, "x86-64").unwrap();
        let takes = |running, withheld: &[&str], now: &str| {
            let withheld: Vec<String> = withheld.iter().map(|v| v.to_string()).collect();
            takes_by_itself(&stable, Ring::Stable, running, &withheld, now.parse().unwrap())
        };

        assert!(!takes("0.9.0", &[], "2030-01-07T09:59:59Z"), "it is out for less than three days");
        assert!(takes("0.9.0", &[], "2030-01-07T10:00:00Z"));
        assert!(!takes("0.10.0", &[], "2030-02-01T00:00:00Z"), "it runs");
        assert!(!takes("0.10.1-canary", &[], "2030-02-01T00:00:00Z"), "it is older");
        assert!(!takes("0.9.0", &["0.10.0"], "2030-02-01T00:00:00Z"), "the router fell back from it");
        assert!(takes("0.9.0", &["0.9.5"], "2030-02-01T00:00:00Z"));

        let canary = newest(&releases, Ring::Canary, "rpi5").unwrap();
        assert!(takes_by_itself(&canary, Ring::Canary, "0.2.8-canary", &[], canary.published_at));
    }

    #[test]
    fn a_rebuild_is_a_newer_version_of_the_release_it_is_a_file_of() {
        let files = |versions: &[&str]| -> Vec<String> { versions.iter().map(|v| file_name_for(v, "rpi5")).collect() };
        let release = |version: &str, builds: &[&str]| {
            let names = files(builds);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            listed(&format!("v{version}"), "2030-01-04T10:00:00Z", &names)
        };
        let list = json!([
            release("0.2.0", &["0.2.0", "0.2.0.1", "0.2.0.10", "0.2.0.9", "0.3.0", "0.2.0.x", "0.2.01"]),
            release("0.1.0", &["0.1.0", "0.1.0.11"]),
            release("0.2.7-nightly.20300106", &["0.2.7-nightly.20300106", "0.2.7-nightly.20300106.1"]),
            release("0.2.8-canary", &["0.2.8-canary", "0.2.8-canary.2"]),
        ]);
        let releases = read(list.to_string().as_bytes()).unwrap();
        let newest = |ring| newest(&releases, ring, "rpi5").unwrap();

        let stable = newest(Ring::Stable);
        assert_eq!((stable.version.as_str(), stable.release.as_str()), ("0.2.0.10", "0.2.0"));
        assert_eq!(stable.file.name, "wrenway-0.2.0.10-rpi5.img.zst");
        assert_eq!(newest(Ring::Nightly).version, "0.2.7-nightly.20300106.1");
        assert_eq!(newest(Ring::Canary).version, "0.2.8-canary.2");

        let takes = |running, withheld: &[&str], now: &str| {
            let withheld: Vec<String> = withheld.iter().map(|v| v.to_string()).collect();
            takes_by_itself(&stable, Ring::Stable, running, &withheld, now.parse().unwrap())
        };
        let now = "2030-01-07T10:00:00Z";
        assert!(takes("0.2.0", &[], now), "the release was three days ago, whenever the rebuild was");
        assert!(!takes("0.2.0.9", &[], "2030-01-07T09:59:59Z"));
        assert!(!takes("0.1.0", &["0.2.0"], now), "the router fell back from the release");
        assert!(!takes("0.1.0", &["0.2.0.9"], now), "from a rebuild of it");
        assert!(takes("0.2.0", &["0.2.0.9"], now), "it runs the release: the next rebuild may do");
        assert!(!takes("0.2.0", &["0.2.0.10"], now), "but not the one it fell back from");
    }

    #[tokio::test]
    async fn a_release_is_fetched_from_the_web_whole_or_not_at_all() {
        use wrenway_fakes::releases::Published;

        use crate::fetching::served::{Answer, serve};

        let folder = tempfile::tempdir().unwrap();
        let published = Published::in_folder(&folder.path().join("published")).unwrap();
        published.publishes("1.2.0", "2030-01-07T10:00:00Z").unwrap();
        let cache = folder.path().join("cache");
        std::fs::create_dir(&cache).unwrap();
        let takes = Published::takes();
        let name = file_name_for("1.2.0", &takes);
        let bytes = std::fs::read(published.folder().join(&name)).unwrap();
        let sha256 = {
            let mut sha256 = wrenway_upgrade_file::Sha256::default();
            sha256.update(&bytes);
            sha256.finish()
        };
        // A list, and what its server answers for the file: GitHub sends it on to another address.
        let fetched = async |digest: &str, answer: Answer| {
            let (size, digest, name) = (bytes.len(), digest.to_owned(), name.clone());
            let (base, roots) = serve(move |base| {
                let list = json!([{
                    "tag_name": "v1.2.0",
                    "published_at": "2030-01-07T10:00:00Z",
                    "assets": [{ "name": name, "size": size, "digest": format!("sha256:{digest}"),
                                 "browser_download_url": format!("{base}download") }],
                }]);
                [
                    (LIST.to_owned(), Answer::File(list.to_string().into_bytes())),
                    ("download".to_owned(), Answer::To(format!("{base}there"))),
                    ("there".to_owned(), answer.clone()),
                ]
                .into()
            })
            .await;
            let stalled = Duration::from_millis(300);
            let source = Source::web(&base, roots, published.trust()).unwrap();
            let newest = newest(&source.list(stalled).await.unwrap(), Ring::Stable, &takes).unwrap();
            source.file(&newest, &takes, &cache, stalled, |_| ()).await
        };
        let empty = || std::fs::read_dir(&cache).unwrap().next().is_none();

        let file = fetched(&sha256, Answer::File(bytes.clone())).await.unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        std::fs::remove_file(file).unwrap();

        let broken_off = fetched(&sha256, Answer::Stalls(bytes.clone(), bytes.len() / 2)).await;
        assert!(matches!(broken_off, Err(Trouble::Unreachable(_))), "{broken_off:?}");
        assert!(empty(), "nothing of it is left");
        let another = fetched("ab", Answer::File(bytes.clone())).await;
        assert!(matches!(another, Err(Trouble::Refused(_))), "{another:?}");
        assert!(empty());
    }

    #[test]
    fn night_is_from_three_until_five_at_home() {
        let at = |text: &str| text.parse::<jiff::Zoned>().unwrap();

        assert!(at_night(&at("2030-01-07T03:00:00-05:00[America/New_York]")));
        assert!(at_night(&at("2030-01-07T04:59:59-05:00[America/New_York]")));
        assert!(!at_night(&at("2030-01-07T05:00:00-05:00[America/New_York]")));
        assert_eq!(until_night(&at("2030-01-07T04:00:00-05:00[America/New_York]")), Duration::ZERO);
        assert_eq!(until_night(&at("2030-01-07T01:00:00-05:00[America/New_York]")), Duration::from_secs(2 * 3600));
        assert_eq!(until_night(&at("2030-01-07T05:00:00-05:00[America/New_York]")), Duration::from_secs(22 * 3600));
        // The night the clocks go forward is an hour shorter.
        assert_eq!(until_night(&at("2030-03-09T05:00:00-05:00[America/New_York]")), Duration::from_secs(21 * 3600));
    }

    #[test]
    fn updates_begin_from_the_time_the_owner_chose_for_two_hours() {
        let at = |text: &str| text.parse::<jiff::Zoned>().unwrap();
        let time = |hour, minute| TimeOfDay::new(hour, minute).unwrap();
        let hours = |hours: u64| Duration::from_secs(hours * 3600);

        // Past midnight, it is still the evening's.
        let late = time(23, 30);
        let evening = at("2030-01-07T23:30:00+01:00[Europe/Paris]");
        assert_eq!(began(&at("2030-01-07T23:29:59+01:00[Europe/Paris]"), late), None);
        assert_eq!(began(&evening, late), Some(evening.clone()));
        assert_eq!(began(&at("2030-01-08T01:29:59+01:00[Europe/Paris]"), late), Some(evening));
        assert_eq!(began(&at("2030-01-08T01:30:00+01:00[Europe/Paris]"), late), None);
        assert_eq!(until(&at("2030-01-08T01:30:00+01:00[Europe/Paris]"), late), hours(22));
        assert_eq!(until(&at("2030-01-07T21:30:00+01:00[Europe/Paris]"), late), hours(2));

        // 02:30 is skipped as the clocks go forward, so it is an hour later that day.
        let skipped = time(2, 30);
        assert_eq!(until(&at("2030-03-31T01:30:00+01:00[Europe/Paris]"), skipped), hours(1));
        let forward = at("2030-03-31T03:30:00+02:00[Europe/Paris]");
        assert_eq!(began(&at("2030-03-31T05:29:00+02:00[Europe/Paris]"), skipped), Some(forward));
        // It comes twice as they go back: the first counts.
        assert_eq!(until(&at("2030-10-27T01:30:00+02:00[Europe/Paris]"), skipped), hours(1));
        let first = at("2030-10-27T02:30:00+02:00[Europe/Paris]");
        assert_eq!(began(&at("2030-10-27T02:30:00+01:00[Europe/Paris]"), skipped), Some(first));
        assert_eq!(began(&at("2030-10-27T03:30:00+01:00[Europe/Paris]"), skipped), None);
    }
}
