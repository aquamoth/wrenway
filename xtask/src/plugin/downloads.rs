//! The third-party programs a plugin brings: `downloads.json` in its folder lists archives, each by its
//! address and SHA-256 for each platform, and which of its members go into the plugin
//! (`docs/development/plugins.md`). An archive is fetched once, and kept by its hash in
//! `~/.cache/wrenway/plugin-downloads/`.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Component, Path},
    process::Command,
};

use serde::Deserialize;
use wrenway_plugin_file::Platform;
use wrenway_upgrade_file::Sha256;

use crate::image;

/// The list, in a plugin's folder.
const FILE: &str = "downloads.json";

/// One third-party program, or several from one archive.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Download {
    /// Its name and version, as the plugin's third-party notices have it: `Example Tool 1.2.0 (MIT)`.
    pub name: String,
    /// The file with its licence's text, in the plugin's folder.
    licence: String,
    #[serde(rename = "x86-64")]
    x86_64: Archive,
    arm64: Archive,
}

/// Where a platform's build of it is.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    /// A tar archive, compressed in any way `tar` knows by itself.
    url: String,
    /// As lowercase hex.
    sha256: String,
    /// The members to take, each with its path in the plugin's root folder.
    take: BTreeMap<String, String>,
}

/// What `downloads.json` in the plugin's `folder` lists, nothing when there is none.
pub fn read(folder: &Path) -> Result<Vec<Download>, String> {
    let file = folder.join(FILE);
    let failed = |e: String| format!("{}: {e}", file.display());
    if !file.exists() {
        return Ok(Vec::new());
    }
    let bytes = fs::read(&file).map_err(|e| failed(e.to_string()))?;
    let downloads: Vec<Download> = serde_json::from_slice(&bytes).map_err(|e| failed(e.to_string()))?;
    for download in &downloads {
        for archive in [&download.x86_64, &download.arm64] {
            archive.check().map_err(|e| failed(format!("{}: {e}", download.name)))?;
        }
    }
    Ok(downloads)
}

impl Download {
    /// Its licence's text.
    pub fn licence_text(&self, folder: &Path) -> Result<String, String> {
        let file = folder.join(&self.licence);
        fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// Fetches it for `platform`, unless `cache` has it, and puts what is taken of it into `root`, the
    /// plugin's root folder. The archive is unpacked in `beside`, which goes again.
    pub fn take(&self, platform: Platform, cache: &Path, beside: &Path, root: &Path) -> Result<(), String> {
        let archive = if platform == Platform::Arm64 { &self.arm64 } else { &self.x86_64 };
        archive.take(cache, beside, root).map_err(|e| format!("{}: {e}", self.name))
    }
}

impl Archive {
    fn check(&self) -> Result<(), String> {
        if !self.url.starts_with("https://") {
            return Err(format!("{} isn't an https address", self.url));
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(format!("{:?} is no SHA-256", self.sha256));
        }
        // Both name files under folders of this command's own.
        let plain = |path: &str| Path::new(path).components().all(|c| matches!(c, Component::Normal(_)));
        if let Some(path) = self.take.iter().flat_map(|(from, to)| [from, to]).find(|p| p.is_empty() || !plain(p)) {
            return Err(format!("{path:?} is no plain path"));
        }
        if self.take.is_empty() {
            return Err("nothing is taken of it".into());
        }
        Ok(())
    }

    fn take(&self, cache: &Path, beside: &Path, root: &Path) -> Result<(), String> {
        let file = self.fetch(&cache.join("plugin-downloads"))?;
        image::remove(beside)?;
        fs::create_dir_all(beside).map_err(|e| format!("{}: {e}", beside.display()))?;
        let mut tar = Command::new("tar");
        tar.arg("--extract").arg("--file").arg(&file).arg("--directory").arg(beside);
        image::execute(tar.args(["--no-same-owner", "--"]).args(self.take.keys()))?;
        for (member, path) in &self.take {
            let (from, to) = (beside.join(member), root.join(path));
            // Not a link, which `copy` would follow.
            if !fs::symlink_metadata(&from).is_ok_and(|m| m.is_file()) {
                return Err(format!("{member} isn't a file in {}", self.url));
            }
            if to.exists() {
                return Err(format!("the plugin has {path} already"));
            }
            fs::create_dir_all(to.parent().expect("a folder")).map_err(|e| format!("{path}: {e}"))?;
            fs::copy(&from, &to).map_err(|e| format!("{path}: {e}"))?;
        }
        image::remove(beside)
    }

    /// The archive, in the folder `kept`, where it is named by its hash, which is checked every time.
    fn fetch(&self, kept: &Path) -> Result<std::path::PathBuf, String> {
        let file = kept.join(&self.sha256);
        if file.exists() && hash(&file)?.1 == self.sha256 {
            return Ok(file);
        }
        println!("xtask: plugin: fetching {}", self.url);
        fs::create_dir_all(kept).map_err(|e| format!("{}: {e}", kept.display()))?;
        let partial = kept.join(format!("{}.{}.partial", self.sha256, std::process::id()));
        let fetched = image::execute(
            Command::new("curl")
                .args(["--fail", "--silent", "--show-error", "--location", "--proto-redir", "=https"])
                .args(["--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60"])
                .args(["--retry", "3", "--output"])
                .arg(&partial)
                .arg("--")
                .arg(&self.url),
        )
        .and_then(|()| match hash(&partial)?.1 {
            sha256 if sha256 == self.sha256 => {
                fs::rename(&partial, &file).map_err(|e| format!("{}: {e}", file.display()))
            }
            sha256 => Err(format!("{} has SHA-256 {sha256}, not {}", self.url, self.sha256)),
        });
        let _ = fs::remove_file(&partial);
        fetched.map(|()| file)
    }
}

/// The size of `file` in bytes, and its SHA-256 as lowercase hex.
pub fn hash(file: &Path) -> Result<(u64, String), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut from = File::open(file).map_err(failed)?;
    let (mut sha256, mut size, mut buffer) = (Sha256::default(), 0, vec![0; 1 << 20]);
    loop {
        match from.read(&mut buffer).map_err(failed)? {
            0 => return Ok((size, sha256.finish())),
            read => {
                sha256.update(&buffer[..read]);
                size += read as u64;
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A folder with `tool.tgz`, an archive of `tool-1.0/{tool,LICENSE,link}`, whose `tool` is a program.
    fn upstream() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("tool-1.0");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("tool"), "a program").unwrap();
        fs::set_permissions(folder.join("tool"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(folder.join("LICENSE"), "do as you like").unwrap();
        std::os::unix::fs::symlink("/etc/hostname", folder.join("link")).unwrap();
        let mut tar = Command::new("tar");
        tar.args(["--create", "--gzip", "--file"]).arg(dir.path().join("tool.tgz")).arg("--directory").arg(dir.path());
        assert!(tar.arg("tool-1.0").status().unwrap().success());
        dir
    }

    fn archive(upstream: &Path, take: &[(&str, &str)]) -> Archive {
        let file = upstream.join("tool.tgz");
        Archive {
            url: format!("file://{}", file.display()),
            sha256: hash(&file).unwrap().1,
            take: take.iter().map(|(from, to)| (from.to_string(), to.to_string())).collect(),
        }
    }

    #[test]
    fn the_members_named_go_into_the_plugin_with_their_modes() {
        let (upstream, dir) = (upstream(), tempfile::tempdir().unwrap());
        let (cache, beside, root) = (dir.path().join("cache"), dir.path().join("beside"), dir.path().join("root"));
        fs::create_dir(&root).unwrap();
        let taken = archive(upstream.path(), &[("tool-1.0/tool", "tool"), ("tool-1.0/LICENSE", "words/licence")]);
        taken.take(&cache, &beside, &root).unwrap();

        assert_eq!(fs::read_to_string(root.join("tool")).unwrap(), "a program");
        assert_eq!(fs::read_to_string(root.join("words/licence")).unwrap(), "do as you like");
        let runs = |path: &str| fs::metadata(root.join(path)).unwrap().permissions().mode() & 0o111 != 0;
        assert!(runs("tool") && !runs("words/licence"));
        assert!(!beside.exists());

        assert!(taken.take(&cache, &beside, &root).unwrap_err().contains("already"), "nothing is replaced");

        // It is kept: the address isn't asked again.
        fs::remove_file(upstream.path().join("tool.tgz")).unwrap();
        fs::remove_file(root.join("tool")).unwrap();
        fs::remove_dir_all(root.join("words")).unwrap();
        taken.take(&cache, &beside, &root).unwrap();
    }

    #[test]
    fn an_archive_with_another_hash_isnt_used_nor_kept() {
        let (upstream, dir) = (upstream(), tempfile::tempdir().unwrap());
        let mut other = archive(upstream.path(), &[("tool-1.0/tool", "tool")]);
        other.sha256 = "0".repeat(64);
        assert!(other.fetch(dir.path()).unwrap_err().contains("has SHA-256"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_link_or_a_member_that_isnt_there_fails() {
        let (upstream, dir) = (upstream(), tempfile::tempdir().unwrap());
        let take = |member| {
            let root = dir.path().join("root");
            archive(upstream.path(), &[(member, "tool")]).take(dir.path(), &dir.path().join("beside"), &root)
        };
        assert!(take("tool-1.0/link").unwrap_err().contains("isn't a file"));
        assert!(take("tool-1.0").unwrap_err().contains("isn't a file"));
        assert!(take("tool-1.0/other").is_err());
    }

    #[test]
    fn the_list_is_read_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read(dir.path()).unwrap().is_empty(), "a plugin that brings nothing");

        let list = |url: &str, sha256: &str, to: &str| {
            let archive = serde_json::json!({ "url": url, "sha256": sha256, "take": { "tool-1.0/tool": to } });
            let tool =
                serde_json::json!({ "name": "Tool 1.0", "licence": "tool.txt", "x86-64": archive, "arm64": archive });
            fs::write(dir.path().join(FILE), serde_json::json!([tool]).to_string()).unwrap();
            read(dir.path())
        };
        let (url, sha256) = ("https://example.com/tool.tgz", "0a".repeat(32));
        let read = list(url, &sha256, "tool").unwrap();
        fs::write(dir.path().join("tool.txt"), "The Tool Licence").unwrap();
        assert_eq!(read[0].licence_text(dir.path()).unwrap(), "The Tool Licence");
        assert!(list("http://example.com/tool.tgz", &sha256, "tool").is_err());
        assert!(list(url, "0A", "tool").is_err());
        for path in ["", "../tool", "/tool", "./tool"] {
            assert!(list(url, &sha256, path).is_err(), "{path:?}");
        }
    }
}
