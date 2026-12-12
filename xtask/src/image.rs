//! `cargo xtask image [--debug]`: builds the alpha's image, the shipped profile or the debug one,
//! into `target/image/wrenway-<profile>.raw`, without root.
//!
//! 1. The Rust programs, built in a Debian 13 container (rootless podman), so they link against
//!    the image's glibc; and the web UI.
//! 2. mkosi, at a pinned release, with its tools tree, Debian 13 too, built once and kept in the
//!    cache (`~/.cache/wrenway/`), so the build doesn't depend on the computer's packages.
//! 3. mkosi builds the image from `image/`, with the programs passed in as an extra tree.
//! 4. The partition table is checked: the install stick's layout, on a 1 GB stick.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
};

use crate::{PNPM, layout};

/// mkosi's release, and the commit its tag names, checked after cloning.
const MKOSI_TAG: &str = "v26";
const MKOSI_COMMIT: &str = "84af20892b61c8e177e391f997ded8b4cb5514f2";

/// Debian's archive keyring, which mkosi needs to bootstrap its Debian tools tree on a computer
/// that isn't Debian. Pinned by its hash, as trixie's package index lists it.
const KEYRING_URL: &str =
    "https://deb.debian.org/debian/pool/main/d/debian-archive-keyring/debian-archive-keyring_2025.1_all.deb";
const KEYRING_SHA256: &str = "9ea7778e443144ca490668737a8ab22dd3e748bb99e805e22ec055abeb3c7fac";

/// Where the tools tree finds Debian, signed by that keyring.
const TOOLS_SOURCES: &str = "\
Types: deb
URIs: http://deb.debian.org/debian
Suites: trixie trixie-updates
Components: main
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg

Types: deb
URIs: http://security.debian.org/debian-security
Suites: trixie-security
Components: main
Signed-By: /usr/share/keyrings/debian-archive-keyring.gpg
";

/// The container the Rust programs are built in: Rust on Debian 13, pinned by digest.
const RUST_IMAGE: &str =
    "docker.io/library/rust:1.98.1-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7";

/// The packages whose programs the image ships.
const PACKAGES: [&str; 2] = ["wrenway-core", "wrenway-debian-hal"];

/// The programs the image ships, installed in /usr/libexec/wrenway/: the core, the HAL, and the
/// HAL's install program and mDNS responder.
pub(crate) const PROGRAMS: [&str; 4] = ["wrenway-core", "wrenway-debian-hal", "wrenway-install", "wrenway-mdns"];

pub fn run(args: &[String]) -> ExitCode {
    let debug = match args {
        [] => false,
        [flag] if flag == "--debug" => true,
        _ => {
            eprintln!("usage: cargo xtask image [--debug]");
            return ExitCode::from(2);
        }
    };
    if !cfg!(target_os = "linux") {
        eprintln!("xtask: image: the image is built on Linux only");
        return ExitCode::from(2);
    }
    match build(debug) {
        Ok(raw) => {
            println!("xtask: image: {}", raw.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xtask: image: {e}");
            ExitCode::FAILURE
        }
    }
}

fn build(debug: bool) -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
    let cache = cache_dir()?;
    let profile = if debug { "debug" } else { "shipped" };
    for tool in ["podman", "git", "curl", "tar", "python3"] {
        if Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return Err(format!("{tool} is missing; see docs/development/image.md"));
        }
    }

    let tree = root.join("target/image-build").join(profile);
    remove(&tree)?;
    if debug {
        authorized_keys(&tree)?;
    }
    programs(&root, &cache, &tree)?;
    web_ui(&root, &tree)?;

    let mkosi = mkosi(&cache)?;
    let tools = tools_tree(&cache, &mkosi)?;
    step("building the image with mkosi");
    let out = root.join("target/image");
    let name = format!("wrenway-{profile}");
    let mut command = Command::new(&mkosi);
    command
        .arg("--directory")
        .arg(root.join("image"))
        .arg(format!("--tools-tree={}", tools.display()))
        .arg(format!("--output-directory={}", out.display()))
        .arg(format!("--output={name}"))
        .arg(format!("--image-version={}", env!("CARGO_PKG_VERSION")))
        .arg(format!("--package-cache-dir={}", cache.join("mkosi-packages").display()))
        .arg(format!("--extra-tree={}", tree.display()));
    if debug {
        command.arg("--profile=debug");
    }
    execute(command.args(["--force", "build"]))?;

    let raw = out.join(format!("{name}.raw"));
    check_layout(&raw)?;
    Ok(raw)
}

/// The Rust programs, built for Debian 13 in a container, into the tree at /usr/libexec/wrenway.
fn programs(root: &Path, cache: &Path, tree: &Path) -> Result<(), String> {
    step("building the Rust programs in a Debian 13 container");
    execute(&mut programs_build(root, cache)?)?;
    let libexec = tree.join("usr/libexec/wrenway");
    std::fs::create_dir_all(&libexec).map_err(|e| format!("{}: {e}", libexec.display()))?;
    for program in PROGRAMS {
        let from = programs_dir(root).join(program);
        std::fs::copy(&from, libexec.join(program)).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    Ok(())
}

/// The command that builds the Rust programs the image ships, in a Debian 13 container, so they
/// link against the image's glibc, into [`programs_dir`]. `lab deploy` builds them with it too, so
/// its programs are the image's.
pub(crate) fn programs_build(root: &Path, cache: &Path) -> Result<Command, String> {
    let target = root.join("target/trixie");
    let registry = cache.join("cargo-registry");
    for dir in [&target, &registry] {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut command = Command::new("podman");
    command
        .args(["run", "--rm", "--workdir", "/src"])
        .arg("--volume")
        .arg(format!("{}:/src:ro", root.display()))
        .arg("--volume")
        .arg(format!("{}:/target", target.display()))
        .arg("--volume")
        .arg(format!("{}:/usr/local/cargo/registry", registry.display()))
        .args(["--env", "CARGO_PROFILE_RELEASE_STRIP=debuginfo", RUST_IMAGE])
        .args(["cargo", "build", "--release", "--locked", "--target-dir", "/target"]);
    for package in PACKAGES {
        command.args(["-p", package]);
    }
    Ok(command)
}

/// Where [`programs_build`] leaves the programs.
pub(crate) fn programs_dir(root: &Path) -> PathBuf {
    root.join("target/trixie/release")
}

/// The web UI, built into static files, into the tree at /usr/share/wrenway/web.
fn web_ui(root: &Path, tree: &Path) -> Result<(), String> {
    step("building the web UI");
    for mut command in web_ui_build(root) {
        execute(&mut command)?;
    }
    copy_dir(&root.join("web/dist"), &tree.join("usr/share/wrenway/web"))
}

/// The commands that build the web UI into static files, in `web/dist`, one after the other.
pub(crate) fn web_ui_build(root: &Path) -> [Command; 2] {
    let mut install = Command::new(PNPM);
    install.current_dir(root).args(["--dir", "web", "install", "--frozen-lockfile", "--prefer-offline"]);
    let mut build = Command::new(PNPM);
    build.current_dir(root).args(["--dir", "web", "build"]);
    [install, build]
}

/// The public SSH keys the debug image's sshd takes for root, and no others: the hands-on lab's,
/// which its client holds ([`lab_key`]), and the developer's, when there is one: `WRENWAY_SSH_KEY`
/// names its file, or the first of `~/.ssh/id_{ed25519,ecdsa,rsa}.pub`.
fn authorized_keys(tree: &Path) -> Result<(), String> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("HOME isn't set")?);
    let developer = match std::env::var_os("WRENWAY_SSH_KEY") {
        Some(path) => Some(PathBuf::from(path)),
        None => ["id_ed25519.pub", "id_ecdsa.pub", "id_rsa.pub"]
            .iter()
            .map(|name| home.join(".ssh").join(name))
            .find(|path| path.exists()),
    };
    let lab = lab_key()?.with_extension("pub");
    let mut text = String::new();
    for key in [Some(lab), developer].into_iter().flatten() {
        let key_text = std::fs::read_to_string(&key).map_err(|e| format!("{}: {e}", key.display()))?;
        text.push_str(key_text.trim_end());
        text.push('\n');
        step(&format!("the debug image lets {} in as root", key.display()));
    }
    let dir = tree.join("etc/ssh/authorized_keys.d");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join("root"), text).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The hands-on lab's own SSH key (its private half), made the first time, in
/// `$XDG_DATA_HOME/wrenway/lab/` or `~/.local/share/wrenway/lab/`, so it outlives `target/`. The
/// lab's client image holds it, and the debug image lets its public half in.
pub(crate) fn lab_key() -> Result<PathBuf, String> {
    let data = match std::env::var_os("XDG_DATA_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME").ok_or("HOME isn't set")?).join(".local/share"),
    };
    let dir = data.join("wrenway/lab");
    let key = dir.join("id_ed25519");
    if key.exists() && key.with_extension("pub").exists() {
        return Ok(key);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for file in [key.clone(), key.with_extension("pub")] {
        let _ = std::fs::remove_file(file);
    }
    step(&format!("making the lab's SSH key, {}", key.display()));
    execute(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-C", "wrenway-lab", "-f"]).arg(&key))?;
    Ok(key)
}

/// mkosi at its pinned release, cloned once into the cache. Gives its program.
pub(crate) fn mkosi(cache: &Path) -> Result<PathBuf, String> {
    let dir = cache.join(format!("mkosi-{MKOSI_TAG}"));
    if !dir.exists() {
        step(&format!("fetching mkosi {MKOSI_TAG}"));
        let partial = cache.join(format!("mkosi-{MKOSI_TAG}.partial"));
        remove(&partial)?;
        execute(
            Command::new("git")
                .args(["clone", "--quiet", "--depth", "1", "--branch", MKOSI_TAG, "-c", "advice.detachedHead=false"])
                .arg("https://github.com/systemd/mkosi")
                .arg(&partial),
        )?;
        std::fs::rename(&partial, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let head = output(Command::new("git").arg("-C").arg(&dir).args(["rev-parse", "HEAD"]))?;
    if head.trim() != MKOSI_COMMIT {
        return Err(format!(
            "{} is at {}, not mkosi {MKOSI_TAG} ({MKOSI_COMMIT}); delete it",
            dir.display(),
            head.trim()
        ));
    }
    Ok(dir.join("bin/mkosi"))
}

/// mkosi's tools tree: Debian 13 with every program mkosi runs, built once into the cache. Delete
/// it to build it again with newer packages.
pub(crate) fn tools_tree(cache: &Path, mkosi: &Path) -> Result<PathBuf, String> {
    let name = format!("mkosi-{MKOSI_TAG}-trixie");
    let dir = cache.join("tools");
    let tools = dir.join(&name);
    if tools.exists() {
        return Ok(tools);
    }
    let sandbox = keyring(cache)?;
    step("building mkosi's tools tree (once)");
    let partial = format!("{name}.partial");
    remove(&dir.join(&partial))?;
    execute(
        Command::new(mkosi)
            .current_dir(cache)
            .args([
                "--directory=",
                "--include=mkosi-tools",
                "--distribution=debian",
                "--release=trixie",
                "--format=directory",
            ])
            .arg(format!("--sandbox-tree={}", sandbox.display()))
            .arg(format!("--output-directory={}", dir.display()))
            .arg(format!("--output={partial}"))
            .arg(format!("--package-cache-dir={}", cache.join("mkosi-packages").display()))
            .args(["--force", "build"]),
    )?;
    std::fs::rename(dir.join(&partial), &tools).map_err(|e| format!("{}: {e}", tools.display()))?;
    Ok(tools)
}

/// A sandbox tree for building the tools tree: Debian's archive keyring, and the apt sources it
/// signs. Gives its directory.
fn keyring(cache: &Path) -> Result<PathBuf, String> {
    let dir = cache.join("debian-archive-keyring");
    let deb = cache.join("debian-archive-keyring.deb");
    step("fetching Debian's archive keyring");
    execute(
        Command::new("curl")
            .args(["--fail", "--silent", "--show-error", "--location", "--output"])
            .arg(&deb)
            .arg(KEYRING_URL),
    )?;
    let bytes = std::fs::read(&deb).map_err(|e| format!("{}: {e}", deb.display()))?;
    let hash: String =
        ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if hash != KEYRING_SHA256 {
        return Err(format!("{KEYRING_URL} has SHA-256 {hash}, not {KEYRING_SHA256}"));
    }
    let (member, data) = deb_data(&bytes).ok_or_else(|| format!("{} holds no data.tar", deb.display()))?;
    let archive = cache.join(format!("debian-archive-keyring.{member}"));
    std::fs::write(&archive, data).map_err(|e| format!("{}: {e}", archive.display()))?;
    remove(&dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    execute(Command::new("tar").arg("--extract").arg("--file").arg(&archive).arg("--directory").arg(&dir))?;
    let sources = dir.join("etc/apt/sources.list.d");
    std::fs::create_dir_all(&sources).map_err(|e| format!("{}: {e}", sources.display()))?;
    std::fs::write(sources.join("mkosi.sources"), TOOLS_SOURCES).map_err(|e| format!("{}: {e}", sources.display()))?;
    Ok(dir)
}

/// The data archive of a Debian package, the `data.tar*` member of its ar archive: its name and
/// its contents.
fn deb_data(deb: &[u8]) -> Option<(&str, &[u8])> {
    let mut at = deb.strip_prefix(b"!<arch>\n")?;
    while at.len() >= 60 {
        let (header, rest) = at.split_at(60);
        let name = std::str::from_utf8(&header[..16]).ok()?.trim_end().trim_end_matches('/');
        let size: usize = std::str::from_utf8(&header[48..58]).ok()?.trim().parse().ok()?;
        let member = rest.get(..size)?;
        if name.starts_with("data.tar") {
            return Some((name, member));
        }
        // Members start on even offsets.
        at = rest.get(size + size % 2..)?;
    }
    None
}

/// Reads the image's partition table, prints it, and checks it is laid out as the install stick, on
/// a 1 GB stick.
fn check_layout(raw: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", raw.display());
    let mut first = vec![0u8; 34 * 512];
    let mut file = std::fs::File::open(raw).map_err(failed)?;
    file.read_exact(&mut first).map_err(failed)?;
    let size = file.metadata().map_err(failed)?.len();
    let partitions = layout::read(&first).map_err(|e| format!("{}: {e}", raw.display()))?;
    for p in &partitions {
        println!("xtask: image:   {:<11} {:<14} {:>6} MiB  {}", p.kind.to_string(), p.label, p.size >> 20, p.uuid);
    }
    println!("xtask: image:   {} MiB in all", size >> 20);
    layout::check(&partitions, size).map_err(|e| format!("{}: {e}", raw.display()))
}

/// `$XDG_CACHE_HOME/wrenway`, or `~/.cache/wrenway`.
pub(crate) fn cache_dir() -> Result<PathBuf, String> {
    let base = match std::env::var_os("XDG_CACHE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(std::env::var_os("HOME").ok_or("HOME isn't set")?).join(".cache"),
    };
    let dir = base.join("wrenway");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn step(what: &str) {
    println!("xtask: image: {what}");
}

/// Runs a command with its output on the terminal.
pub(crate) fn execute(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command.stdin(Stdio::null()).status().map_err(|e| format!("can't run {program}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{program} failed ({status})")) }
}

/// Runs a command, giving what it printed.
fn output(command: &mut Command) -> Result<String, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = command.stderr(Stdio::inherit()).output().map_err(|e| format!("can't run {program}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{program} failed ({})", out.status));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn remove(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", dir.display())),
        _ => Ok(()),
    }
}

pub(crate) fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &to.join(entry.file_name()))?;
        } else {
            std::fs::copy(&path, to.join(entry.file_name())).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ar archive with these members, as `ar` writes them.
    fn ar(members: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = b"!<arch>\n".to_vec();
        for (name, data) in members {
            out.extend(format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 100644, data.len()).as_bytes());
            out.extend(*data);
            if data.len() % 2 == 1 {
                out.push(b'\n');
            }
        }
        out
    }

    #[test]
    fn a_packages_data_archive_is_found_after_the_others() {
        let deb = ar(&[("debian-binary", b"2.0\n"), ("control.tar.xz", b"odd"), ("data.tar.xz", b"the data")]);

        assert_eq!(deb_data(&deb), Some(("data.tar.xz", &b"the data"[..])));
    }

    #[test]
    fn something_that_isnt_a_package_has_no_data_archive() {
        assert_eq!(deb_data(b"PK\x03\x04 a zip file"), None);
        assert_eq!(deb_data(&ar(&[("debian-binary", b"2.0\n")])), None);
    }
}
