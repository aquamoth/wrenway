//! `cargo xtask security look <folder>` finds the security fixes the published releases miss, and says which
//! releases to rebuild (docs/development/release.md, "Rebuilds with security fixes"). The pipeline runs it
//! each day (`.github/workflows/security.yml`). It looks at the newest release of each ring, and there at
//! the newest build:
//!
//! - **The packages in its images,** by the manifest published beside each: those that Debian's security
//!   archive has a newer version of, and a kernel or a radio's firmware that Raspberry Pi's archive has.
//!   apt compares them, in a Debian container, by indexes it checks the signature of.
//! - **The crates and web packages in Wrenway's own programs,** by the lock files at the release's commit:
//!   those with an advisory that a newer version fixes, which `cargo audit` (RustSec's) and `pnpm audit`
//!   name. The lock files are raised to that version in a copy of the commit, and what changed is kept as a
//!   patch, published with the rebuild: the next one starts from it.
//!
//! It leaves in the folder `plan.json`:
//!
//! - `rebuilds`: `ring`, `tag`, `sha`, the `version` to build, and whether it is for `packages`, `code` or
//!   both;
//! - `stuck`: the fixes that need somebody, a line each;
//!
//! and for each rebuild `<version>/packages/` and `<version>/code/`, each with `changes.patch` for the
//! commit and `fixes.md`, which says what is fixed: with the packages' fixes alone, and with the code's
//! too. The first is what is published when the second doesn't pass the tests.
//!
//! `cargo xtask security settled <folder>` fails when a manifest in the folder still misses a fix.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use serde::Deserialize;
use serde_json::{Value, json};
use wrenway_upgrade_file::{RPI5, X86_64, compare, version_in};

use crate::{
    image::{self, execute, output},
    notices,
};

/// Where the releases are, unless GitHub's runner names it.
const REPOSITORY: &str = "aquamoth/wrenway";

/// The rings routers follow.
const RINGS: [&str; 3] = ["stable", "nightly", "canary"];

/// The platforms a build has an image for, and Debian's name for each one's architecture.
const PLATFORMS: [(&str, &str); 2] = [(X86_64, "amd64"), (RPI5, "arm64")];

/// The container the packages are compared in: only its apt and Debian's keyring are used.
const DEBIAN_IMAGE: &str = "docker.io/library/debian:trixie";

/// Debian's security archive, as apt knows it.
const DEBIAN_SECURITY: &str = "\
Types: deb
URIs: http://deb.debian.org/debian-security
Suites: trixie-security
Components: main non-free-firmware
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg
";

/// Lists what each installed-packages file (`/in/<platform>/<n>.status`) has a newer version of, after a
/// line with its name. Each platform has its archives and which packages they may give in `/in/<platform>/`.
/// An archive that can't be read, or whose signature is wrong, fails it.
const COMPARE: &str = r#"
set -eu
for dir in /in/*/; do
    set -- -o "APT::Architecture=$(cat "$dir/architecture")" -o "APT::Architectures=$(cat "$dir/architecture")" \
        -o Dir::Etc::SourceList=/dev/null -o "Dir::Etc::SourceParts=$dir/sources" \
        -o "Dir::Etc::PreferencesParts=$dir/preferences" -o "Dir::State::Lists=/tmp$dir/lists" -o "Dir::Cache=/tmp$dir/cache"
    mkdir -p "/tmp$dir/lists/partial" "/tmp$dir/cache/archives/partial"
    apt-get "$@" -o APT::Update::Error-Mode=any -qq update >&2
    for status in "$dir"/*.status; do
        echo "= $status"
        apt "$@" -o "Dir::State::status=$status" list --upgradable 2>/dev/null
    done
done
"#;

/// The files of a commit that raising a crate or a web package may change.
const LOCKS: [&str; 4] = ["Cargo.lock", "web/package.json", "web/pnpm-lock.yaml", "web/pnpm-workspace.yaml"];

pub fn run(args: &[String]) -> ExitCode {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["look", folder] => look(Path::new(folder)),
        ["settled", folder] => settled(Path::new(folder)),
        _ => {
            eprintln!("usage: cargo xtask security look <folder> | settled <folder>");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: security: {e}");
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    println!("xtask: security: {what}");
}

/// A release as GitHub's API lists it.
#[derive(Debug, Clone, Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Debug, Clone, Deserialize)]
struct Asset {
    name: String,
}

/// The newest build in a ring's newest release, and what its next rebuild is called.
#[derive(Debug, PartialEq, Eq)]
struct Build {
    ring: &'static str,
    /// The release's version, without the tag's `v`.
    release: String,
    version: String,
    next: String,
    /// The files there are of it.
    files: BTreeSet<String>,
}

impl Build {
    fn tag(&self) -> String {
        format!("v{}", self.release)
    }

    fn manifest(&self, platform: &str) -> String {
        format!("wrenway-{}-{platform}.manifest", self.version)
    }

    fn patch(&self) -> String {
        format!("wrenway-{}.patch", self.version)
    }
}

/// The ring a release belongs to, by its version.
fn ring(version: &str) -> Option<&'static str> {
    let (numbers, word) = version.split_once('-').unwrap_or((version, ""));
    let numbered = numbers.split('.').count() == 3 && numbers.split('.').all(|n| n.parse::<u64>().is_ok());
    match word.split('.').next().unwrap_or_default() {
        _ if !numbered => None,
        "" => Some("stable"),
        "nightly" => Some("nightly"),
        "canary" => Some("canary"),
        _ => None,
    }
}

/// The newest build of each ring that `releases` has images of for every platform, in the newest release
/// that has any.
fn newest(releases: &[Release]) -> Vec<Build> {
    let build = |ring: &'static str, release: &Release| {
        let version = release.tag_name.strip_prefix('v')?;
        let names = || release.assets.iter().map(|asset| asset.name.as_str());
        let has = |build: &str| {
            PLATFORMS.iter().all(|(platform, _)| names().any(|name| version_in(name, platform) == Some(build)))
        };
        // A rebuild's number, from any file of it: one that broke off as it was published has some.
        let rebuild = |name: &str| {
            let rest = name.strip_prefix("wrenway-")?.strip_prefix(version)?.strip_prefix('.')?;
            rest[..rest.find(|c: char| !c.is_ascii_digit())?].parse::<u64>().ok()
        };
        let rebuilds: BTreeSet<u64> = names().filter_map(rebuild).collect();
        let newest = rebuilds
            .iter()
            .rev()
            .map(|n| format!("{version}.{n}"))
            .chain([version.to_owned()])
            .find(|build| has(build))?;
        Some(Build {
            ring,
            release: version.to_owned(),
            next: format!("{version}.{}", rebuilds.last().unwrap_or(&0) + 1),
            files: names().filter(|name| name.starts_with(&format!("wrenway-{newest}"))).map(str::to_owned).collect(),
            version: newest,
        })
    };
    let of = |name: &'static str| {
        releases
            .iter()
            .filter(|release| !release.draft && release.tag_name.strip_prefix('v').and_then(ring) == Some(name))
            .filter_map(|release| build(name, release))
            .max_by(|a, b| compare(&a.release, &b.release))
    };
    RINGS.into_iter().filter_map(of).collect()
}

fn look(folder: &Path) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository");
    let repository = std::env::var("GITHUB_REPOSITORY").unwrap_or_else(|_| REPOSITORY.into());
    let made = |dir: &Path| fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()));
    image::remove(folder)?;
    made(folder)?;
    // git runs in the checkout, wherever this does.
    let folder = &folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;

    let releases = output(gh().args(["api", &format!("repos/{repository}/releases?per_page=100")]))?;
    let releases: Vec<Release> = serde_json::from_str(&releases).map_err(|e| format!("the releases: {e}"))?;
    let mut builds = newest(&releases);
    if canary_on_its_way(&repository)? {
        say("a canary build is on its way, with every fix there is: the one there now is left alone");
        builds.retain(|build| build.ring != "canary");
    }

    let work = root.join("target/security");
    image::remove(&work)?;
    let mut manifests = Vec::new();
    for build in &builds {
        say(&format!("{}: the newest build is {}", build.ring, build.version));
        let dir = work.join(&build.version);
        made(&dir)?;
        for (platform, _) in PLATFORMS {
            let name = build.manifest(platform);
            if build.files.contains(&name) {
                download(&repository, build, &name, &dir)?;
                manifests.push(Manifest { platform, file: dir.join(name) });
            }
        }
        if build.files.contains(&build.patch()) {
            download(&repository, build, &build.patch(), &dir)?;
        }
    }
    let waiting = waiting(&manifests, &work.join("apt"))?;

    let mut plan = Plan::default();
    for build in &builds {
        let dir = work.join(&build.version);
        let sha = output(git(root).args(["rev-parse", &format!("refs/tags/{}^{{commit}}", build.tag())]))?;
        let mut packages = Vec::new();
        for (platform, _) in PLATFORMS {
            match waiting.get(&dir.join(build.manifest(platform))) {
                Some(fixes) => packages.extend(fixes.iter().map(|fix| format!("{platform}: {fix}"))),
                None => {
                    packages.push(format!("{platform}: every package, since {} didn't list its own", build.version))
                }
            }
        }
        let code = raise(root, build, sha.trim(), &dir)?;
        for fix in packages.iter().chain(&code.fixed) {
            say(&format!("{}: {fix}", build.version));
        }
        plan.stuck.extend(code.stuck.iter().map(|stuck| format!("{} ({}): {stuck}", build.version, build.ring)));
        if packages.is_empty() && code.fixed.is_empty() {
            say(&format!("{} misses nothing", build.version));
            continue;
        }
        for (kind, patch, fixed) in [("packages", &code.before, &[][..]), ("code", &code.after, &code.fixed)] {
            let dir = folder.join(&build.next).join(kind);
            made(&dir)?;
            let write = |name: &str, text: &str| {
                fs::write(dir.join(name), text).map_err(|e| format!("{}: {e}", dir.join(name).display()))
            };
            write("changes.patch", patch)?;
            write("fixes.md", &fixes(build, &packages, fixed))?;
        }
        plan.rebuilds.push(json!({
            "ring": build.ring,
            "tag": build.tag(),
            "sha": sha.trim(),
            "version": build.next,
            "packages": !packages.is_empty(),
            "code": !code.fixed.is_empty(),
        }));
    }
    let plan = json!({ "rebuilds": plan.rebuilds, "stuck": plan.stuck });
    say(&format!("the plan: {plan}"));
    let file = folder.join("plan.json");
    fs::write(&file, plan.to_string()).map_err(|e| format!("{}: {e}", file.display()))
}

#[derive(Default)]
struct Plan {
    rebuilds: Vec<Value>,
    stuck: Vec<String>,
}

/// What is fixed in a rebuild, as published beside it.
fn fixes(build: &Build, packages: &[String], code: &[String]) -> String {
    let mut text = format!(
        "# Wrenway {}\n\nWrenway {} built again, with the security fixes that came since {}.\n",
        build.next, build.release, build.version
    );
    for (heading, fixes) in [("Packages in the images", packages), ("Wrenway's own programs", code)] {
        if !fixes.is_empty() {
            text += &format!("\n## {heading}\n\n");
            text.extend(fixes.iter().map(|fix| format!("- {fix}\n")));
        }
    }
    text
}

fn gh() -> Command {
    Command::new("gh")
}

fn git(root: &Path) -> Command {
    let mut git = Command::new("git");
    git.arg("-C").arg(root);
    git
}

fn download(repository: &str, build: &Build, name: &str, dir: &Path) -> Result<(), String> {
    execute(gh().args(["release", "download", &build.tag(), "--repo", repository, "--pattern", name, "--dir"]).arg(dir))
}

/// Whether a canary build of `main` is being made: its publishing deletes the one there is.
fn canary_on_its_way(repository: &str) -> Result<bool, String> {
    let runs = format!("repos/{repository}/actions/workflows/canary.yml/runs?branch=main&per_page=10");
    let unfinished = "[.workflow_runs[] | select(.status != \"completed\")] | length";
    Ok(output(gh().args(["api", &runs, "--jq", unfinished]))?.trim() != "0")
}

// ---- the packages in the images ----

/// The packages of one image, as mkosi lists them.
struct Manifest {
    platform: &'static str,
    file: PathBuf,
}

/// Fails when a manifest in `folder`, a new build's, misses a fix.
fn settled(folder: &Path) -> Result<(), String> {
    let mut manifests = Vec::new();
    for entry in fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let file = entry.map_err(|e| e.to_string())?.path();
        let name = file.to_string_lossy().into_owned();
        let platform = PLATFORMS.iter().find(|(platform, _)| name.ends_with(&format!("-{platform}.manifest")));
        manifests.extend(platform.map(|(platform, _)| Manifest { platform, file }));
    }
    if manifests.is_empty() {
        return Err(format!("{} has no manifest", folder.display()));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository");
    let missing: Vec<String> =
        waiting(&manifests, &root.join("target/security/apt"))?.into_values().flatten().collect();
    if missing.is_empty() {
        say("every security fix there is, is in it");
        return Ok(());
    }
    Err(format!("it still misses: {}", missing.join(", ")))
}

/// The packages each of `manifests` has that there is a security fix for, by the manifest's file. `work` is
/// a folder for the container.
fn waiting(manifests: &[Manifest], work: &Path) -> Result<BTreeMap<PathBuf, Vec<String>>, String> {
    let mut found: BTreeMap<PathBuf, Vec<String>> = manifests.iter().map(|m| (m.file.clone(), Vec::new())).collect();
    if manifests.is_empty() {
        return Ok(found);
    }
    image::remove(work)?;
    let write = |path: PathBuf, text: &[u8]| {
        fs::create_dir_all(path.parent().expect("a file in a folder"))
            .and_then(|()| fs::write(&path, text))
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    let mut names = BTreeMap::new();
    for (n, manifest) in manifests.iter().enumerate() {
        let text = fs::read(&manifest.file).map_err(|e| format!("{}: {e}", manifest.file.display()))?;
        let status = status(&text).map_err(|e| format!("{}: {e}", manifest.file.display()))?;
        write(work.join(manifest.platform).join(format!("{n}.status")), status.as_bytes())?;
        names.insert(format!("{n}.status"), &manifest.file);
    }
    let mut command = image::podman();
    command.args(["run", "--rm", "--volume"]).arg(format!("{}:/in:ro", work.display()));
    for (platform, architecture) in PLATFORMS {
        let dir = work.join(platform);
        if !dir.exists() {
            continue;
        }
        write(dir.join("architecture"), architecture.as_bytes())?;
        write(dir.join("sources/debian.sources"), DEBIAN_SECURITY.as_bytes())?;
        write(dir.join("preferences/none.pref"), b"")?;
        if platform == RPI5 {
            // Raspberry Pi's archive as the image has it: the kernel and the radio's firmware alone.
            let sandbox = Path::new(env!("CARGO_MANIFEST_DIR")).join("../image/raspberry-pi/mkosi.sandbox");
            let read = |name: &str| fs::read(sandbox.join(name)).map_err(|e| format!("{name}: {e}"));
            let key = "usr/share/keyrings/raspberrypi-archive-keyring.pgp";
            write(dir.join("sources/raspberrypi.sources"), &read("etc/apt/sources.list.d/raspberrypi.sources")?)?;
            write(dir.join("preferences/raspberrypi.pref"), &read("etc/apt/preferences.d/raspberrypi.pref")?)?;
            write(dir.join("raspberrypi.pgp"), &read(key)?)?;
            command.arg("--volume").arg(format!("{}:/{key}:ro", dir.join("raspberrypi.pgp").display()));
        }
    }
    let listed = output(command.args([DEBIAN_IMAGE, "sh", "-c", COMPARE]))?;
    let mut fixes = None;
    let mut heard = 0;
    for line in listed.lines() {
        if let Some(status) = line.strip_prefix("= ") {
            let file = names.get(status.rsplit('/').next().unwrap_or_default());
            fixes = file.and_then(|file| found.get_mut(*file));
            heard += 1;
        } else if let (Some(fixes), Some(fix)) = (&mut fixes, upgradable(line)) {
            fixes.push(fix);
        }
    }
    if heard != manifests.len() {
        return Err(format!("apt compared {heard} of {} images", manifests.len()));
    }
    Ok(found)
}

/// dpkg's list of installed packages, as apt reads it, from mkosi's manifest.
fn status(manifest: &[u8]) -> Result<String, String> {
    let manifest: Value = serde_json::from_slice(manifest).map_err(|e| e.to_string())?;
    let packages = manifest["packages"].as_array().filter(|packages| !packages.is_empty());
    let mut text = String::new();
    for package in packages.ok_or("it lists no packages")? {
        let of = |key: &str| package[key].as_str().ok_or_else(|| format!("a package without its {key}"));
        text += &format!(
            "Package: {}\nStatus: install ok installed\nPriority: optional\nSection: misc\nMaintainer: none\n\
             Architecture: {}\nVersion: {}\nDescription: none\n\n",
            of("name")?,
            of("architecture")?,
            of("version")?,
        );
    }
    Ok(text)
}

/// A line of apt's list, `openssl/stable-security 3.5.4-1 amd64 [upgradable from: 3.5.1-1]`, as a fix is
/// written down. apt lists a package of the very same version too, when its archive isn't the one installed
/// from: that is none.
fn upgradable(line: &str) -> Option<String> {
    let (package, rest) = line.split_once('/')?;
    let new = rest.split_whitespace().nth(1)?;
    let old = rest.split_once("[upgradable from: ")?.1.strip_suffix(']')?;
    (old != new).then(|| format!("{package} {old} → {new}"))
}

// ---- the crates and web packages in Wrenway's own programs ----

/// What raising the lock files came to.
struct Raised {
    /// The changes to the release's commit that the newest build has already, as a patch.
    before: String,
    /// Those and the new ones.
    after: String,
    fixed: Vec<String>,
    /// The advisories a newer version fixes, which the lock files can't be raised to.
    stuck: Vec<String>,
}

/// Raises, in a copy of the commit `sha` in `dir`, every crate and web package in `build` that has an
/// advisory fixed in a newer version.
fn raise(root: &Path, build: &Build, sha: &str, dir: &Path) -> Result<Raised, String> {
    let tree = dir.join("tree");
    execute(git(root).args(["worktree", "prune"]))?;
    execute(git(root).args(["worktree", "add", "--quiet", "--detach"]).arg(&tree).arg(sha))?;
    let changes = || {
        execute(git(&tree).args(["add", "--intent-to-add", "."]))?;
        output(git(&tree).args(["diff", "HEAD", "--"]).args(LOCKS))
    };
    let raised = (|| {
        let patch = dir.join(build.patch());
        if patch.exists() {
            execute(git(&tree).arg("apply").arg(&patch))?;
        }
        let before = changes()?;
        let mut raised = Raised { before, after: String::new(), fixed: Vec::new(), stuck: Vec::new() };
        crates(&tree, &mut raised)?;
        web(&tree, &mut raised)?;
        raised.after = changes()?;
        Ok(raised)
    })();
    execute(git(root).args(["worktree", "remove", "--force"]).arg(&tree))?;
    raised
}

/// An advisory for one version of a crate, as `cargo audit` gives it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Advisory {
    id: String,
    title: String,
    package: String,
    version: String,
    /// The requirements of the versions that fix it (`>=1.0.157`).
    patched: Vec<String>,
}

fn crates(tree: &Path, raised: &mut Raised) -> Result<(), String> {
    let mut given_up: BTreeSet<Advisory> = BTreeSet::new();
    loop {
        let mut shipped = BTreeSet::new();
        for arm64 in [false, true] {
            shipped.extend(notices::of_the_image(tree, notices::target(arm64))?);
        }
        let next = audited(tree)?.into_iter().find(|advisory| {
            shipped.contains(&(advisory.package.clone(), advisory.version.clone())) && !given_up.contains(advisory)
        });
        let Some(advisory) = next else { return Ok(()) };
        let Advisory { id, title, package, version, patched } = &advisory;
        let raises = |to: &str| {
            let was = locked(tree, package);
            let mut cargo = Command::new("cargo");
            cargo.current_dir(tree).args(["update", "--quiet", "--package", &format!("{package}@{version}")]);
            cargo.args(["--precise", to]);
            // One the other crates' requirements forbid is refused, or left as it is.
            execute(&mut cargo).is_ok() && locked(tree, package) != was
        };
        match fixing(patched, version).into_iter().find(|to| raises(to)) {
            Some(to) => raised.fixed.push(format!("the crate {package} {version} → {to}: {title} ({id})")),
            None => {
                raised.stuck.push(format!(
                    "the crate {package} {version} has a fix in {}, which the code doesn't take as it is: {title} ({id})",
                    patched.join(" or ")
                ));
                given_up.insert(advisory);
            }
        }
    }
}

/// The advisories for the lock file of `tree` that a newer version fixes.
fn audited(tree: &Path) -> Result<Vec<Advisory>, String> {
    // It ends in failure when it finds any, too: what it prints tells the two apart.
    let out = Command::new("cargo")
        .args(["audit", "--json", "--file"])
        .arg(tree.join("Cargo.lock"))
        .output()
        .map_err(|e| format!("can't run cargo audit: {e}"))?;
    advisories(&out.stdout).map_err(|e| format!("cargo audit: {e}: {}", String::from_utf8_lossy(&out.stderr)))
}

fn advisories(audit: &[u8]) -> Result<Vec<Advisory>, String> {
    let audit: Value = serde_json::from_slice(audit).map_err(|e| e.to_string())?;
    let list = audit["vulnerabilities"]["list"].as_array().ok_or("it lists no vulnerabilities")?;
    let text = |value: &Value| value.as_str().map(str::to_owned).ok_or("an advisory without its parts");
    let mut found = Vec::new();
    for entry in list {
        let patched =
            entry["versions"]["patched"].as_array().into_iter().flatten().map(text).collect::<Result<_, _>>()?;
        found.push(Advisory {
            id: text(&entry["advisory"]["id"])?,
            title: text(&entry["advisory"]["title"])?,
            package: text(&entry["package"]["name"])?,
            version: text(&entry["package"]["version"])?,
            patched,
        });
    }
    // Nobody fixed it yet.
    found.retain(|advisory| !advisory.patched.is_empty());
    Ok(found)
}

/// The versions above `version` that `patched` names as the first with the fix, the nearest first.
fn fixing(patched: &[String], version: &str) -> Vec<String> {
    let first = |bound: &str| {
        let bound = bound.trim();
        let from = bound.strip_prefix(">=").or_else(|| bound.strip_prefix('^')).or_else(|| bound.strip_prefix('='))?;
        Some(from.trim().to_owned())
    };
    let mut versions: Vec<String> = patched.iter().flat_map(|bounds| bounds.split(',')).filter_map(first).collect();
    versions.retain(|to| compare(to, version).is_gt());
    versions.sort_by(|a, b| compare(a, b));
    versions
}

/// The versions of `package` in the lock file of `tree`.
fn locked(tree: &Path, package: &str) -> Vec<String> {
    let lock = fs::read_to_string(tree.join("Cargo.lock")).unwrap_or_default();
    let named = format!("name = \"{package}\"");
    let mut lines = lock.lines();
    let mut versions = Vec::new();
    while let Some(line) = lines.next() {
        if line == named {
            versions.extend(lines.next().map(str::to_owned));
        }
    }
    versions
}

/// The web packages that ship: the ones that only build the web UI don't reach a router.
fn web(tree: &Path, raised: &mut Raised) -> Result<(), String> {
    let audit = |more: &[&str]| {
        let mut pnpm = Command::new("pnpm");
        pnpm.current_dir(tree).args(["--dir", "web", "audit", "--prod"]).args(more);
        pnpm.output().map_err(|e| format!("can't run pnpm audit: {e}"))
    };
    // It ends in failure when it finds any, too.
    let found = || web_advisories(&audit(&["--json"])?.stdout).map_err(|e| format!("pnpm audit: {e}"));
    let before = found()?;
    if before.is_empty() {
        return Ok(());
    }
    let out = audit(&["--fix", "update"])?;
    print!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let left = found()?;
    for advisory in before {
        let list = if left.contains(&advisory) { &mut raised.stuck } else { &mut raised.fixed };
        list.push(advisory);
    }
    Ok(())
}

/// The advisories `pnpm audit --json` found that a newer version fixes, as they are written down.
fn web_advisories(audit: &[u8]) -> Result<BTreeSet<String>, String> {
    let audit: Value = serde_json::from_slice(audit).map_err(|e| e.to_string())?;
    let advisories = audit["advisories"].as_object().ok_or_else(|| format!("no advisories in {audit}"))?;
    let of = |advisory: &Value, key: &str| advisory[key].as_str().unwrap_or("?").to_owned();
    // `<0.0.0` is how the registry says that no version does.
    let fixable =
        advisories.values().filter(|advisory| !["", "?", "<0.0.0"].contains(&&*of(advisory, "patched_versions")));
    let line = |a: &Value| {
        let (package, patched) = (of(a, "module_name"), of(a, "patched_versions"));
        format!("the web package {package}, fixed in {patched}: {} ({})", of(a, "title"), of(a, "github_advisory_id"))
    };
    Ok(fixable.map(line).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, builds: &[&str], more: &[&str]) -> Release {
        let images = builds
            .iter()
            .flat_map(|build| PLATFORMS.map(|(platform, _)| wrenway_upgrade_file::file_name_for(build, platform)));
        let assets = images.chain(more.iter().map(|name| name.to_string())).map(|name| Asset { name }).collect();
        Release { tag_name: format!("v{version}"), draft: false, assets }
    }

    #[test]
    fn each_rings_newest_build_is_looked_at_and_its_next_rebuild_counts_on() {
        let releases = [
            release("0.1.30-canary", &["0.1.30-canary"], &["wrenway-0.1.30-canary-rpi5.manifest"]),
            release("0.1.9-nightly.20270102", &["0.1.9-nightly.20270102", "0.1.9-nightly.20270102.1"], &[]),
            release("0.1.8-nightly.20270101", &["0.1.8-nightly.20270101"], &[]),
            // The tenth rebuild broke off as it was published.
            release("0.2.0", &["0.2.0", "0.2.0.2", "0.2.0.9"], &["wrenway-0.2.0.10-rpi5.manifest"]),
            release("0.2.1-rc", &["0.2.1-rc"], &[]),
            release("0.1.0", &["0.1.0"], &[]),
            Release { tag_name: "plugins".into(), draft: false, assets: vec![] },
        ];
        let found: Vec<_> = newest(&releases).into_iter().map(|b| (b.ring, b.version, b.next)).collect();
        let build = |ring, version: &str, next: &str| (ring, version.to_owned(), next.to_owned());

        assert_eq!(
            found,
            [
                build("stable", "0.2.0.9", "0.2.0.11"),
                build("nightly", "0.1.9-nightly.20270102.1", "0.1.9-nightly.20270102.2"),
                build("canary", "0.1.30-canary", "0.1.30-canary.1"),
            ]
        );
    }

    #[test]
    fn a_release_from_before_the_upgrade_files_is_passed_over() {
        let old = release("0.1.0", &[], &["wrenway-0.1.0-x86-64.img.xz", "wrenway-0.1.0-rpi5.img.xz"]);

        assert_eq!(newest(&[old]), []);
    }

    #[test]
    fn a_fix_is_a_newer_version_and_not_the_same_one_from_another_archive() {
        let line = "openssl/stable-security 3.5.4-1~deb13u2 amd64 [upgradable from: 3.5.1-1]";
        assert_eq!(upgradable(line).as_deref(), Some("openssl 3.5.1-1 → 3.5.4-1~deb13u2"));

        assert_eq!(upgradable("unbound/stable-security 1.22.0-2 amd64 [upgradable from: 1.22.0-2]"), None);
        assert_eq!(upgradable("Listing..."), None);
    }

    #[test]
    fn a_manifest_becomes_dpkgs_list_and_an_empty_one_is_refused() {
        let manifest =
            json!({ "packages": [{ "type": "deb", "name": "iw", "version": "6.9-1", "architecture": "amd64" }] });

        let status = status(manifest.to_string().as_bytes()).unwrap();
        assert!(status.starts_with("Package: iw\nStatus: install ok installed\n"), "{status}");
        assert!(status.contains("\nArchitecture: amd64\nVersion: 6.9-1\n"), "{status}");
        assert!(super::status(br#"{"packages":[]}"#).is_err(), "it would miss every fix");
    }

    #[test]
    fn a_crate_is_raised_to_the_nearest_version_with_the_fix() {
        let patched = ["^1.2.9".to_owned(), ">=1.4.2, <2.0.0".to_owned(), ">=2.0.1".to_owned()];

        assert_eq!(fixing(&patched, "1.3.0"), ["1.4.2", "2.0.1"]);
        assert_eq!(fixing(&patched, "2.0.1"), [""; 0]);
    }

    #[test]
    fn an_advisory_nobody_fixed_is_passed_over() {
        let entry = |id: &str, patched: &[&str]| {
            json!({ "advisory": { "id": id, "title": "A hole" }, "versions": { "patched": patched },
                    "package": { "name": "url", "version": "2.5.8" } })
        };
        let audit =
            json!({ "vulnerabilities": { "list": [entry("RUSTSEC-1", &[">=2.5.9"]), entry("RUSTSEC-2", &[])] } });

        let found = advisories(audit.to_string().as_bytes()).unwrap();
        assert_eq!(found.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["RUSTSEC-1"]);
        assert!(advisories(b"error: couldn't fetch advisory database").is_err());

        let web = json!({ "advisories": {
            "1": { "module_name": "react", "patched_versions": ">=19.3.2", "title": "A hole", "github_advisory_id": "GHSA-1" },
            "2": { "module_name": "react", "patched_versions": "<0.0.0", "title": "Another", "github_advisory_id": "GHSA-2" },
        } });
        let found = web_advisories(web.to_string().as_bytes()).unwrap();
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["the web package react, fixed in >=19.3.2: A hole (GHSA-1)"]
        );
        assert!(web_advisories(br#"{"error":{"code":"ERR"}}"#).is_err());
    }
}
