//! `cargo xtask image --ea7500 [--debug]`: the image for a Linksys EA7500 v2, OpenWrt with Wrenway in it
//! (`docs/development/openwrt.md`), into `target/image/wrenway-ea7500-<profile>-{factory,sysupgrade}.bin`.
//!
//! 1. The Rust programs, for its 32-bit MIPS processor, with OpenWrt's own C compiler and musl; Rust has no
//!    standard library built for it, so that is built too. And the web UI.
//! 2. OpenWrt's image builder puts them, the files of `image/openwrt/files/` and the packages of
//!    `image/openwrt/packages.txt` on OpenWrt's own packages for the box.
//!
//! All of it runs in a Debian 13 container (rootless podman). OpenWrt's compiler and image builder are
//! fetched once, by their hashes, into `~/.cache/wrenway/openwrt/`.
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use crate::{
    image::{self, execute, step},
    plugin::downloads,
};

/// The release of OpenWrt the image is of, and where it is published.
const RELEASE: &str = "25.12.7";
const FROM: &str = "https://downloads.openwrt.org/releases/25.12.7/targets/ramips/mt7621";

/// OpenWrt's compiler for the box's processor, and its image builder: each file's name and SHA-256, as
/// `sha256sums` lists it there.
const TOOLCHAIN: (&str, &str) = (
    "openwrt-toolchain-25.12.7-ramips-mt7621_gcc-14.3.0_musl.Linux-x86_64.tar.zst",
    "dcedd8bae6d73a4ae46530097cb97789a711a1b598473545c2fbb7521301a0e7",
);
const BUILDER: (&str, &str) = (
    "openwrt-imagebuilder-25.12.7-ramips-mt7621.Linux-x86_64.tar.zst",
    "942550b7cbc6bb891701e2c1bac2861515b0b3364df49c5af2466659b496bd3a",
);

/// The box, as the image builder names it.
const PROFILE: &str = "linksys_ea7500-v2";

const TARGET: &str = "mipsel-unknown-linux-musl";

/// The programs the image ships: the upgrade's, the install's and the plugins' are for Debian boxes.
const PROGRAMS: [&str; 3] = ["wrenway-core", "wrenway-debian-hal", "wrenway-mdns"];

/// The container it is all built in: [`image::RUST_IMAGE`] with the standard library's source, and what
/// the image builder runs.
fn containerfile() -> String {
    format!(
        "FROM {}\n\
         RUN apt-get update -q \\\n \
         && apt-get install -y -q --no-install-recommends bzip2 ca-certificates file g++ gawk git \\\n    \
         libncurses-dev make patch perl python3 rsync unzip wget xz-utils zstd \\\n \
         && rm -rf /var/lib/apt/lists/* \\\n \
         && rustup component add rust-src\n",
        image::RUST_IMAGE
    )
}

/// Builds the image. Gives the file a router with OpenWrt or Wrenway on it takes; the one its factory
/// firmware takes is beside it.
pub(crate) fn build(root: &Path, debug: bool) -> Result<PathBuf, String> {
    let cache = image::cache_dir()?.join("openwrt");
    let container = image::container(root, "openwrt", &containerfile(), "builds the OpenWrt image")?;
    // The image builder works in its own folder, so two builds take turns.
    fs::create_dir_all(&cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    let lock = fs::File::create(cache.join("lock")).map_err(|e| format!("{}: {e}", cache.display()))?;
    if lock.try_lock().is_err() {
        step("waiting for another build of an OpenWrt image to finish");
        lock.lock().map_err(|e| format!("{}: {e}", cache.display()))?;
    }
    let toolchain = unpacked(&cache, &container, TOOLCHAIN)?;
    let builder = unpacked(&cache, &container, BUILDER)?;

    let profile = if debug { "debug" } else { "shipped" };
    let tree = root.join("target/image-build").join(format!("ea7500-{profile}"));
    image::remove(&tree)?;
    let files = tree.join("files");
    let ours = root.join("image/openwrt");
    image::copy_dir(&ours.join("files"), &files)?;
    let closed = files.join("usr/lib/wrenway/closed.nft");
    copy(&root.join("image/image.extra/etc/nftables.conf"), &closed)?;
    if debug {
        image::copy_dir(&ours.join("debug"), &files)?;
        let keys = files.join("etc/dropbear/authorized_keys");
        fs::create_dir_all(keys.parent().expect("a folder")).map_err(|e| format!("{}: {e}", keys.display()))?;
        fs::write(&keys, image::debug_keys()?).map_err(|e| format!("{}: {e}", keys.display()))?;
    }
    programs(root, &container, &toolchain, &files)?;
    image::web_ui(root, &files, TARGET)?;

    step("building the image with OpenWrt's image builder");
    let listed = |name: &str| {
        let file = ours.join(name);
        fs::read_to_string(&file).map(|text| words(&text)).map_err(|e| format!("{}: {e}", file.display()))
    };
    let out = tree.join("out");
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut make = run_in(&container, &[(&builder, "/builder"), (&files, "/files:ro"), (&out, "/out")]);
    make.args(["make", "--directory=/builder", "image", "FILES=/files", "BIN_DIR=/out"])
        .arg(format!("PROFILE={PROFILE}"))
        .arg(format!("PACKAGES={}", listed("packages.txt")?))
        .arg(format!("DISABLED_SERVICES={}", listed("services-off.txt")?));
    execute(&mut make)?;

    let images = root.join("target/image");
    fs::create_dir_all(&images).map_err(|e| format!("{}: {e}", images.display()))?;
    let [_, sysupgrade] = ["factory", "sysupgrade"].map(|kind| {
        let built = out.join(format!("openwrt-{RELEASE}-ramips-mt7621-{PROFILE}-squashfs-{kind}.bin"));
        let image = images.join(format!("wrenway-ea7500-{profile}-{kind}.bin"));
        copy(&built, &image).map(|()| image)
    });
    sysupgrade
}

/// The Rust programs, stripped, into `files` at /usr/libexec/wrenway.
fn programs(root: &Path, container: &str, toolchain: &Path, files: &Path) -> Result<(), String> {
    step("building the Rust programs for MIPS, and Rust's standard library with them");
    let target = root.join("target/openwrt");
    // The folder in it is named by its compiler's version.
    let tools = fs::read_dir(toolchain)
        .map_err(|e| format!("{}: {e}", toolchain.display()))?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .find(|name| name.starts_with("toolchain-"))
        .ok_or_else(|| format!("{} has no toolchain", toolchain.display()))?;
    let bin = format!("/toolchain/{tools}/bin/mipsel-openwrt-linux-musl");
    let mut cargo = image::rust_build(root, &image::cache_dir()?, &target, container, |podman| {
        podman.arg("--volume").arg(format!("{}:/toolchain:ro", toolchain.display()));
        for (name, value) in [
            ("STAGING_DIR", format!("/toolchain/{tools}")),
            ("CC_mipsel_unknown_linux_musl", format!("{bin}-gcc")),
            ("AR_mipsel_unknown_linux_musl", format!("{bin}-ar")),
            ("CARGO_TARGET_MIPSEL_UNKNOWN_LINUX_MUSL_LINKER", format!("{bin}-gcc")),
            // For `-Z build-std` on the release of Rust everything else is built with.
            ("RUSTC_BOOTSTRAP", "1".into()),
        ] {
            podman.arg("--env").arg(format!("{name}={value}"));
        }
    })?;
    cargo.args(["-Z", "build-std=std,panic_abort", "--target", TARGET]);
    for package in image::PACKAGES {
        cargo.args(["-p", package]);
    }
    for program in PROGRAMS {
        cargo.args(["--bin", program]);
    }
    execute(&mut cargo)?;

    let libexec = files.join("usr/libexec/wrenway");
    fs::create_dir_all(&libexec).map_err(|e| format!("{}: {e}", libexec.display()))?;
    let built = target.join(TARGET).join("release");
    for program in PROGRAMS {
        let mounts = [(toolchain, "/toolchain:ro"), (&built, "/built:ro"), (&libexec, "/stripped")];
        let mut strip = run_in(container, &mounts);
        strip
            .arg(format!("{bin}-strip"))
            .arg("-o")
            .arg(format!("/stripped/{program}"))
            .arg(format!("/built/{program}"));
        execute(&mut strip)?;
    }
    Ok(())
}

/// What `archive` holds, in a folder of the cache named by its hash: fetched and unpacked the first time.
fn unpacked(cache: &Path, container: &str, (name, sha256): (&str, &str)) -> Result<PathBuf, String> {
    let dir = cache.join(&sha256[..16]);
    if dir.exists() {
        return Ok(dir);
    }
    let archives = cache.join("archives");
    let archive = downloads::fetch(&format!("{FROM}/{name}"), sha256, &archives)?;
    step(&format!("unpacking {name}"));
    let partial = cache.join(format!("{}.{}.partial", &sha256[..16], std::process::id()));
    image::remove(&partial)?;
    fs::create_dir_all(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    let mut tar = run_in(container, &[(&archives, "/archives:ro"), (&partial, "/into")]);
    tar.args(["tar", "--extract", "--zstd", "--strip-components=1", "--no-same-owner", "--directory=/into"]);
    execute(tar.arg(format!("--file=/archives/{sha256}")))?;
    fs::rename(&partial, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Unpacked, the archive is no use.
    let _ = fs::remove_file(archive);
    Ok(dir)
}

/// `podman run` in `container`, with `mounts`: a folder, and where it is there. What to run follows.
fn run_in(container: &str, mounts: &[(&Path, &str)]) -> Command {
    let mut podman = image::podman();
    podman.args(["run", "--rm"]);
    for (from, to) in mounts {
        podman.arg("--volume").arg(format!("{}:{to}", from.display()));
    }
    podman.arg(container);
    podman
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fs::copy(from, to).map(|_| ()).map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
}

/// The words of a list with one entry a line and comments after `#`, in one line.
fn words(text: &str) -> String {
    let words = text.lines().filter_map(|line| line.split('#').next()).flat_map(str::split_whitespace);
    words.collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_its_words_without_the_comments() {
        assert_eq!(words("# The HAL's tools.\nip-full\n\n-iw # not this one\n"), "ip-full -iw");
    }
}
