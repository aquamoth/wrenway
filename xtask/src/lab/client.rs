//! The lab's client image, built from `lab/client/` with the appliance image's pinned mkosi and
//! tools tree, once. It holds the lab's SSH key (`image::lab_key`), which the debug image lets in.

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command};

use super::{Lab, say};
use crate::image;

/// The client's disk image, built the first time. Delete `target/lab/client/` to build it again,
/// with Debian's newest packages.
pub fn image(lab: &Lab) -> Result<PathBuf, String> {
    let out = lab.state.join("client");
    let name = "wrenway-lab-client";
    let raw = out.join(format!("{name}.raw"));
    if raw.exists() {
        return Ok(raw);
    }
    say("building the client's image with mkosi (once: Debian 13, Xfce and Firefox ESR)");
    let key = image::lab_key()?;
    // The household member's account gets the lab's key from /etc/skel.
    let tree = lab.root.join("target/lab-client-build");
    image::remove(&tree)?;
    let ssh = tree.join("etc/skel/.ssh");
    fs::create_dir_all(&ssh).map_err(|e| format!("{}: {e}", ssh.display()))?;
    for (from, mode) in [(key.clone(), 0o600), (key.with_extension("pub"), 0o644)] {
        let to = ssh.join(from.file_name().expect("a file"));
        fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        fs::set_permissions(&to, fs::Permissions::from_mode(mode)).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", ssh.display()))?;

    let cache = image::cache_dir()?;
    let mkosi = image::mkosi(&cache)?;
    let tools = image::tools_tree(&cache, &mkosi)?;
    image::execute(
        Command::new(&mkosi)
            .arg("--directory")
            .arg(lab.root.join("lab/client"))
            .arg(format!("--tools-tree={}", tools.display()))
            .arg(format!("--output-directory={}", out.display()))
            .arg(format!("--output={name}"))
            .arg(format!("--package-cache-dir={}", cache.join("mkosi-packages").display()))
            .arg(format!("--extra-tree={}", tree.display()))
            .args(["--force", "build"]),
    )?;
    image::remove(&tree)?;
    if !raw.exists() {
        return Err(format!("mkosi made no {}", raw.display()));
    }
    Ok(raw)
}
