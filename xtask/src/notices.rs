//! The third-party notices of the Rust programs an image ships (#343): every crate compiled into the
//! core, the HAL and its programs, and the drivers, by name and version, with its licence and the
//! licence's text, and any `NOTICE` or `COPYRIGHT` file it carries; and the list of Mozilla's the core
//! carries ([`SUFFIXES`]). `cargo xtask image` and `lab
//! deploy` add them to the web UI's own `third-party-notices.txt` (`web/notices.ts`), so the router
//! serves both at `/third-party-notices.txt`. A plugin carries its own ([`of_plugin`]), a file of the
//! same name: its program's crates, musl, and the third-party programs it brings.
//!
//! The crates are those `cargo metadata` resolves for the image's or the plugin's target from the
//! packages it is built from, through their normal dependencies (not their dev- or build-dependencies). Each crate's
//! licence must be on [`ALLOWED`], or the build fails: where it offers a choice, the first allowed
//! one in that order is taken, and its text is the crate's own file for it, or, for a crate that
//! ships none, the licence's standard text (`xtask/licences/`).
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::Command,
};

use serde_json::Value;

/// The file the web UI's build writes its notices to, which these are added to; and a plugin's.
pub(crate) const FILE: &str = "third-party-notices.txt";

/// The licences a crate the image ships may be under, in the order one is taken where a crate offers
/// a choice.
const ALLOWED: [&str; 11] = [
    "MIT",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "ISC",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "0BSD",
    "Zlib",
    "Unicode-3.0",
    "BSL-1.0",
    "Unlicense",
];

/// The standard texts, for a crate under one of these that carries no file for it.
const STANDARD: [(&str, &str); 2] =
    [("MIT", include_str!("../licences/MIT.txt")), ("Apache-2.0", include_str!("../licences/Apache-2.0.txt"))];

/// The licence of musl, which is part of every plugin's program and of the OpenWrt image's: its
/// `COPYRIGHT`.
const MUSL: &str = include_str!("../licences/musl.txt");

/// The one list of someone else's that the core carries (`crates/core/src/sites/suffixes.txt`). Its licence
/// asks that whoever gets the program is told where its source is.
const SUFFIXES: &str = "The Public Suffix List (MPL-2.0)

The names a domain can be registered under, by which the router tells which site a server belongs to, are \
the ICANN part of the Public Suffix List, https://publicsuffix.org, by Mozilla and its contributors. The \
list is at https://publicsuffix.org/list/public_suffix_list.dat.

This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL \
was not distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.";

/// Words a licence file's name has after `LICENSE`, and the licences they name. A file whose name
/// names none is the crate's licence whatever it is (`LICENSE`, `COPYING`), or a notice.
const NAMED: [(&str, &[&str]); 9] = [
    ("apache", &["Apache-2.0", "Apache-2.0 WITH LLVM-exception"]),
    ("mit", &["MIT"]),
    ("isc", &["ISC"]),
    ("bsd", &["BSD-2-Clause", "BSD-3-Clause", "0BSD"]),
    ("zlib", &["Zlib"]),
    ("unicode", &["Unicode-3.0"]),
    ("boost", &["BSL-1.0"]),
    ("unlicense", &["Unlicense"]),
    ("gpl", &[]),
];

/// The target a Debian image's programs are built for.
pub(crate) fn target(arm64: bool) -> &'static str {
    if arm64 { "aarch64-unknown-linux-gnu" } else { "x86_64-unknown-linux-gnu" }
}

/// Adds the notices of the Rust programs, built for `target`, and of the list the core carries, to the
/// web UI's notices file in `web`, a built web UI's folder.
pub(crate) fn add_to(root: &Path, web: &Path, target: &str) -> Result<(), String> {
    let file = web.join(FILE);
    let ours = notices(root, target)?;
    let theirs = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    std::fs::write(&file, format!("{theirs}\n{}\n\n{ours}", "=".repeat(72)))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The notices of every crate the image's programs are built from, for `target`, of musl where it is
/// linked into them, and of the list the core carries.
fn notices(root: &Path, target: &str) -> Result<String, String> {
    let mut crates = crates(root, target, &crate::image::PACKAGES)?;
    crates.extend(target.ends_with("-musl").then(musl));
    crates.push(SUFFIXES.into());
    Ok(document("Third-party software in the Wrenway router's programs, and its licences.", crates))
}

/// The notices of the plugin `name`: every crate its program, the package `package`, is built from for
/// `target`, musl, which is linked into it, and `brought`, the third-party programs the plugin brings, by
/// name and licence text.
pub(crate) fn of_plugin(
    root: &Path,
    name: &str,
    package: &str,
    target: &str,
    brought: &[(String, String)],
) -> Result<String, String> {
    let mut parts = crates(root, target, &[package])?;
    parts.push(musl());
    parts.extend(brought.iter().map(|(name, licence)| format!("{name}\n\n{}", licence.trim_end())));
    Ok(document(&format!("Third-party software in the {name} plugin for Wrenway, and its licences."), parts))
}

/// The entry of every crate `packages` are built from, for `target`.
fn crates(root: &Path, target: &str, packages: &[&str]) -> Result<Vec<String>, String> {
    shipped(root, target, packages)?.iter().map(Crate::notice).collect()
}

fn musl() -> String {
    format!("musl (MIT)\n\n{}", MUSL.trim_end())
}

fn document(heading: &str, parts: Vec<String>) -> String {
    let parts: Vec<String> = [heading.to_string()].into_iter().chain(parts).collect();
    parts.join(&format!("\n\n{}\n\n", "-".repeat(72))) + "\n"
}

/// A third-party crate the image's programs, or a plugin's, are built from.
#[derive(Debug)]
struct Crate {
    name: String,
    version: String,
    licence: String,
    authors: Vec<String>,
    dir: PathBuf,
}

impl Crate {
    /// Its entry: its name, version and licence, the licence's text, and its notices.
    fn notice(&self) -> Result<String, String> {
        let chosen = choose(&self.licence).map_err(|e| format!("{} {}: {e}", self.name, self.version))?;
        let mut files: Vec<String> = std::fs::read_dir(&self.dir)
            .map_err(|e| format!("{}: {e}", self.dir.display()))?
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| Kind::of(name).is_some_and(|kind| kind.carried(&chosen)))
            .collect();
        files.sort();
        let generic = files.iter().any(|name| Kind::of(name) == Some(Kind::Licence));
        let mut texts = Vec::new();
        for file in &files {
            let path = self.dir.join(file);
            let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            texts.push(text.trim_start_matches(['\n', '\r']).trim_end().to_string());
        }
        for licence in &chosen {
            let has_file =
                files.iter().any(|name| matches!(Kind::of(name), Some(Kind::Of(named)) if named.contains(licence)));
            if generic || has_file {
                continue;
            }
            let Some((_, text)) = STANDARD.iter().find(|(id, _)| id == licence) else {
                return Err(format!(
                    "{} {} carries no text of {licence}, and xtask/licences/ has none",
                    self.name, self.version
                ));
            };
            let text = text.trim();
            texts.push(match *licence {
                "MIT" => format!("Copyright (c) {}\n\n{text}", self.holders()),
                _ => text.to_string(),
            });
        }
        // Which it is used under, where it offers a choice.
        let under = if !self.licence.contains(" OR ") && !self.licence.contains('/') {
            self.licence.clone()
        } else {
            format!("{}, used under {}", self.licence, chosen.join(" and "))
        };
        Ok(format!("{} {} ({under})\n\n{}", self.name, self.version, texts.join("\n\n")))
    }

    /// Who holds its copyright, for a standard text that names them: its authors, as its manifest says.
    fn holders(&self) -> String {
        let names: Vec<&str> = self.authors.iter().map(|a| a.split(" <").next().unwrap_or(a).trim()).collect();
        if names.is_empty() { format!("the authors of {}", self.name) } else { names.join(", ") }
    }
}

/// What a file in a crate's folder is to its notices.
#[derive(Debug, PartialEq)]
enum Kind {
    /// The crate's licence, whatever it is: `LICENSE`, `COPYING`.
    Licence,
    /// A licence that the name names: `LICENSE-MIT`. None it knows: `LICENSE-GPLv2`.
    Of(&'static [&'static str]),
    /// A notice: `NOTICE`, `COPYRIGHT`.
    Notice,
}

impl Kind {
    /// What `name`, a file in a crate's folder, is, or `None` for anything else.
    fn of(name: &str) -> Option<Kind> {
        let lower = name.to_ascii_lowercase();
        let (rest, notice) = [
            ("licenses", false),
            ("licences", false),
            ("license", false),
            ("licence", false),
            ("copying", false),
            ("notices", true),
            ("notice", true),
            ("copyright", true),
        ]
        .iter()
        .find_map(|(prefix, notice)| Some((lower.strip_prefix(prefix)?, *notice)))?;
        if rest.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            return None;
        }
        Some(match NAMED.iter().find(|(word, _)| rest.contains(word)) {
            Some((_, licences)) => Kind::Of(licences),
            None if notice => Kind::Notice,
            None => Kind::Licence,
        })
    }

    /// Whether the entry of a crate used under `chosen` carries this file.
    fn carried(&self, chosen: &[&str]) -> bool {
        match self {
            Kind::Of(licences) => licences.iter().any(|l| chosen.contains(l)),
            Kind::Licence | Kind::Notice => true,
        }
    }
}

/// The name and version of every third-party crate the image's programs are built from, for `target`.
pub(crate) fn of_the_image(root: &Path, target: &str) -> Result<Vec<(String, String)>, String> {
    let crates = shipped(root, target, &crate::image::PACKAGES)?;
    Ok(crates.into_iter().map(|c| (c.name, c.version)).collect())
}

/// The third-party crates `packages` are built from, for `target`, by name and version.
fn shipped(root: &Path, target: &str, packages: &[&str]) -> Result<Vec<Crate>, String> {
    from_metadata(&metadata(root, &["--filter-platform", target])?, packages)
}

/// What `cargo metadata` says of the workspace, with `more` arguments.
pub(crate) fn metadata(root: &Path, more: &[&str]) -> Result<Value, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let out = Command::new(cargo)
        .current_dir(root)
        .args(["metadata", "--format-version", "1", "--locked"])
        .args(more)
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: {e}"))
}

/// The third-party crates `roots`, packages of the workspace, are built from, as `metadata` resolves
/// them: through normal dependencies only.
fn from_metadata(metadata: &Value, roots: &[&str]) -> Result<Vec<Crate>, String> {
    let packages: BTreeMap<&str, &Value> =
        metadata["packages"].as_array().into_iter().flatten().filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let mut todo: Vec<&str> = Vec::new();
    for root in roots {
        let id = packages
            .iter()
            .find(|(_, p)| p["name"] == *root && p["source"].is_null())
            .map(|(id, _)| *id)
            .ok_or_else(|| format!("cargo metadata has no package {root}"))?;
        todo.push(id);
    }
    let mut seen = BTreeSet::new();
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let node = nodes.get(id).ok_or_else(|| format!("cargo metadata doesn't resolve {id}"))?;
        for dep in node["deps"].as_array().into_iter().flatten() {
            let normal = dep["dep_kinds"].as_array().into_iter().flatten().any(|k| k["kind"].is_null());
            if let (true, Some(pkg)) = (normal, dep["pkg"].as_str()) {
                todo.push(pkg);
            }
        }
    }
    let mut crates: Vec<Crate> = seen
        .into_iter()
        .filter_map(|id| packages.get(id))
        .filter(|p| !p["source"].is_null())
        .map(|p| {
            let name = p["name"].as_str().unwrap_or_default().to_string();
            let manifest = p["manifest_path"].as_str().unwrap_or_default();
            Crate {
                licence: p["license"].as_str().unwrap_or_default().to_string(),
                version: p["version"].as_str().unwrap_or_default().to_string(),
                authors: p["authors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(String::from))
                    .collect(),
                dir: Path::new(manifest).parent().map(Path::to_path_buf).unwrap_or_default(),
                name,
            }
        })
        .collect();
    crates.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(crates)
}

/// The allowed licences a crate under `expression`, an SPDX licence expression, is used under: where
/// it offers a choice, the alternative whose least preferred licence comes earliest in [`ALLOWED`].
/// An error if no choice is allowed. The old form with `/` for `OR` is read too.
fn choose(expression: &str) -> Result<Vec<&'static str>, String> {
    let spaced = expression.replace('(', " ( ").replace(')', " ) ").replace('/', " OR ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    if tokens.is_empty() {
        return Err("no licence".to_string());
    }
    let mut at = 0;
    let chosen = any(&tokens, &mut at)?;
    if at != tokens.len() {
        return Err(format!("can't read the licence {expression:?}"));
    }
    let (_, mut licences) =
        chosen.ok_or_else(|| format!("{expression} isn't on the allowed list (xtask/src/notices.rs)"))?;
    licences.dedup();
    Ok(licences)
}

/// An allowed choice: the rank of its least preferred licence, and its licences.
type Choice = Option<(usize, Vec<&'static str>)>;

fn any(tokens: &[&str], at: &mut usize) -> Result<Choice, String> {
    let mut best = all(tokens, at)?;
    while tokens.get(*at) == Some(&"OR") {
        *at += 1;
        let next = all(tokens, at)?;
        best = match (best, next) {
            (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
            (a, b) => a.or(b),
        };
    }
    Ok(best)
}

fn all(tokens: &[&str], at: &mut usize) -> Result<Choice, String> {
    let mut both = one(tokens, at)?;
    while tokens.get(*at) == Some(&"AND") {
        *at += 1;
        let next = one(tokens, at)?;
        both = match (both, next) {
            (Some((ra, mut a)), Some((rb, b))) => {
                a.extend(b);
                Some((ra.max(rb), a))
            }
            _ => None,
        };
    }
    Ok(both)
}

fn one(tokens: &[&str], at: &mut usize) -> Result<Choice, String> {
    let Some(&token) = tokens.get(*at) else { return Err("a licence expression ends too soon".to_string()) };
    *at += 1;
    if token == "(" {
        let inner = any(tokens, at)?;
        if tokens.get(*at) != Some(&")") {
            return Err("a licence expression misses a `)`".to_string());
        }
        *at += 1;
        return Ok(inner);
    }
    let mut id = token.to_string();
    if tokens.get(*at) == Some(&"WITH") {
        let exception = tokens.get(*at + 1).ok_or("a licence expression ends after WITH")?;
        id = format!("{id} WITH {exception}");
        *at += 2;
    }
    Ok(ALLOWED.iter().position(|a| *a == id).map(|rank| (rank, vec![ALLOWED[rank]])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crate_with_a_choice_is_used_under_the_first_allowed_licence() {
        assert_eq!(choose("MIT OR Apache-2.0"), Ok(vec!["MIT"]));
        assert_eq!(choose("Apache-2.0 OR MIT"), Ok(vec!["MIT"]));
        assert_eq!(choose("MIT/Apache-2.0"), Ok(vec!["MIT"]));
        assert_eq!(choose("Apache-2.0 / MIT"), Ok(vec!["MIT"]));
        assert_eq!(choose("Apache-2.0 OR GPL-2.0-only"), Ok(vec!["Apache-2.0"]));
        assert_eq!(choose("Apache-2.0 OR BSL-1.0"), Ok(vec!["Apache-2.0"]));
        assert_eq!(choose("MIT OR Apache-2.0 OR LGPL-2.1-or-later"), Ok(vec!["MIT"]));
        assert_eq!(choose("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"), Ok(vec!["MIT"]));
    }

    #[test]
    fn a_crate_under_several_licences_at_once_is_used_under_all_of_them() {
        assert_eq!(choose("(MIT OR Apache-2.0) AND Unicode-3.0"), Ok(vec!["MIT", "Unicode-3.0"]));
        assert_eq!(choose("Apache-2.0 AND ISC"), Ok(vec!["Apache-2.0", "ISC"]));
    }

    #[test]
    fn a_licence_that_isnt_on_the_allowed_list_fails() {
        for refused in
            ["GPL-3.0-only", "AGPL-3.0-or-later", "LGPL-2.1-only", "MIT AND GPL-2.0-only", "SomethingElse", ""]
        {
            assert!(choose(refused).is_err(), "{refused:?} was allowed");
        }
        assert!(choose("(MIT OR Apache-2.0").is_err());
    }

    #[test]
    fn a_files_name_says_whether_it_is_a_licence_or_a_notice_and_which() {
        assert_eq!(Kind::of("LICENSE"), Some(Kind::Licence));
        assert_eq!(Kind::of("COPYING"), Some(Kind::Licence));
        assert_eq!(Kind::of("LICENSE.txt"), Some(Kind::Licence));
        assert_eq!(Kind::of("LICENSE-MIT"), Some(Kind::Of(&["MIT"])));
        assert_eq!(Kind::of("LICENCE-APACHE"), Some(Kind::Of(&["Apache-2.0", "Apache-2.0 WITH LLVM-exception"])));
        assert_eq!(Kind::of("LICENSE-GPLv2"), Some(Kind::Of(&[])));
        assert_eq!(Kind::of("NOTICE"), Some(Kind::Notice));
        assert_eq!(Kind::of("NOTICES.md"), Some(Kind::Notice));
        assert_eq!(Kind::of("licensed.rs"), None);
        assert_eq!(Kind::of("README.md"), None);
        assert!(!Kind::of("LICENSE-GPLv2").unwrap().carried(&["Apache-2.0"]));
        assert!(Kind::of("LICENSE-APACHE").unwrap().carried(&["Apache-2.0"]));
    }

    /// Over the workspace as it is: every crate the images ship, on every platform, is under an
    /// allowed licence and has its text.
    #[test]
    fn every_crate_the_images_ship_is_under_an_allowed_licence_with_its_text() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        for target in [target(false), target(true), "mipsel-unknown-linux-musl"] {
            let notices = notices(root, target).unwrap();
            for name in ["tokio", "axum", "ring", "rusqlite"] {
                assert!(notices.contains(&format!("\n{name} ")), "{name} is missing for {target}");
            }
            assert_eq!(notices.contains("\nmusl (MIT)\n"), target.ends_with("-musl"));
            assert!(notices.contains("\nThe Public Suffix List (MPL-2.0)\n"));
            assert!(!notices.contains("wrenway-core"), "Wrenway's own crates aren't third-party");
        }
    }

    /// A plugin's notices are of its own crates alone, with musl and what it brings.
    #[test]
    fn a_plugins_notices_are_its_crates_musl_and_what_it_brings() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        for target in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
            let brought = [("Tool 1.0".to_string(), "The Tool Licence\n".to_string())];
            let notices = of_plugin(root, "Example", "wrenway-plugin-example", target, &brought).unwrap();
            assert!(notices.starts_with("Third-party software in the Example plugin"));
            for entry in ["\ntokio ", "\nmusl (MIT)\n", "\nTool 1.0\n\nThe Tool Licence\n"] {
                assert!(notices.contains(entry), "{entry:?} is missing for {target}");
            }
            assert!(!notices.contains("\nrusqlite "), "the core's crates aren't the plugin's");
        }
    }

    /// A crate with a choice says which it is used under and carries that licence's text alone; one
    /// under several at once carries them all.
    #[test]
    fn an_entry_says_the_licence_it_is_used_under_and_carries_its_text() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let notices = notices(root, target(false)).unwrap();
        let entry = |name: &str| {
            let at = notices.find(&format!("\n{name} ")).unwrap_or_else(|| panic!("{name} is missing")) + 1;
            notices[at..].split(&"-".repeat(72)).next().unwrap().to_string()
        };
        let self_cell = entry("self_cell");
        assert!(self_cell.lines().next().unwrap().ends_with("(Apache-2.0 OR GPL-2.0-only, used under Apache-2.0)"));
        assert!(self_cell.contains("Apache License") && !self_cell.contains("GNU GENERAL PUBLIC LICENSE"));
        assert!(entry("ring").lines().next().unwrap().ends_with("(Apache-2.0 AND ISC)"));
        // russh ships no licence file: the standard text stands in.
        assert!(entry("russh").contains("Apache License"));
    }
}
