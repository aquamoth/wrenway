//! The container's image: built from `crates/behaviour/container/Containerfile`, with the shipped
//! image's package list (`image/mkosi.conf.d/packages.conf`) and files (`image/mkosi.extra/`), and the
//! development key it trusts, as a development build has it. It is tagged by a hash of all of it, so it is built again only when something that goes in changes.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

use crate::podman::podman;

/// The package list, the Containerfile and the files that go in, as found in the repository.
pub(crate) struct Recipe {
    /// The shipped image's packages.
    pub packages: Vec<String>,
    /// Each file of the build context, by its path in it, with its contents.
    files: Vec<(PathBuf, Vec<u8>)>,
}

impl Recipe {
    /// The recipe in the repository at `root`.
    pub fn read(root: &Path) -> Result<Self, String> {
        let list = root.join("image/mkosi.conf.d/packages.conf");
        let text = std::fs::read_to_string(&list).map_err(|e| format!("{}: {e}", list.display()))?;
        let packages = packages(&text);
        if packages.is_empty() {
            return Err(format!("{} lists no packages (Packages=)", list.display()));
        }
        let container = root.join("crates/behaviour/container");
        let mut files = Vec::new();
        for name in ["Containerfile", "ports.conf"] {
            files.push((PathBuf::from(name), read(&container.join(name))?));
        }
        walk(&root.join("image/mkosi.extra"), Path::new("extra"), &mut files)?;
        let public = wrenway_upgrade_file::public_key(&development_key(root)?)?;
        files.push((PathBuf::from("extra/usr/lib/wrenway/upgrade-keys/development.pub"), public.into_bytes()));
        files.sort();
        Ok(Recipe { packages, files })
    }

    /// The image's tag: a hash of the architecture it is built for ([`arch`]), the packages and every
    /// file that goes in.
    pub fn tag(&self) -> String {
        let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
        hash.update(arch().as_bytes());
        hash.update(b"\0");
        hash.update(self.packages.join(" ").as_bytes());
        for (path, contents) in &self.files {
            hash.update(b"\0");
            hash.update(path.to_string_lossy().as_bytes());
            hash.update(b"\0");
            hash.update(&(contents.len() as u64).to_le_bytes());
            hash.update(contents);
        }
        let hex: String = hash.finish().as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect();
        format!("localhost/wrenway-behaviour:{hex}")
    }

    /// Builds the image as `tag`, unless it exists. The first build downloads the base image and
    /// the packages; podman keeps its layers, so a change to the files alone needs no internet.
    pub fn build(&self, tag: &str) -> Result<(), String> {
        if podman(&["image", "exists", tag]).is_ok() {
            return Ok(());
        }
        let context = tempfile::tempdir().map_err(|e| format!("a directory for the image's build: {e}"))?;
        for (path, contents) in &self.files {
            let to = context.path().join(path);
            std::fs::create_dir_all(to.parent().expect("a file in a directory")).map_err(|e| e.to_string())?;
            std::fs::write(&to, contents).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        let packages = format!("PACKAGES={}", self.packages.join(" "));
        // Its output goes to the terminal and the suite's log as it comes.
        let built = crate::podman::command()
            .args(["build", "--arch", arch(), "--tag", tag, "--build-arg", &packages])
            .arg(context.path())
            .stdin(Stdio::null())
            .status()
            .map_err(|e| format!("can't run podman: {e}"))?;
        if built.success() {
            Ok(())
        } else {
            Err(format!(
                "building the container's image failed ({built}); the first build needs the internet, \
                 for the base image and the packages"
            ))
        }
    }
}

/// The development key (PKCS#8), which signs what a development build takes.
pub(crate) fn development_key(root: &Path) -> Result<Vec<u8>, String> {
    let file = root.join("release/development-key.pem");
    let text = String::from_utf8(read(&file)?).map_err(|e| format!("{}: {e}", file.display()))?;
    let key = rcgen::KeyPair::from_pem(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(key.serialize_der())
}

/// The architecture the image is built for, as podman names it: the host's own. The base image is
/// pinned by the digest of its manifest list, and podman takes whatever image of that digest it
/// holds, which is another architecture's once something on the computer pulled that one (the arm64
/// work does): run emulated, the HAL's netlink calls fail there.
fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// The lab's OpenWrt images (#209), each built from `crates/behaviour/openwrt/Containerfile` with
/// `build` as its `BUILD`: `switch`, OpenWrt's x86-64 root filesystem made into its switch build, or
/// `router`, that root filesystem kept whole, OpenWrt's router build, as an access point runs it
/// (#316), or `switch-reader`, the switch build with the packages an adopted one gets (#214). Each is tagged by a hash of that file, so it is built once and kept, and built again only
/// when the file changes. The first build downloads OpenWrt's image; podman keeps it.
pub(crate) fn openwrt(root: &Path, build: &str) -> Result<String, String> {
    let dir = root.join("crates/behaviour/openwrt");
    let recipe = read(&dir.join("Containerfile"))?;
    let digest = ring::digest::digest(&ring::digest::SHA256, &recipe);
    let hex: String = digest.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect();
    let tag = format!("localhost/wrenway-openwrt-{build}:{hex}");
    if podman(&["image", "exists", &tag]).is_ok() {
        return Ok(tag);
    }
    let built = crate::podman::command()
        .args(["build", "--quiet", "--build-arg", &format!("BUILD={build}"), "--tag", &tag])
        .arg(&dir)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("can't run podman: {e}"))?;
    if built.success() {
        Ok(tag)
    } else {
        Err(format!(
            "building the OpenWrt {build}'s image failed ({built}); the first build needs the internet, for OpenWrt's image"
        ))
    }
}

/// The packages an mkosi configuration lists: the values of `Packages=`, on its line and on the
/// indented lines after it.
fn packages(conf: &str) -> Vec<String> {
    let mut packages = Vec::new();
    let mut listing = false;
    for line in conf.lines() {
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(values) = line.strip_prefix("Packages=") {
            listing = true;
            packages.extend(values.split_whitespace().map(String::from));
        } else if listing && line.starts_with(char::is_whitespace) {
            packages.extend(line.split_whitespace().map(String::from));
        } else {
            listing = false;
        }
    }
    packages
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every file under `dir`, as a path under `under`.
fn walk(dir: &Path, under: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<(), String> {
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if path.is_dir() {
            walk(&path, &under.join(entry.file_name()), files)?;
        } else {
            files.push((under.join(entry.file_name()), read(&path)?));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packages_are_those_mkosi_reads_from_packages_and_the_lines_indented_under_it() {
        let conf = "# The shipped packages.\n\
                    [Content]\n\
                    Packages=systemd\n\
                    \x20       dnsmasq-base unbound\n\
                    # a comment between them\n\
                    \n\
                    \x20       nftables\n\
                    Bootable=yes\n\
                    \x20       not-a-package\n";

        assert_eq!(packages(conf), ["systemd", "dnsmasq-base", "unbound", "nftables"]);
    }

    #[test]
    fn the_repositorys_package_list_reads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");

        let recipe = Recipe::read(&root).unwrap();

        assert!(recipe.packages.iter().any(|p| p == "systemd"), "{:?}", recipe.packages);
        assert!(recipe.files.iter().any(|(path, _)| path.ends_with("wrenway-hal.service")));
        assert!(recipe.tag().starts_with("localhost/wrenway-behaviour:"));
    }
}
