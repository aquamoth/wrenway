//! The plugins' store on the disk ([`crate::plugins::STORE`]): what `wrenway-plugins` (`src/bin/`) does
//! in it, as the HAL asks ([`carry_out`]), and what the HAL reads there ([`on_disk`]).
//!
//! What the core hands is a file's path, and that is all that is believed of it. The file is opened
//! once and read as a stream: its signature, that it is the version asked for, and each of its files
//! as it is written are the format's to check (`crates/plugin-file`). A version is unpacked beside where
//! it goes, under a name no version has, and renamed there once all of it is on the disk, so a power cut
//! leaves the whole version or none; what it leaves beside is cleared the next time.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use wrenway_hal::PluginOnDisk;
use wrenway_plugin_file::{
    Manifest, PluginId, Refusal, Trust, Version, manifest_in, open, settings::to_json, verify_folder,
};

use crate::plugins::{DATA, Request, folder};

/// Where a version is unpacked, in its plugin's folder.
const UNPACKING: &str = ".new";

/// Does what the HAL asks in the store `store`, believing the signatures `trust` takes.
pub fn carry_out(store: &Path, request: &Request, trust: &Trust) -> Result<(), Refusal> {
    match request {
        Request::Unpack { id, version, file, keep } => {
            let own = store.join(id.as_str());
            let unpacked = unpack(store, id, version, file, trust);
            if unpacked.is_err() {
                // Nothing is left of a plugin that isn't there: only an empty folder goes.
                let _ = fs::remove_dir(&own);
            }
            unpacked?;
            delete_others(&own, &[Some(version), keep.as_ref()])
        }
        Request::Check { id, version } => verify_folder(&folder(store, id, version), id, version, trust).map(drop),
        Request::Erase { id } => {
            delete(&store.join(id.as_str()))?;
            sync(store)
        }
    }
}

fn unpack(store: &Path, id: &PluginId, version: &Version, file: &Path, trust: &Trust) -> Result<(), Refusal> {
    let own = store.join(id.as_str());
    let unpacking = own.join(UNPACKING);
    delete(&unpacking)?;
    let plain = plain_file(file).map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidInput => Refusal::Unreadable(e.to_string()),
        _ => Refusal::Failed(format!("{}: {e}", file.display())),
    })?;
    let opened = open(plain, id, version, trust)?;
    // The program is root, whom the disk lets into what is kept for the core.
    if free_bytes(store).is_some_and(|free| opened.manifest().unpacked() > free) {
        return Err(Refusal::NoSpace);
    }
    fs::create_dir_all(&own).map_err(failed)?;
    opened.unpack_into(&unpacking)?;
    let there = folder(store, id, version);
    // The version is there already only when it was found damaged.
    delete(&there)?;
    fs::rename(&unpacking, &there).map_err(failed)?;
    sync(&own)?;
    sync(store)
}

/// The file the core names: a plain one, itself and no link to it, whatever the core puts there;
/// refused as invalid input otherwise.
pub fn plain_file(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    // Not waiting, should it be a pipe.
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let refused = |why| std::io::Error::new(std::io::ErrorKind::InvalidInput, why);
    let file = fs::File::options().read(true).custom_flags(flags).open(path).map_err(|e| match e.raw_os_error() {
        Some(libc::ELOOP) => refused("it is a link"),
        _ => e,
    })?;
    match file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(refused("it isn't a plain file")),
    }
}

/// Deletes what is in `own`, a plugin's folder, but the versions `but`.
fn delete_others(own: &Path, but: &[Option<&Version>]) -> Result<(), Refusal> {
    for entry in fs::read_dir(own).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        let name = entry.file_name();
        if !but.iter().flatten().any(|version| name == version.as_str()) {
            delete(&entry.path())?;
        }
    }
    sync(own)
}

/// Deletes the folder `path` and all in it, if it is there.
fn delete(path: &Path) -> Result<(), Refusal> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(failed(e)),
        _ => Ok(()),
    }
}

/// What was made or deleted in the folder `path` is on the disk.
fn sync(path: &Path) -> Result<(), Refusal> {
    fs::File::open(path).and_then(|folder| folder.sync_all()).map_err(failed)
}

fn failed(e: io::Error) -> Refusal {
    match e.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Refusal::NoSpace,
        _ => Refusal::Failed(e.to_string()),
    }
}

/// The versions in the store `store` whose signature stands, by plugin, each as its manifest says it,
/// oldest first. Whether the files are as the manifest says is checked before one runs
/// ([`Request::Check`]). No store holds none.
pub fn on_disk(store: &Path, trust: &Trust) -> BTreeMap<PluginId, Vec<PluginOnDisk>> {
    let mut plugins = BTreeMap::new();
    for (id, own) in named::<PluginId>(store) {
        let mut versions = named::<Version>(&own);
        versions.sort_by(|(a, _), (b, _)| a.cmp(b));
        let versions: Vec<PluginOnDisk> = versions
            .into_iter()
            .filter_map(|(version, folder)| match manifest_in(&folder, &id, &version, trust) {
                Ok(manifest) => Some(listed(manifest)),
                Err(why) => {
                    tracing::warn!("the plugin {id} {version} on the disk {why}");
                    None
                }
            })
            .collect();
        if !versions.is_empty() {
            plugins.insert(id, versions);
        }
    }
    plugins
}

/// The plugins that keep something in the folder `states`, whether or not a version of theirs is there.
pub fn with_data(states: &Path) -> BTreeSet<PluginId> {
    let entries = fs::read_dir(states).into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().to_str()?.strip_prefix(DATA)?.parse().ok()).collect()
}

/// Each entry of `folder` whose name reads as a `T`, with its path.
fn named<T: std::str::FromStr>(folder: &Path) -> Vec<(T, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(|entry| Some((entry.file_name().to_str()?.parse().ok()?, entry.path()))).collect()
}

fn listed(manifest: Manifest) -> PluginOnDisk {
    PluginOnDisk {
        version: manifest.version.to_string(),
        interface: manifest.interface,
        needs: serde_json::to_value(&manifest.needs).expect("needs always serialize"),
        settings: to_json(&manifest.settings),
        name: manifest.name,
        summary: manifest.summary,
    }
}

/// The bytes free on the disk `path` is on for one that isn't root, so without what is kept for the core.
pub fn free_bytes(path: &Path) -> Option<u64> {
    let disk = rustix::fs::statvfs(path).ok()?;
    Some(room(disk.f_bavail.saturating_mul(disk.f_frsize), disk.f_favail, disk.f_files))
}

/// The room there is with `bytes` free and `inodes` of `all`: none once fewer than 5% of the inodes are
/// left. ext4 keeps blocks for the core and none of its inodes, so a plugin that makes many small files
/// could otherwise take the last. A file system that counts no inodes has `all` 0.
fn room(bytes: u64, inodes: u64, all: u64) -> u64 {
    if inodes < all / 20 { 0 } else { bytes }
}

#[cfg(test)]
mod tests {
    use wrenway_plugin_file::{FAST, PROGRAM, Platform, ROOT, Source, pack};
    use wrenway_upgrade_file::{new_key, public_key};

    use super::*;

    /// A store, the key it takes, and plugin files made with it.
    struct Bench {
        dir: tempfile::TempDir,
        key: Vec<u8>,
        trust: Trust,
    }

    fn id(id: &str) -> PluginId {
        id.parse().unwrap()
    }

    fn version(version: &str) -> Version {
        version.parse().unwrap()
    }

    impl Bench {
        fn new() -> Self {
            let key = new_key();
            let trust = Trust { signers: None, keys: vec![public_key(&key).unwrap()] };
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir(dir.path().join("store")).unwrap();
            Bench { dir, key, trust }
        }

        fn store(&self) -> PathBuf {
            self.dir.path().join("store")
        }

        /// The plugin file of `plugin` at `at`, signed with `key`.
        fn file(&self, plugin: &str, at: &str, key: &[u8]) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let build = tempfile::tempdir().unwrap();
            let program = build.path().join(PROGRAM);
            fs::write(&program, format!("{plugin} {at}")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let source = serde_json::json!({
                "id": plugin, "name": "Example", "summary": "Says hello.", "interface": 1,
                "settings": [{ "name": "greeting", "label": "Greeting", "kind": "text", "default": "Hello" }],
            });
            let source = Source::read(source.to_string().as_bytes()).unwrap();
            let file = self.dir.path().join(format!("{plugin}-{at}.file"));
            let to = fs::File::create(&file).unwrap();
            pack(&source, &version(at), Platform::here(), build.path(), key, b"", FAST, to).unwrap();
            file
        }

        fn unpack_from(&self, file: PathBuf, plugin: &str, at: &str, keep: Option<&str>) -> Result<(), Refusal> {
            let keep = keep.map(version);
            let request = Request::Unpack { id: id(plugin), version: version(at), file, keep };
            carry_out(&self.store(), &request, &self.trust)
        }

        fn unpack(&self, plugin: &str, at: &str, keep: Option<&str>) -> Result<(), Refusal> {
            self.unpack_from(self.file(plugin, at, &self.key), plugin, at, keep)
        }

        fn check(&self, plugin: &str, at: &str) -> Result<(), Refusal> {
            carry_out(&self.store(), &Request::Check { id: id(plugin), version: version(at) }, &self.trust)
        }

        /// Everything in `plugin`'s folder.
        fn versions(&self, plugin: &str) -> Vec<String> {
            let entries = fs::read_dir(self.store().join(plugin)).into_iter().flatten();
            let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }

    #[test]
    fn a_version_unpacked_is_checked_and_listed_as_its_manifest_says() {
        let bench = Bench::new();
        bench.unpack("example", "1.0.0", None).unwrap();

        bench.check("example", "1.0.0").unwrap();
        let listed = on_disk(&bench.store(), &bench.trust);
        let [on] = &listed[&id("example")][..] else { panic!("{listed:?}") };
        assert_eq!((on.version.as_str(), on.interface, on.name.as_str()), ("1.0.0", 1, "Example"));
        assert_eq!(on.settings[0]["name"], "greeting");
    }

    #[test]
    fn unpacking_a_version_deletes_the_others_but_the_one_that_runs_and_no_other_plugins() {
        let bench = Bench::new();
        bench.unpack("other", "1.0.0", None).unwrap();
        for at in ["1.0.0", "1.1.0", "1.10.0"] {
            bench.unpack("example", at, Some("1.1.0")).unwrap();
        }

        assert_eq!(bench.versions("example"), ["1.1.0", "1.10.0"]);
        assert_eq!(bench.versions("other"), ["1.0.0"]);
        let listed = on_disk(&bench.store(), &bench.trust);
        let versions: Vec<_> = listed[&id("example")].iter().map(|on| on.version.as_str()).collect();
        assert_eq!(versions, ["1.1.0", "1.10.0"], "oldest first");
    }

    #[test]
    fn a_refused_file_leaves_nothing_and_what_was_there_stays() {
        let bench = Bench::new();
        let strangers = bench.file("example", "1.0.0", &new_key());
        assert_eq!(bench.unpack_from(strangers, "example", "1.0.0", None), Err(Refusal::NotSigned));
        assert_eq!(fs::read_dir(bench.store()).unwrap().count(), 0, "not even its folder");

        bench.unpack("example", "1.0.0", None).unwrap();
        let others = bench.file("other", "1.1.0", &bench.key);
        let refused = bench.unpack_from(others, "example", "1.1.0", None);
        assert!(matches!(refused, Err(Refusal::AnotherPlugin(_))), "{refused:?}");
        assert_eq!(bench.versions("example"), ["1.0.0"], "the versions before are deleted once a new one is there");
    }

    #[test]
    fn a_damaged_version_is_found_out_and_unpacked_again_in_its_place() {
        let bench = Bench::new();
        bench.unpack("example", "1.0.0", None).unwrap();
        let program = folder(&bench.store(), &id("example"), &version("1.0.0")).join(ROOT).join(PROGRAM);
        fs::write(&program, "example 6.6.6").unwrap();
        assert!(matches!(bench.check("example", "1.0.0"), Err(Refusal::Damaged(_))));

        bench.unpack("example", "1.0.0", Some("1.0.0")).unwrap();
        bench.check("example", "1.0.0").unwrap();
        assert_eq!(bench.versions("example"), ["1.0.0"]);
    }

    #[test]
    fn what_a_power_cut_left_half_unpacked_is_cleared_and_never_listed() {
        let bench = Bench::new();
        let half = bench.store().join("example").join(UNPACKING);
        fs::create_dir_all(half.join(ROOT)).unwrap();
        assert_eq!(on_disk(&bench.store(), &bench.trust), BTreeMap::new());

        bench.unpack("example", "1.0.0", None).unwrap();
        assert_eq!(bench.versions("example"), ["1.0.0"]);
    }

    #[test]
    fn a_link_a_folder_and_a_pipe_are_no_plugin_file_and_a_missing_one_may_come() {
        let bench = Bench::new();
        let link = bench.dir.path().join("link");
        std::os::unix::fs::symlink(bench.file("example", "1.0.0", &bench.key), &link).unwrap();
        let pipe = bench.dir.path().join("pipe");
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());

        for no_file in [link, bench.store(), pipe] {
            let refused = bench.unpack_from(no_file, "example", "1.0.0", None);
            assert!(matches!(refused, Err(Refusal::Unreadable(_))), "{refused:?}");
        }
        let refused = bench.unpack_from(bench.dir.path().join("none"), "example", "1.0.0", None);
        assert!(matches!(refused, Err(Refusal::Failed(_))), "{refused:?}");
    }

    #[test]
    fn a_plugin_that_kept_something_is_known_by_its_folder_alone() {
        let states = tempfile::tempdir().unwrap();
        for name in ["wrenway-plugin-example", "wrenway-plugins", "wrenway-plugin-.x", "misc"] {
            fs::create_dir(states.path().join(name)).unwrap();
        }
        assert_eq!(with_data(states.path()), [id("example")].into());
    }

    #[test]
    fn a_disk_with_few_inodes_left_is_full_whatever_bytes_it_has() {
        assert_eq!(room(1 << 30, 6553, 131_072), 1 << 30);
        assert_eq!(room(1 << 30, 6552, 131_072), 0);
        assert_eq!(room(1 << 30, 0, 0), 1 << 30, "a file system that counts none, as btrfs");
    }

    #[test]
    fn erasing_a_plugin_deletes_its_versions_and_one_that_isnt_there_does_no_harm() {
        let bench = Bench::new();
        bench.unpack("example", "1.0.0", None).unwrap();
        bench.unpack("other", "1.0.0", None).unwrap();

        for _ in 0..2 {
            carry_out(&bench.store(), &Request::Erase { id: id("example") }, &bench.trust).unwrap();
        }
        assert_eq!(on_disk(&bench.store(), &bench.trust).into_keys().collect::<Vec<_>>(), [id("other")]);
    }
}
