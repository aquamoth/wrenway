//! `cargo xtask image [--pi] [--debug | --official]`: builds an image, the shipped profile or the
//! debug one, without root: the first platform's into `target/image/wrenway-<profile>.raw`, or, with
//! `--pi`, the Raspberry Pi's into `target/image/wrenway-pi-<profile>.raw`. With `--ea7500` it is
//! OpenWrt's image builder that builds one (`openwrt.rs`).
//!
//! Its version is a dev build's, from the repository's tags (`version.rs`), unless
//! `WRENWAY_VERSION` names one, as the release pipeline does. `--official` builds the shipped
//! profile as an official build: signed with the release key (`WRENWAY_RELEASE_KEY`, the
//! encrypted PEM, and `WRENWAY_RELEASE_PASSWORD`), trusting the signers file alone
//! (`docs/development/release.md`).
//!
//! 1. The Rust programs, built in a Debian 13 container (rootless podman), so they link against
//!    the image's glibc (for arm64 on the Pi, with Debian's cross compiler); and the web UI.
//! 2. mkosi, at a pinned release, with its tools tree, Debian 13 too, built once and kept in the
//!    cache (`~/.cache/wrenway/`), so the build doesn't depend on the computer's packages.
//! 3. mkosi builds the image from `image/` (or `image/raspberry-pi/`), with the programs passed in
//!    as an extra tree. It reuses the packages an earlier build of the same platform and profile
//!    installed that day, from the same `image/` ([`PackageCache`]); an official build installs
//!    them afresh.
//! 4. On the Pi, the initrd and the command line, with the verity root hash of `/usr`, are written
//!    to boot A, which mkosi has made.
//! 5. The partition table is checked: the install stick's layout, on a 1 GB stick; and on the Pi,
//!    the card's layout as flashed, and the files of its selector and boot partitions.
//! 6. The upgrade file is written beside the image, signed with the development key, whose public
//!    half the image carries, or for an official build the release key (`upgrade_file.rs`).
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    PNPM,
    fat::Fat,
    layout::{self, Arch},
    notices, openwrt, upgrade_file,
};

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
pub(crate) const RUST_IMAGE: &str =
    "docker.io/library/rust:1.98.1-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7";

/// The container the Rust programs are built in for arm64: [`RUST_IMAGE`] with Debian 13's cross
/// compiler and its arm64 C library, which is the image's glibc, and Rust's arm64 target. Built
/// once by podman, and named by a hash of this text, so a change builds it again.
const CROSS_CONTAINERFILE: &str = "\
FROM docker.io/library/rust:1.98.1-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7
RUN apt-get update -q \\
 && apt-get install -y -q --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross \\
 && rm -rf /var/lib/apt/lists/* \\
 && rustup target add aarch64-unknown-linux-gnu
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc
";

/// The container a plugin's program is built in, for both platforms (`plugin.rs`): [`RUST_IMAGE`] with
/// Rust's musl targets, which bring musl itself, so the program is static. Rust's own linker links for
/// arm64, so there is no C cross compiler: a plugin is Rust alone.
const PLUGIN_CONTAINERFILE: &str = "\
FROM docker.io/library/rust:1.98.1-slim-trixie@sha256:4cd829461bd5c4d511c32e269da9cb8929223b666519d8004e35fc8d1d771ab7
RUN rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
";

/// What an image is for: the first platform, or the Raspberry Pi 5 (ADR 0013).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Platform {
    X86_64,
    Pi,
}

impl Platform {
    /// Its images' names, before the profile: `wrenway-pi-debug`.
    pub(crate) fn image_name(self, profile: &str) -> String {
        match self {
            Platform::X86_64 => format!("wrenway-{profile}"),
            Platform::Pi => format!("wrenway-pi-{profile}"),
        }
    }

    /// Its name in an upgrade file.
    fn upgrade_platform(self) -> &'static str {
        match self {
            Platform::X86_64 => wrenway_upgrade_file::X86_64,
            Platform::Pi => wrenway_upgrade_file::RPI5,
        }
    }

    fn arch(self) -> Arch {
        match self {
            Platform::X86_64 => Arch::X86_64,
            Platform::Pi => Arch::Arm64,
        }
    }

    /// Its mkosi configuration, in the repository.
    fn config(self) -> &'static str {
        match self {
            Platform::X86_64 => "image",
            Platform::Pi => "image/raspberry-pi",
        }
    }
}

/// The packages whose programs the image ships.
pub(crate) const PACKAGES: [&str; 2] = ["wrenway-core", "wrenway-debian-hal"];

/// The programs the image ships, installed in /usr/libexec/wrenway/: the core, the HAL, and the
/// HAL's install, plugin and upgrade programs and its mDNS responder.
pub(crate) const PROGRAMS: [&str; 6] =
    ["wrenway-core", "wrenway-debian-hal", "wrenway-install", "wrenway-mdns", "wrenway-plugins", "wrenway-upgrade"];

pub fn run(args: &[String]) -> ExitCode {
    let flags: Vec<&str> = args.iter().map(String::as_str).collect();
    let known = flags.iter().all(|f| ["--pi", "--ea7500", "--debug", "--official"].contains(f));
    let has = |flag: &str| flags.contains(&flag);
    let one_of = |a: &str, b: &str| !(has(a) && has(b));
    let fits = one_of("--debug", "--official") && one_of("--pi", "--ea7500") && one_of("--ea7500", "--official");
    if !known || flags.len() > 2 || !fits {
        eprintln!("usage: cargo xtask image [--pi | --ea7500] [--debug | --official]");
        return ExitCode::from(2);
    }
    let platform = if has("--pi") { Platform::Pi } else { Platform::X86_64 };
    if !cfg!(target_os = "linux") {
        eprintln!("xtask: image: the image is built on Linux only");
        return ExitCode::from(2);
    }
    let built = if has("--ea7500") {
        openwrt::build(&repository(), has("--debug"))
    } else if has("--official") {
        crate::release::release_key().and_then(|key| build_with(platform, false, None, Some(&key)))
    } else {
        build(platform, has("--debug"))
    };
    match built {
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

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf()
}

pub(crate) fn build(platform: Platform, debug: bool) -> Result<PathBuf, String> {
    build_variant(platform, debug, None)
}

/// A variant of an image, for tests: its name, which goes after the profile's in the image's name
/// (`wrenway-debug-second`), and a tree of files laid over the image's, so it is another build, with
/// its own verity hash, or one broken on purpose (`cargo xtask upgrade-test`).
pub(crate) struct Variant<'a> {
    pub name: &'a str,
    pub tree: &'a Path,
    /// Its version, when it isn't the image's own.
    pub version: Option<&'a str>,
}

pub(crate) fn build_variant(platform: Platform, debug: bool, variant: Option<Variant>) -> Result<PathBuf, String> {
    build_with(platform, debug, variant, None)
}

/// Builds an image; with `release`, the release key as PKCS#8, an official build of the shipped
/// profile, signed with it.
fn build_with(
    platform: Platform,
    debug: bool,
    variant: Option<Variant>,
    release: Option<&[u8]>,
) -> Result<PathBuf, String> {
    let root = repository();
    let version = match variant.as_ref().and_then(|v| v.version) {
        Some(version) => version.to_owned(),
        None => crate::version::image_version(&root)?,
    };
    let version = version.as_str();
    step(&format!("version {version}"));
    let cache = cache_dir()?;
    let profile = match (&variant, debug) {
        (Some(v), true) => format!("debug-{}", v.name),
        (Some(v), false) => format!("shipped-{}", v.name),
        (None, true) => "debug".to_string(),
        (None, false) => "shipped".to_string(),
    };
    let profile = profile.as_str();
    for tool in ["podman", "git", "curl", "tar", "python3"] {
        if Command::new(tool).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return Err(format!("{tool} is missing; see docs/development/image.md"));
        }
    }

    let name = platform.image_name(profile);
    let tree = root.join("target/image-build").join(name.trim_start_matches("wrenway-"));
    remove(&tree)?;
    if debug {
        authorized_keys(&tree)?;
    }
    let development = upgrade_file::development_key(&root)?;
    let signers = upgrade_file::signers(&root)?;
    let key = match release {
        Some(release) => {
            upgrade_file::release_key_is_a_signer(release, signers.as_deref())?;
            upgrade_file::install_trust(&tree, upgrade_file::Build::Official, signers.as_deref(), &development)?;
            step("an official build: it takes upgrade files signed with a release key alone");
            release.to_vec()
        }
        None => {
            upgrade_file::install_trust(&tree, upgrade_file::Build::Development, signers.as_deref(), &development)?;
            step(match signers {
                Some(_) => "the image takes upgrade files signed with the development key or a release key",
                None => "the image takes upgrade files signed with the development key (no release keys yet)",
            });
            development
        }
    };
    programs(&root, &cache, &tree, platform)?;
    web_ui(&root, &tree, notices::target(platform == Platform::Pi))?;

    let mkosi = mkosi(&cache)?;
    let tools = tools_tree(&cache, &mkosi)?;
    let packages = match release {
        Some(_) => None,
        None => Some(PackageCache::open(&root, &cache, &platform.image_name(if debug { "debug" } else { "shipped" }))?),
    };
    step("building the image with mkosi");
    let out = root.join("target/image");
    let mkosi_args = |command: &mut Command| {
        command
            .arg("--directory")
            .arg(root.join(platform.config()))
            .arg(format!("--tools-tree={}", tools.display()))
            .arg(format!("--output-directory={}", out.display()))
            .arg(format!("--output={name}"))
            .arg(format!("--image-version={version}"))
            .arg(format!("--package-cache-dir={}", cache.join("mkosi-packages").display()))
            .arg(format!("--extra-tree={}", tree.display()));
        if let Some(variant) = &variant {
            command.arg(format!("--extra-tree={}", variant.tree.display()));
        }
        if debug {
            command.arg("--profile=debug");
        }
        if let Some(packages) = &packages {
            command.arg("--incremental=yes").arg(format!("--cache-directory={}", packages.dir.display()));
        }
    };
    let mut command = Command::new(&mkosi);
    mkosi_args(&mut command);
    // A second --force has mkosi remove its cache of the installed packages first.
    if packages.as_ref().is_some_and(|packages| !packages.current) {
        command.arg("--force");
    }
    execute(command.args(["--force", "build"]))?;
    if let Some(packages) = &packages {
        packages.keep()?;
    }

    let raw = out.join(format!("{name}.raw"));
    if platform == Platform::Pi {
        let mut summary = Command::new(&mkosi);
        mkosi_args(&mut summary);
        let cmdline = kernel_command_line(&output(summary.args(["--json", "summary"]))?)?;
        boot_partition(
            &mkosi,
            &tools,
            &out,
            &name,
            &cmdline,
            &root.join("target/image-build").join(format!("{}.boot", name.trim_start_matches("wrenway-"))),
        )?;
    }
    let partitions = check_layout(&raw, platform)?;
    if platform == Platform::X86_64 {
        let kernel = out.join(format!("{name}.efi"));
        let bytes = std::fs::read(&kernel).map_err(|e| format!("{}: {e}", kernel.display()))?;
        check_microcode(&bytes).map_err(|e| format!("{}: {e}", kernel.display()))?;
    }

    let roothash_file = out.join(format!("{name}.roothash"));
    let roothash = std::fs::read_to_string(&roothash_file).map_err(|e| format!("{}: {e}", roothash_file.display()))?;
    let upgrade_profile = if debug { wrenway_upgrade_file::DEBUG } else { wrenway_upgrade_file::SHIPPED };
    let mut file_name = wrenway_upgrade_file::file_name(version, platform.upgrade_platform(), upgrade_profile);
    if let Some(variant) = &variant {
        // Beside the image it was built from, by another name.
        let stem = file_name.trim_end_matches(&format!(".{}", wrenway_upgrade_file::EXTENSION)).to_string();
        file_name = format!("{stem}-{}.{}", variant.name, wrenway_upgrade_file::EXTENSION);
    }
    step(&format!("writing the upgrade file, {file_name}"));
    let about = upgrade_file::About { platform: platform.upgrade_platform(), profile: upgrade_profile, version };
    upgrade_file::write(
        &raw,
        &partitions,
        &roothash,
        &about,
        &key,
        signers.as_deref().unwrap_or_default(),
        release.is_some(),
        &out.join(&file_name),
    )?;
    Ok(raw)
}

/// Checks that the kernel image `kernel` brings the microcode of both makers' processors, which mkosi puts
/// before the initrd in an archive of its own, not compressed: the kernel loads what is for the processor
/// it runs on before anything else.
fn check_microcode(kernel: &[u8]) -> Result<(), String> {
    for maker in ["GenuineIntel", "AuthenticAMD"] {
        let file = format!("kernel/x86/microcode/{maker}.bin");
        if !kernel.windows(file.len()).any(|at| at == file.as_bytes()) {
            return Err(format!("it holds no {file}"));
        }
    }
    Ok(())
}

/// mkosi's cache of the packages it installed (`Incremental=`), for one platform and profile, in
/// `~/.cache/wrenway/mkosi-incremental/<image>/`: a build lays its own files, the variant's too, on a
/// copy of it, and skips installing the packages. mkosi starts it afresh when the package lists
/// change; it is started afresh too when its key changes: mkosi's release, the day (so the packages
/// are Debian's of that day, as without it) and every file under `image/`. Held locked while the
/// build uses it, so two builds of one image take turns.
struct PackageCache {
    dir: PathBuf,
    /// The key the cache was made with is this build's.
    current: bool,
    key: String,
    _lock: File,
}

impl PackageCache {
    fn open(root: &Path, cache: &Path, image: &str) -> Result<PackageCache, String> {
        let dir = cache.join("mkosi-incremental").join(image);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let lock = File::create(dir.with_extension("lock")).map_err(|e| format!("{}: {e}", dir.display()))?;
        if lock.try_lock().is_err() {
            step("waiting for another build of this image to finish with its package cache");
            lock.lock().map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let day = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs() / 86_400;
        let key = package_cache_key(&root.join("image"), day)?;
        let current = std::fs::read_to_string(dir.join("key")).is_ok_and(|kept| kept == key);
        step(if current {
            "mkosi reuses the packages it installed before, unless their lists changed"
        } else {
            "mkosi installs the packages afresh, and keeps them for the next build"
        });
        Ok(PackageCache { dir, current, key, _lock: lock })
    }

    /// Notes the key the cache now has, once mkosi has built with it.
    fn keep(&self) -> Result<(), String> {
        let file = self.dir.join("key");
        std::fs::write(&file, &self.key).map_err(|e| format!("{}: {e}", file.display()))
    }
}

/// The package cache's key: mkosi's release, the day (counted from 1970), and every file under
/// `config`, by its path and its contents (a link by its target).
fn package_cache_key(config: &Path, day: u64) -> Result<String, String> {
    fn files(dir: &Path, found: &mut Vec<PathBuf>) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            let meta = std::fs::symlink_metadata(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if meta.is_dir() { files(&path, found)? } else { found.push(path) }
        }
        Ok(())
    }
    let mut found = Vec::new();
    files(config, &mut found)?;
    found.sort();
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    hash.update(format!("mkosi {MKOSI_TAG}, day {day}\n").as_bytes());
    for path in found {
        let bytes = match std::fs::read_link(&path) {
            Ok(target) => target.into_os_string().into_encoded_bytes(),
            Err(_) => std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?,
        };
        let name = path.strip_prefix(config).unwrap_or(&path).to_string_lossy().into_owned();
        hash.update(format!("{name} {}\n", bytes.len()).as_bytes());
        hash.update(&bytes);
    }
    Ok(hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// The kernel's command line, as the Raspberry Pi's mkosi configuration has it with its profile
/// (`KernelCommandLine=`), from mkosi's summary of it in JSON: the last image's, the one built.
fn kernel_command_line(summary: &str) -> Result<String, String> {
    let summary: serde_json::Value =
        serde_json::from_str(summary).map_err(|e| format!("mkosi's summary isn't JSON: {e}"))?;
    let words: Vec<&str> = summary["Images"]
        .as_array()
        .and_then(|images| images.last())
        .and_then(|image| image["KernelCommandLine"].as_array())
        .ok_or("mkosi's summary has no KernelCommandLine")?
        .iter()
        .filter_map(|word| word.as_str())
        .collect();
    Ok(words.join(" "))
}

/// The Raspberry Pi image's boot A, which mkosi made with what the packages give it
/// (`image/raspberry-pi/mkosi.repart/01-boot-a.conf`), gets what is known only once the image is
/// built: the initrd, as `initramfs8`, and `cmdline.txt`, the kernel's command line with the
/// verity root hash of `/usr` first. mtools, from mkosi's tools tree, writes them into the FAT
/// file system where it lies in the image, without root. `staging` is a directory for them.
fn boot_partition(
    mkosi: &Path,
    tools: &Path,
    out: &Path,
    name: &str,
    cmdline: &str,
    staging: &Path,
) -> Result<(), String> {
    step("writing the initrd and the command line to boot A");
    let raw = out.join(format!("{name}.raw"));
    let read = |path: &Path| std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    let roothash = read(&out.join(format!("{name}.roothash")))?;
    remove(staging)?;
    std::fs::create_dir_all(staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let initrd = staging.join("initramfs8");
    let line = staging.join("cmdline.txt");
    std::fs::copy(out.join(format!("{name}.initrd")), &initrd).map_err(|e| format!("{}: {e}", initrd.display()))?;
    std::fs::write(&line, format!("usrhash={} {cmdline}\n", roothash.trim()))
        .map_err(|e| format!("{}: {e}", line.display()))?;
    let boot = boot_offset(&raw)?;
    execute(
        sandbox(mkosi, tools)
            .args(["mcopy", "-o", "-i"])
            .arg(format!("{}@@{boot}", raw.display()))
            .arg(&initrd)
            .arg(&line)
            .arg("::"),
    )
}

/// Where the Raspberry Pi image's boot A, its second partition, starts, in bytes.
fn boot_offset(raw: &Path) -> Result<u64, String> {
    let partitions = partitions(raw, Arch::Arm64)?.0;
    partitions
        .get(1)
        .filter(|p| p.kind == layout::Kind::Esp && p.label == layout::CARD_LABELS[1])
        .map(|p| p.start)
        .ok_or_else(|| format!("{} has no boot A second", raw.display()))
}

/// A command run in mkosi's tools tree (`mkosi sandbox`), which has mtools, cpio, zstd and kmod:
/// the program and its arguments follow.
pub(crate) fn sandbox(mkosi: &Path, tools: &Path) -> Command {
    let mut command = Command::new(mkosi);
    command.args(["--directory="]).arg(format!("--tools-tree={}", tools.display())).args(["sandbox", "--"]);
    command
}

/// The Rust programs, built for Debian 13 in a container, into the tree at /usr/libexec/wrenway.
fn programs(root: &Path, cache: &Path, tree: &Path, platform: Platform) -> Result<(), String> {
    let dir = match platform {
        Platform::X86_64 => {
            step("building the Rust programs in a Debian 13 container");
            execute(&mut programs_build(root, cache)?)?;
            programs_dir(root)
        }
        Platform::Pi => {
            step("building the Rust programs for arm64 in a Debian 13 container");
            execute(&mut programs_build_arm64(root, cache)?)?;
            programs_dir_arm64(root)
        }
    };
    let libexec = tree.join("usr/libexec/wrenway");
    std::fs::create_dir_all(&libexec).map_err(|e| format!("{}: {e}", libexec.display()))?;
    for program in PROGRAMS {
        let from = dir.join(program);
        std::fs::copy(&from, libexec.join(program)).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    Ok(())
}

/// The command that builds the Rust programs the image ships, in a Debian 13 container, so they
/// link against the image's glibc, into [`programs_dir`]. `lab deploy` builds them with it too, so
/// its programs are the image's.
pub(crate) fn programs_build(root: &Path, cache: &Path) -> Result<Command, String> {
    let mut command = rust_build(root, cache, &root.join("target/trixie"), RUST_IMAGE, |_| ())?;
    for package in PACKAGES {
        command.args(["-p", package]);
    }
    Ok(command)
}

/// The command that builds the Rust programs the Raspberry Pi image ships, for arm64, as
/// [`programs_build`] does for x86-64, into `target/trixie-arm64/`: natively in [`RUST_IMAGE`] on
/// an arm64 host, or cross-compiled in a container of [`CROSS_CONTAINERFILE`] (built first if it
/// isn't there yet) on other hosts. `lab deploy` builds them with it for the lab's Raspberry Pi box.
pub(crate) fn programs_build_arm64(root: &Path, cache: &Path) -> Result<Command, String> {
    let (image, cross) = if cfg!(target_arch = "aarch64") {
        (RUST_IMAGE.to_string(), false)
    } else {
        (container(root, "rust-arm64", CROSS_CONTAINERFILE, "cross-compiles for arm64")?, true)
    };
    let mut command = rust_build(root, cache, &root.join("target/trixie-arm64"), &image, |_| ())?;
    if cross {
        command.args(["--target", "aarch64-unknown-linux-gnu"]);
    }
    for package in PACKAGES {
        command.args(["-p", package]);
    }
    Ok(command)
}

/// The command that builds a plugin's program, the package `package`, for each of `targets`, in a
/// container of [`PLUGIN_CONTAINERFILE`], into [`plugin_program`]. One plugin at a time: Cargo gives
/// packages built together each other's features, and a plugin's bytes would then depend on which others
/// were built with it.
pub(crate) fn plugin_build(root: &Path, cache: &Path, package: &str, targets: &[&str]) -> Result<Command, String> {
    let image = container(root, "rust-musl", PLUGIN_CONTAINERFILE, "builds plugins")?;
    let mut command = rust_build(root, cache, &root.join("target/musl"), &image, |_| ())?;
    command.args(["-p", package]);
    for target in targets {
        command.args(["--target", target]);
    }
    Ok(command)
}

/// Where [`plugin_build`] leaves the program of `package`.
pub(crate) fn plugin_program(root: &Path, package: &str, target: &str) -> PathBuf {
    root.join("target/musl").join(target).join("release").join(package)
}

/// The container image `localhost/wrenway-<name>`, built from `containerfile` if it isn't there yet,
/// and named by a hash of that text too, so a change builds it again. Gives its name.
pub(crate) fn container(root: &Path, name: &str, containerfile: &str, does: &str) -> Result<String, String> {
    let digest = ring::digest::digest(&ring::digest::SHA256, containerfile.as_bytes());
    let hash: String = digest.as_ref()[..6].iter().map(|b| format!("{b:02x}")).collect();
    let image = format!("localhost/wrenway-{name}:{hash}");
    let exists = podman().args(["image", "exists", &image]).stdout(Stdio::null()).status();
    if !exists.is_ok_and(|status| status.success()) {
        step(&format!("building the container that {does} (once)"));
        let dir = root.join("target/image-build").join(name);
        remove(&dir)?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        std::fs::write(dir.join("Containerfile"), containerfile).map_err(|e| format!("{}: {e}", dir.display()))?;
        execute(podman().args(["build", "--quiet", "--tag", &image]).arg(&dir))?;
    }
    Ok(image)
}

/// `cargo build --release` of the checkout in the container image `image`, into `target`, with the
/// crates kept in the cache, and what else `with` gives the container: which packages follow.
pub(crate) fn rust_build(
    root: &Path,
    cache: &Path,
    target: &Path,
    image: &str,
    with: impl FnOnce(&mut Command),
) -> Result<Command, String> {
    let registry = cache.join("cargo-registry");
    for dir in [target, &registry] {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut command = podman();
    command
        .args(["run", "--rm", "--workdir", "/src"])
        .arg("--volume")
        .arg(format!("{}:/src:ro", root.display()))
        .arg("--volume")
        .arg(format!("{}:/target", target.display()))
        .arg("--volume")
        .arg(format!("{}:/usr/local/cargo/registry", registry.display()))
        .args(["--env", "CARGO_PROFILE_RELEASE_STRIP=debuginfo"]);
    with(&mut command);
    command.arg(image).args(["cargo", "build", "--release", "--locked", "--target-dir", "/target"]);
    Ok(command)
}

/// Podman, with its state in the user's own runtime directory, never a lab's nested one (the Wi-Fi
/// lab's, or a second lab's), where it would leave a pause process behind.
pub(crate) fn podman() -> Command {
    let mut podman = Command::new("podman");
    if let Some(runtime) = crate::lab::user_runtime() {
        podman.env("XDG_RUNTIME_DIR", runtime);
    }
    podman
}

/// Where [`programs_build`] leaves the programs.
pub(crate) fn programs_dir(root: &Path) -> PathBuf {
    root.join("target/trixie/release")
}

/// Where [`programs_build_arm64`] leaves the programs.
pub(crate) fn programs_dir_arm64(root: &Path) -> PathBuf {
    if cfg!(target_arch = "aarch64") {
        root.join("target/trixie-arm64/release")
    } else {
        root.join("target/trixie-arm64/aarch64-unknown-linux-gnu/release")
    }
}

/// The web UI, built into static files, into the tree at /usr/share/wrenway/web, with the notices of the
/// Rust programs, built for `target`, added to its own (`notices.rs`).
pub(crate) fn web_ui(root: &Path, tree: &Path, target: &str) -> Result<(), String> {
    step("building the web UI");
    for mut command in web_ui_build(root) {
        execute(&mut command)?;
    }
    let web = tree.join("usr/share/wrenway/web");
    copy_dir(&root.join("web/dist"), &web)?;
    step("adding the Rust programs' third-party notices");
    notices::add_to(root, &web, target)
}

/// The commands that build the web UI into static files, in `web/dist`, one after the other.
pub(crate) fn web_ui_build(root: &Path) -> [Command; 2] {
    let mut install = Command::new(PNPM);
    install.current_dir(root).args(["--dir", "web", "install", "--frozen-lockfile", "--prefer-offline"]);
    let mut build = Command::new(PNPM);
    build.current_dir(root).args(["--dir", "web", "build"]);
    [install, build]
}

/// Puts [`debug_keys`] where the debug image's sshd reads them.
fn authorized_keys(tree: &Path) -> Result<(), String> {
    let dir = tree.join("etc/ssh/authorized_keys.d");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join("root"), debug_keys()?).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The public SSH keys a debug image lets in as root, and no others: the hands-on lab's,
/// which its client holds ([`lab_key`]), and the developer's, when there is one: `WRENWAY_SSH_KEY`
/// names its file, or the first of `~/.ssh/id_{ed25519,ecdsa,rsa}.pub`.
pub(crate) fn debug_keys() -> Result<String, String> {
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
    Ok(text)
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

/// An image's partition table, for its architecture, and its size in bytes.
fn partitions(raw: &Path, arch: Arch) -> Result<(Vec<layout::Partition>, u64), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", raw.display());
    let mut first = vec![0u8; 34 * 512];
    let mut file = std::fs::File::open(raw).map_err(failed)?;
    file.read_exact(&mut first).map_err(failed)?;
    let size = file.metadata().map_err(failed)?.len();
    let partitions = layout::read(&first, arch).map_err(|e| format!("{}: {e}", raw.display()))?;
    Ok((partitions, size))
}

/// Reads the image's partition table, prints it, and checks it is laid out as the install stick, on
/// a 1 GB stick; on the Raspberry Pi, as the card as flashed, with boot A's files, the selector's
/// `autoboot.txt` as the image carries it, and boot B empty. Gives the partitions.
fn check_layout(raw: &Path, platform: Platform) -> Result<Vec<layout::Partition>, String> {
    let (partitions, size) = partitions(raw, platform.arch())?;
    for p in &partitions {
        println!("xtask: image:   {:<11} {:<14} {:>6} MiB  {}", p.kind.to_string(), p.label, p.size >> 20, p.uuid);
    }
    println!("xtask: image:   {} MiB in all", size >> 20);
    let failed = |e: String| format!("{}: {e}", raw.display());
    if platform == Platform::X86_64 {
        layout::check(&partitions, size).map_err(failed)?;
        return Ok(partitions);
    }
    layout::check_card(&partitions).map_err(failed)?;
    let open = |p: &layout::Partition| {
        let file = std::fs::File::open(raw).map_err(|e| e.to_string())?;
        Fat::open(file, p.start).map_err(|e| format!("{}: {e}", p.label))
    };
    let mut boot = open(&partitions[1]).map_err(failed)?;
    let files = boot.files().map_err(failed)?;
    let cmdline = boot.read("cmdline.txt").map_err(failed)?.unwrap_or_default();
    let cmdline = String::from_utf8_lossy(&cmdline);
    println!("xtask: image:   boot A: {}", files.join(", "));
    println!("xtask: image:   cmdline.txt: {}", cmdline.trim_end());
    layout::check_boot(&partitions, &files, &cmdline).map_err(failed)?;

    let template = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../image/raspberry-pi/mkosi.extra/usr/lib/wrenway/selector/autoboot.txt");
    let template = std::fs::read(&template).map_err(|e| format!("{}: {e}", template.display()))?;
    let mut selector = open(&partitions[0]).map_err(failed)?;
    if selector.files().map_err(failed)? != ["autoboot.txt"]
        || selector.read("autoboot.txt").map_err(failed)? != Some(template)
    {
        return Err(failed("the selector doesn't hold autoboot.txt alone, as the image carries it".into()));
    }
    if !open(&partitions[2]).map_err(failed)?.files().map_err(failed)?.is_empty() {
        return Err(failed("boot B isn't empty".into()));
    }
    println!("xtask: image:   the selector holds autoboot.txt, boot B is empty");
    Ok(partitions)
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

pub(crate) fn step(what: &str) {
    println!("xtask: image: {what}");
}

/// Runs a command with its output on the terminal.
pub(crate) fn execute(command: &mut Command) -> Result<(), String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command.stdin(Stdio::null()).status().map_err(|e| format!("can't run {program}: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{program} failed ({status})")) }
}

/// Runs a command, giving what it printed.
pub(crate) fn output(command: &mut Command) -> Result<String, String> {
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

    #[test]
    fn a_kernel_image_without_the_microcode_of_both_makers_is_refused() {
        let both = b"..kernel/x86/microcode/AuthenticAMD.bin..kernel/x86/microcode/GenuineIntel.bin..";

        assert_eq!(check_microcode(both), Ok(()));
        assert_eq!(check_microcode(&both[..45]), Err("it holds no kernel/x86/microcode/GenuineIntel.bin".into()));
    }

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

    /// A program one of the packages gains is shipped, and `wrenway-deployed` binds it too.
    #[test]
    fn every_program_of_the_packages_is_shipped_and_deployed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let metadata = notices::metadata(root, &["--no-deps"]).unwrap();
        let packages = metadata["packages"].as_array().unwrap().iter();
        let targets = packages
            .filter(|p| PACKAGES.contains(&p["name"].as_str().unwrap()))
            .flat_map(|p| p["targets"].as_array().unwrap());
        let mut programs: Vec<&str> =
            targets.filter(|t| t["kind"][0] == "bin").map(|t| t["name"].as_str().unwrap()).collect();
        programs.sort();
        assert_eq!(programs, PROGRAMS);

        let script = "image/mkosi.profiles/debug/mkosi.extra/usr/libexec/wrenway-debug/wrenway-deployed";
        let script = std::fs::read_to_string(root.join(script)).unwrap();
        assert!(script.contains(&format!("\nprograms=\"{}\"\n", PROGRAMS.join(" "))));
    }

    /// A repart definition's settings, its comments left out, but for `except`.
    fn settings(dir: &str, file: &str, except: &[&str]) -> Vec<String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        std::fs::read_to_string(root.join(dir).join("mkosi.repart").join(file))
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with('#') && !except.iter().any(|e| line.starts_with(e)))
            .map(String::from)
            .collect()
    }

    /// Slot A's `/usr` is the first platform's. Its verity hashes are too, but for their size: on the
    /// card they come before `/usr`, so that `/usr` is last and the first boot can grow it, and so are
    /// reserved at the slot's full size in the image, where the stick's are minimized.
    #[test]
    fn the_raspberry_pi_images_slot_a_is_the_first_platforms() {
        let (pi, x86) = (Platform::Pi.config(), Platform::X86_64.config());

        assert_eq!(settings(pi, "11-usr.conf", &[]), settings(x86, "10-usr.conf", &[]));
        let size = ["Minimize=", "SizeMinBytes=", "SizeMaxBytes="];
        assert_eq!(settings(pi, "10-usr-verity.conf", &size), settings(x86, "11-usr-verity.conf", &size));
    }

    /// The package cache is started afresh the next day, or when a file under `image/` changes.
    #[test]
    fn the_package_cache_key_changes_with_the_day_and_the_configuration() {
        let dir = std::env::temp_dir().join(format!("wrenway-package-cache-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("mkosi.conf.d")).unwrap();
        std::fs::write(dir.join("mkosi.conf"), "[Content]\n").unwrap();
        std::fs::write(dir.join("mkosi.conf.d/packages.conf"), "Packages=systemd\n").unwrap();
        let key = package_cache_key(&dir, 1).unwrap();

        assert_eq!(package_cache_key(&dir, 1).unwrap(), key);
        assert_ne!(package_cache_key(&dir, 2).unwrap(), key);
        std::fs::write(dir.join("mkosi.conf.d/packages.conf"), "Packages=systemd udev\n").unwrap();
        assert_ne!(package_cache_key(&dir, 1).unwrap(), key);
        std::fs::remove_dir_all(&dir).unwrap();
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
