//! The version a build is made as, from the repository's tags (`docs/development/release.md`,
//! "Versions"), as an earlier private project counts them:
//!
//! - **The maintainer chooses major and minor** by tagging a commit on `main` `vX.Y` (or
//!   `vX.Y-rcN` for a release candidate). The patch is the number of commits on the first-parent
//!   line since the oldest tag of the highest minor in the commit's history, so every commit on
//!   `main` has its own patch, and a new minor starts at 0.
//! - **A ring's build** adds its word: `0.1.7-canary`, `0.1.7-nightly.20270110`, `0.1.7-rc`, and
//!   the release, `0.1.7`. The tags the pipeline makes for them (`v0.1.7-canary`, …) never count
//!   as the maintainer's; a release's own `v0.1.7` does, and counts the same.
//! - **Any other build is a dev build**, `0.1.8-dev`, and without a tag in sight `0.0.0-dev`.
//!
//! The commit (`+a1b2c3d`) is semantic versioning's build metadata: [`version`] gives it, and the
//! image leaves it out ([`for_image`]), since a partition's label holds 36 characters and the
//! commit doesn't order builds anyway.

use std::{path::Path, process::Command};

/// A published build's ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    Canary,
    /// The build's date, `20270110`.
    Nightly(u32),
    Rc,
    Stable,
}

/// The numbers a commit's builds share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Base {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

/// `cargo xtask version [--ring canary|nightly|rc|stable] [--date YYYYMMDD]`: prints the version a
/// build of `HEAD` is made as, a dev build's without `--ring`.
pub fn run(args: &[String]) -> std::process::ExitCode {
    match parse(args).and_then(|ring| version(&repository(), ring)) {
        Ok(version) => {
            println!("{version}");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xtask: version: {e}");
            std::process::ExitCode::from(2)
        }
    }
}

fn parse(args: &[String]) -> Result<Option<Ring>, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let usage = "usage: cargo xtask version [--ring canary|nightly|rc|stable] [--date YYYYMMDD]";
    match args.as_slice() {
        [] => Ok(None),
        ["--ring", "canary"] => Ok(Some(Ring::Canary)),
        ["--ring", "rc"] => Ok(Some(Ring::Rc)),
        ["--ring", "stable"] => Ok(Some(Ring::Stable)),
        ["--ring", "nightly", "--date", date] | ["--date", date, "--ring", "nightly"]
            if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) =>
        {
            Ok(Some(Ring::Nightly(date.parse().map_err(|_| usage)?)))
        }
        _ => Err(usage.into()),
    }
}

fn repository() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf()
}

/// The version a build of `HEAD` in `repository` is made as: a dev build's without a ring. A ring's
/// needs a tag of the maintainer's in sight.
pub fn version(repository: &Path, ring: Option<Ring>) -> Result<String, String> {
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git").arg("-C").arg(repository).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let hash = git(&["rev-parse", "--short=7", "HEAD"]);
    let base = base(&git, "HEAD");
    match ring {
        None => Ok(dev(base, hash.as_deref())),
        Some(ring) => {
            let base = base.ok_or("no tag vX.Y in HEAD's history: the maintainer tags a commit on main first")?;
            Ok(published(base, ring, hash.as_deref().ok_or("not a git checkout")?))
        }
    }
}

/// The version an image is built as: a dev build's, from the repository's tags, unless
/// `WRENWAY_VERSION` names one (the pipeline's), without the commit.
pub fn image_version(repository: &Path) -> Result<String, String> {
    let version = match std::env::var("WRENWAY_VERSION") {
        Ok(v) if !v.is_empty() => v,
        _ => version(repository, None)?,
    };
    let version = for_image(&version);
    let ok = !version.is_empty()
        && version.len() <= 28
        && version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    if !ok {
        return Err(format!("{version:?} isn't a version an image can be labelled with"));
    }
    Ok(version)
}

/// `version` without its build metadata, as an image carries it.
pub fn for_image(version: &str) -> String {
    version.split('+').next().unwrap_or_default().to_owned()
}

fn dev(base: Option<Base>, hash: Option<&str>) -> String {
    let numbers = base.map_or("0.0.0".to_owned(), numbers);
    match hash {
        Some(hash) => format!("{numbers}-dev+{hash}"),
        None => format!("{numbers}-dev"),
    }
}

fn published(base: Base, ring: Ring, hash: &str) -> String {
    let pre = match ring {
        Ring::Canary => "-canary".to_owned(),
        Ring::Nightly(date) => format!("-nightly.{date}"),
        Ring::Rc => "-rc".to_owned(),
        Ring::Stable => String::new(),
    };
    format!("{}{pre}+{hash}", numbers(base))
}

fn numbers(Base { major, minor, patch }: Base) -> String {
    format!("{major}.{minor}.{patch}")
}

/// The major and minor of a maintainer's tag: `v1.2`, `v1.2-rc3`, or a release's `v1.2.3`; never
/// one the pipeline makes for a canary or nightly build or a release candidate.
pub fn tag_minor(tag: &str) -> Option<(u64, u64)> {
    let version = tag.strip_prefix('v')?;
    let (numbers, pre) = version.split_once('-').map_or((version, None), |(n, p)| (n, Some(p)));
    if let Some(pre) = pre {
        let n = pre.strip_prefix("rc")?;
        if !is_number(n) || numbers.split('.').count() != 2 {
            return None;
        }
    }
    let parts: Vec<&str> = numbers.split('.').collect();
    if !(2..=3).contains(&parts.len()) || !parts.iter().all(|p| is_number(p)) {
        return None;
    }
    Some((parts[0].parse().ok()?, parts[1].parse().ok()?))
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && !(s.len() > 1 && s.starts_with('0'))
}

/// The numbers of `rev`: the highest minor tagged in its history, and the commits on its
/// first-parent line since that minor's oldest tag.
pub fn base(git: &impl Fn(&[&str]) -> Option<String>, rev: &str) -> Option<Base> {
    let tags = git(&["tag", "--merged", rev, "--list", "v[0-9]*"])?;
    let tagged: Vec<(&str, (u64, u64))> = tags.lines().filter_map(|t| Some((t, tag_minor(t)?))).collect();
    let (major, minor) = tagged.iter().map(|(_, m)| *m).max()?;
    let patch = tagged
        .iter()
        .filter(|(_, m)| *m == (major, minor))
        .map(|(tag, _)| {
            git(&["rev-list", "--count", "--first-parent", &format!("refs/tags/{tag}..{rev}")])?.parse().ok()
        })
        .collect::<Option<Vec<u64>>>()?
        .into_iter()
        .max()?;
    Some(Base { major, minor, patch })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: Base = Base { major: 0, minor: 1, patch: 7 };

    #[test]
    fn each_ring_has_a_word_of_its_own_and_a_dev_build_says_so() {
        let v = |ring| published(BASE, ring, "a1b2c3d");
        assert_eq!(v(Ring::Canary), "0.1.7-canary+a1b2c3d");
        assert_eq!(v(Ring::Nightly(20270110)), "0.1.7-nightly.20270110+a1b2c3d");
        assert_eq!(v(Ring::Rc), "0.1.7-rc+a1b2c3d");
        assert_eq!(v(Ring::Stable), "0.1.7+a1b2c3d");
        assert_eq!(dev(Some(BASE), Some("a1b2c3d")), "0.1.7-dev+a1b2c3d");
        assert_eq!(dev(None, Some("a1b2c3d")), "0.0.0-dev+a1b2c3d");
        assert_eq!(dev(None, None), "0.0.0-dev");
    }

    #[test]
    fn for_one_commit_the_rings_order_canary_nightly_rc_release() {
        use wrenway_upgrade_file::older;
        let v = |ring| for_image(&published(BASE, ring, "a1b2c3d"));
        assert!(older(&v(Ring::Canary), &v(Ring::Nightly(20270110))));
        assert!(older(&v(Ring::Nightly(20270110)), &v(Ring::Rc)));
        assert!(older(&v(Ring::Rc), &v(Ring::Stable)));
        let next = Base { patch: 8, ..BASE };
        assert!(older(&v(Ring::Stable), &for_image(&published(next, Ring::Canary, "b2c3d4e"))));
    }

    #[test]
    fn an_image_leaves_the_commit_out_and_fits_a_partitions_label() {
        assert_eq!(for_image("0.1.7-nightly.20270110+a1b2c3d"), "0.1.7-nightly.20270110");
        assert!(format!("wrenway_{}", for_image("10.10.1000-nightly.20270110+a1b2c3d")).len() <= 36);
    }

    #[test]
    fn only_the_maintainers_tags_have_a_minor() {
        for (tag, minor) in [
            ("v0.1", Some((0, 1))),
            ("v1.2-rc3", Some((1, 2))),
            ("v1.2.3", Some((1, 2))),
            ("v0.10.4", Some((0, 10))),
            ("v1.2.1-canary", None),
            ("v1.2.1-nightly.20270110", None),
            ("v1.2.1-rc", None),
            ("v1.2.1-rc1", None),
            ("v1.2-rc", None),
            ("v1", None),
            ("v1.2.3.4", None),
            ("v01.2", None),
            ("1.2", None),
            ("plugins", None),
        ] {
            assert_eq!(tag_minor(tag), minor, "{tag}");
        }
    }

    fn fake<'a>(tags: &'a [&str], counts: &'a [(&str, u64)]) -> impl Fn(&[&str]) -> Option<String> + 'a {
        move |args| match args {
            ["tag", "--merged", "HEAD", ..] => Some(tags.join("\n")),
            ["rev-list", "--count", "--first-parent", range] => {
                let tag = range.strip_prefix("refs/tags/")?.strip_suffix("..HEAD")?;
                counts.iter().find(|(t, _)| *t == tag).map(|(_, n)| n.to_string())
            }
            _ => None,
        }
    }

    #[test]
    fn the_patch_counts_from_the_oldest_tag_of_the_highest_minor() {
        let tags = ["v0.1", "v0.1.7", "v0.1.7-canary", "v0.2-rc1", "v0.2", "v0.2.3-nightly.20270110"];
        let counts = [("v0.1", 40), ("v0.1.7", 33), ("v0.2-rc1", 12), ("v0.2", 9)];
        assert_eq!(base(&fake(&tags, &counts), "HEAD"), Some(Base { major: 0, minor: 2, patch: 12 }));
        assert_eq!(base(&fake(&["v0.1.7-canary"], &[]), "HEAD"), None, "the pipeline's tags alone");
        assert_eq!(base(&fake(&[], &[]), "HEAD"), None);
    }

    #[test]
    fn the_ring_comes_from_the_command_line() {
        let args = |a: &[&str]| parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&[]), Ok(None));
        assert_eq!(args(&["--ring", "canary"]), Ok(Some(Ring::Canary)));
        assert_eq!(args(&["--ring", "nightly", "--date", "20270110"]), Ok(Some(Ring::Nightly(20270110))));
        assert!(args(&["--ring", "nightly"]).is_err());
        assert!(args(&["--ring", "beta"]).is_err());
    }
}
