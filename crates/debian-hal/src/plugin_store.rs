//! The plugins' store on the disk ([`crate::plugins::STORE`]): what `wrenway-plugins` (`src/bin/`) does
//! in it, as the HAL asks ([`carry_out`]), and what the HAL reads there ([`on_disk`]).
//!
//! It also saves what a plugin keeps into a file of the core's and puts it back, for a backup
//! ([`save`], [`restore`]).
//!
//! What the core hands is a file's path, and that is all that is believed of it. The file is opened
//! once and read as a stream: its signature, that it is the version asked for, and each of its files
//! as it is written are the format's to check (`crates/plugin-file`). A version is unpacked beside where
//! it goes, under a name no version has, and renamed there once all of it is on the disk, so a power cut
//! leaves the whole version or none; what it leaves beside is cleared the next time.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

use wrenway_hal::PluginOnDisk;
use wrenway_plugin_file::{
    Manifest, PluginId, Refusal, Trust, Version, manifest_in, open, settings::to_json, verify_folder,
};

use crate::plugins::{DATA, Request, folder};

/// Where a version is unpacked, in its plugin's folder.
const UNPACKING: &str = ".new";

/// Does what the HAL asks in the store `store`, believing the signatures `trust` takes. What the plugins
/// keep is in `states`.
pub fn carry_out(store: &Path, states: &Path, request: &Request, trust: &Trust) -> Result<(), Refusal> {
    match request {
        Request::Save { id, to } => save(&states.join(format!("{DATA}{id}")), to),
        Request::Restore { id, from } => restore(states, &format!("{DATA}{id}"), from),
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

/// Writes the files and folders in `data` into the empty file `to`, as a tar. Without `data` it stays empty.
/// Nothing else that may be there, such as a socket or a link, is anything a plugin keeps.
fn save(data: &Path, to: &Path) -> Result<(), Refusal> {
    // Only an empty file is written to, so that no path the core names loses anything.
    let to = plain(to, fs::File::options().write(true)).map_err(failed)?;
    if to.metadata().map_err(failed)?.len() > 0 {
        return Err(Refusal::Failed("the file to save to isn't empty".into()));
    }
    if !data.exists() {
        return Ok(());
    }
    let mut tar = tar::Builder::new(io::BufWriter::new(to));
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(data.join(&folder)).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let (name, kind) = (folder.join(entry.file_name()), entry.file_type().map_err(failed)?);
            let mut header = tar::Header::new_gnu();
            if kind.is_dir() {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(entry.metadata().map_err(failed)?.mode() & 0o777);
                header.set_size(0);
                tar.append_data(&mut header, &name, io::empty()).map_err(failed)?;
                folders.push(name);
            } else if kind.is_file() {
                let file = plain_file(&entry.path()).map_err(failed)?;
                let is = file.metadata().map_err(failed)?;
                header.set_mode(is.mode() & 0o777);
                header.set_mtime(u64::try_from(is.mtime()).unwrap_or(0));
                header.set_size(is.len());
                tar.append_data(&mut header, &name, io::Read::take(file, is.len())).map_err(failed)?;
            }
        }
    }
    let to = tar.into_inner().and_then(|to| to.into_inner().map_err(io::IntoInnerError::into_error));
    to.and_then(|to| to.sync_all()).map_err(failed)
}

/// Puts what [`save`] wrote into `from` in place of the folder `name` in `states`, once all of it is on the
/// disk. Its files are root's until systemd gives them to the plugin's user, as it starts the plugin.
fn restore(states: &Path, name: &str, from: &Path) -> Result<(), Refusal> {
    let (data, unpacking) = (states.join(name), states.join(format!(".{name}{UNPACKING}")));
    delete(&unpacking)?;
    let from = plain_file(from).map_err(failed)?;
    if from.metadata().map_err(failed)?.len() == 0 {
        delete(&data)?;
        return sync(states);
    }
    let unpacked = unpack_data(from, &unpacking);
    if unpacked.is_err() {
        let _ = fs::remove_dir_all(&unpacking);
    }
    unpacked?;
    delete(&data)?;
    fs::rename(&unpacking, &data).map_err(failed)?;
    sync(states)
}

fn unpack_data(from: fs::File, to: &Path) -> Result<(), Refusal> {
    let folder = |path: &Path, mode| fs::DirBuilder::new().mode(mode).create(path).map_err(failed);
    folder(to, 0o700)?;
    let mut made = vec![to.to_path_buf()];
    for entry in tar::Archive::new(io::BufReader::new(from)).entries().map_err(failed)? {
        let mut entry = entry.map_err(failed)?;
        let name = entry.path().map_err(failed)?.into_owned();
        let inside = name.components().all(|part| matches!(part, Component::Normal(_)));
        if !inside || name.as_os_str().is_empty() {
            return Err(Refusal::Invalid(format!("it names {name:?}, outside the plugin's folder")));
        }
        // Its owner gets in, whatever the mode.
        let (path, mode) = (to.join(&name), entry.header().mode().map_err(failed)? & 0o777 | 0o600);
        match entry.header().entry_type() {
            tar::EntryType::Directory => {
                folder(&path, mode | 0o700)?;
                made.push(path);
            }
            tar::EntryType::Regular => {
                let mut file =
                    fs::File::options().write(true).create_new(true).mode(mode).open(&path).map_err(failed)?;
                io::copy(&mut entry, &mut file).map_err(failed)?;
                file.sync_all().map_err(failed)?;
            }
            _ => return Err(Refusal::Invalid(format!("{name:?} is neither a file nor a folder"))),
        }
    }
    made.iter().try_for_each(|folder| sync(folder))
}

/// The file the core names: a plain one, itself and no link to it, whatever the core puts there;
/// refused as invalid input otherwise.
pub fn plain_file(path: &Path) -> std::io::Result<fs::File> {
    plain(path, fs::File::options().read(true))
}

/// [`plain_file`], opened as `options` say.
fn plain(path: &Path, options: &mut fs::OpenOptions) -> std::io::Result<fs::File> {
    // Not waiting, should it be a pipe.
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let refused = |why| std::io::Error::new(std::io::ErrorKind::InvalidInput, why);
    let file = options.custom_flags(flags).open(path).map_err(|e| match e.raw_os_error() {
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

/// The plugins that keep something in the folders `states`, whether or not a version of theirs is there.
pub fn with_data(states: &[&Path]) -> BTreeSet<PluginId> {
    let entries = states.iter().flat_map(fs::read_dir).flatten().flatten();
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

        /// Where what the plugins keep is.
        fn states(&self) -> PathBuf {
            let states = self.dir.path().join("states");
            fs::create_dir_all(&states).unwrap();
            states
        }

        fn save(&self, plugin: &str, to: &Path) -> Result<(), Refusal> {
            let save = Request::Save { id: id(plugin), to: to.into() };
            carry_out(&self.store(), &self.states(), &save, &self.trust)
        }

        fn restore(&self, plugin: &str, from: &Path) -> Result<(), Refusal> {
            let restore = Request::Restore { id: id(plugin), from: from.into() };
            carry_out(&self.store(), &self.states(), &restore, &self.trust)
        }

        /// An empty file, as the core makes it for the HAL to write to.
        fn empty(&self, name: &str) -> PathBuf {
            let file = self.dir.path().join(name);
            fs::write(&file, "").unwrap();
            file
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
            carry_out(&self.store(), &self.states(), &request, &self.trust)
        }

        fn unpack(&self, plugin: &str, at: &str, keep: Option<&str>) -> Result<(), Refusal> {
            self.unpack_from(self.file(plugin, at, &self.key), plugin, at, keep)
        }

        fn check(&self, plugin: &str, at: &str) -> Result<(), Refusal> {
            let request = Request::Check { id: id(plugin), version: version(at) };
            carry_out(&self.store(), &self.states(), &request, &self.trust)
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
        assert_eq!(with_data(&[states.path()]), [id("example")].into());
    }

    #[test]
    fn what_a_plugin_keeps_is_saved_and_put_in_place_of_what_another_box_has_of_it() {
        use std::os::unix::fs::PermissionsExt;
        let (here, there) = (Bench::new(), Bench::new());
        let kept = here.states().join("wrenway-plugin-example");
        fs::create_dir_all(kept.join("a/b")).unwrap();
        fs::write(kept.join("state"), "signed in").unwrap();
        fs::write(kept.join("a/b").join("x".repeat(120)), "a long name").unwrap();
        fs::set_permissions(kept.join("state"), fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink("state", kept.join("link")).unwrap();
        let old = there.states().join("wrenway-plugin-example");
        fs::create_dir(&old).unwrap();
        fs::write(old.join("old"), "another sign-in").unwrap();

        let file = here.empty("saved");
        here.save("example", &file).unwrap();
        // Twice, as after a power cut.
        there.restore("example", &file).unwrap();
        there.restore("example", &file).unwrap();

        assert_eq!(fs::read_to_string(old.join("state")).unwrap(), "signed in");
        assert_eq!(fs::read_to_string(old.join("a/b").join("x".repeat(120))).unwrap(), "a long name");
        assert_eq!(fs::metadata(old.join("state")).unwrap().mode() & 0o777, 0o640);
        assert!(!old.join("old").exists() && !old.join("link").exists());
        assert_eq!(fs::read_dir(there.states()).unwrap().count(), 1, "nothing is left beside it");
    }

    #[test]
    fn a_plugin_that_keeps_nothing_saves_an_empty_file_which_erases_what_there_is() {
        let bench = Bench::new();
        let file = bench.empty("saved");
        bench.save("example", &file).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().len(), 0);

        fs::create_dir(bench.states().join("wrenway-plugin-example")).unwrap();
        bench.restore("example", &file).unwrap();
        assert_eq!(fs::read_dir(bench.states()).unwrap().count(), 0);
    }

    #[test]
    fn nothing_is_saved_over_a_file_nor_restored_outside_the_plugins_folder() {
        let bench = Bench::new();
        fs::create_dir(bench.states().join("wrenway-plugin-example")).unwrap();
        let precious = bench.dir.path().join("precious");
        fs::write(&precious, "a store").unwrap();
        assert!(bench.save("example", &precious).is_err());
        assert_eq!(fs::read_to_string(&precious).unwrap(), "a store");

        let mut header = tar::Header::new_gnu();
        header.as_gnu_mut().unwrap().name[..9].copy_from_slice(b"../escape");
        header.set_size(0);
        header.set_mode(0o600);
        header.set_cksum();
        let mut tar = tar::Builder::new(Vec::new());
        tar.append(&header, io::empty()).unwrap();
        let file = bench.dir.path().join("bad");
        fs::write(&file, tar.into_inner().unwrap()).unwrap();
        assert!(bench.restore("example", &file).is_err());
        assert!(bench.states().join("wrenway-plugin-example").exists(), "what was there stays");
        assert!(!bench.dir.path().join("escape").exists());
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
            let erase = Request::Erase { id: id("example") };
            carry_out(&bench.store(), &bench.states(), &erase, &bench.trust).unwrap();
        }
        assert_eq!(on_disk(&bench.store(), &bench.trust).into_keys().collect::<Vec<_>>(), [id("other")]);
    }
}
