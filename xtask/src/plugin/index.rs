//! The plugin index `cargo xtask plugin` writes: of what it packed, or that merged into the published one.

use std::{collections::BTreeSet, fs::File, path::Path};

use wrenway_plugin_file::{EXTENSION, FORMAT, INDEX_FILE, Index, Listed, Packed, Trust, read_index};

/// The file in the folder of `--published` that names the release's files, one per line.
const ASSETS: &str = "assets";

/// The index of `packed` alone.
pub fn of(packed: &[Packed], serial: u64) -> Index {
    let mut plugins: Vec<Listed> = Vec::new();
    for packed in packed {
        let manifest = &packed.manifest;
        match plugins.iter_mut().find(|p| p.id == manifest.id) {
            Some(plugin) => plugin.versions.push(packed.listed()),
            None => plugins.push(Listed {
                id: manifest.id.clone(),
                name: manifest.name.clone(),
                summary: manifest.summary.clone(),
                versions: vec![packed.listed()],
                withdrawn: vec![],
                replaced_by: None,
            }),
        }
    }
    Index { format: FORMAT, serial, plugins }
}

/// The index in `file`, checked as a router that trusts `trust` does.
pub fn read(file: &Path, trust: &Trust) -> Result<Index, String> {
    let from = File::open(file).map_err(|e| format!("{}: {e}", file.display()))?;
    read_index(from, trust).map_err(|e| format!("{} {e}", file.display()))
}

/// What the plugins' release has.
#[derive(Debug)]
pub struct Published {
    /// Its index, or none before the first.
    index: Option<Index>,
    /// The names of its files.
    assets: BTreeSet<String>,
}

/// What [`Published::with`] makes.
#[derive(Debug)]
pub struct Merged {
    pub index: Index,
    /// The files packed that are published already, with the same bytes.
    pub already: Vec<String>,
    /// The files packed of a version that is withdrawn, which stays so.
    pub withdrawn: Vec<String>,
}

impl Published {
    /// What `folder` says: the names of the release's files in `assets`, one per line, and its
    /// `index.tar`, if it has one.
    pub fn read(folder: &Path, trust: &Trust) -> Result<Published, String> {
        let file = folder.join(ASSETS);
        let assets = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let assets: BTreeSet<String> = assets.lines().map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).collect();
        let file = folder.join(INDEX_FILE);
        let index = match file.exists() {
            true => Some(read(&file, trust)?),
            // Starting again from serial 1 would have every router refuse it.
            false if assets.iter().any(|name| name.ends_with(&format!(".{EXTENSION}"))) => {
                return Err(format!(
                    "the release has plugin files and no {INDEX_FILE}; docs/development/release.md, \"Plugins\", says what to do"
                ));
            }
            false => None,
        };
        Ok(Published { index, assets })
    }

    /// The published index with the versions of `packed` added and the next serial number. A version
    /// already published is left as it is, and refused with other bytes. One whose file is gone from the
    /// release is withdrawn: its file is never listed again, and passed over if it is in `packed`.
    pub fn with(&self, packed: Index) -> Result<Merged, String> {
        let before = self.index.clone().unwrap_or(Index { format: FORMAT, serial: 0, plugins: Vec::new() });
        let mut plugins = before.plugins.clone();
        for plugin in &mut plugins {
            let gone = plugin.versions.extract_if(.., |v| !self.assets.contains(&v.file));
            plugin.withdrawn.extend(gone.map(|v| v.file));
        }
        let (mut already, mut withdrawn) = (Vec::new(), Vec::new());
        for new in packed.plugins {
            let Some(listed) = plugins.iter_mut().find(|p| p.id == new.id) else {
                plugins.push(new);
                continue;
            };
            for version in new.versions {
                if listed.withdrawn.contains(&version.file) {
                    withdrawn.push(version.file);
                    continue;
                }
                match listed.versions.iter().find(|v| v.file == version.file) {
                    None => listed.versions.push(version),
                    Some(published) if published.sha256 == version.sha256 => already.push(version.file),
                    Some(_) => {
                        return Err(format!(
                            "{} is published with other bytes; raise the version in the plugin's Cargo.toml, or name the plugins to publish",
                            version.file
                        ));
                    }
                }
            }
            (listed.name, listed.summary, listed.replaced_by) = (new.name, new.summary, new.replaced_by);
        }
        plugins.sort_by(|a, b| a.id.cmp(&b.id));
        for plugin in &mut plugins {
            plugin.versions.sort_by(|a, b| (&a.version, a.platform.name()).cmp(&(&b.version, b.platform.name())));
        }
        // Without its index's file, only the copy is there: a run broke off as it replaced the index.
        if self.assets.contains(INDEX_FILE) && plugins == before.plugins {
            let withdrawn: String = withdrawn.iter().map(|file| format!("; {file} was withdrawn")).collect();
            return Err(format!("nothing is new: raise a plugin's version in its Cargo.toml to publish it{withdrawn}"));
        }
        Ok(Merged { index: Index { format: FORMAT, serial: before.serial + 1, plugins }, already, withdrawn })
    }
}

#[cfg(test)]
mod tests {
    use wrenway_plugin_file::{ListedVersion, Platform, file_name};

    use super::*;

    /// A plugin's version for both platforms, whose files' bytes are named by `bytes`.
    fn versions(id: &str, version: &str, bytes: char) -> Vec<ListedVersion> {
        let of = |platform| ListedVersion {
            version: version.parse().unwrap(),
            platform,
            interface: 1,
            needs: Default::default(),
            file: file_name(&id.parse().unwrap(), &version.parse().unwrap(), platform),
            size: 100,
            unpacked: 200,
            sha256: bytes.to_string().repeat(64),
        };
        vec![of(Platform::Arm64), of(Platform::X86_64)]
    }

    fn index(serial: u64, plugins: &[(&str, &[(&str, char)])]) -> Index {
        let listed = |(id, all): &(&str, &[(&str, char)])| Listed {
            id: id.parse().unwrap(),
            name: id.to_string(),
            summary: "For a test".into(),
            versions: all.iter().flat_map(|(version, bytes)| versions(id, version, *bytes)).collect(),
            withdrawn: vec![],
            replaced_by: None,
        };
        Index { format: FORMAT, serial, plugins: plugins.iter().map(listed).collect() }
    }

    /// A release with `index`, and every file it lists.
    fn published(index: Index) -> Published {
        let files = index.plugins.iter().flat_map(|p| &p.versions).map(|v| v.file.clone());
        let assets = files.chain([INDEX_FILE.into()]).collect();
        Published { index: Some(index), assets }
    }

    #[test]
    fn the_first_index_is_what_was_packed() {
        let nothing = Published { index: None, assets: BTreeSet::new() };
        let merged = nothing.with(index(0, &[("words", &[("1.0.0", 'a')])])).unwrap();
        assert_eq!(merged.index, index(1, &[("words", &[("1.0.0", 'a')])]));
        assert!(merged.already.is_empty());
    }

    #[test]
    fn an_index_of_no_plugins_is_published_once() {
        let nothing = Published { index: None, assets: BTreeSet::new() };
        assert_eq!(nothing.with(index(0, &[])).unwrap().index, index(1, &[]));
        let error = published(index(1, &[])).with(index(0, &[])).unwrap_err();
        assert!(error.contains("nothing is new"), "{error}");
    }

    #[test]
    fn a_new_version_and_a_new_plugin_join_the_ones_published() {
        let published = published(index(7, &[("words", &[("1.0.0", 'a'), ("1.1.0", 'b')])]));
        let mut packed = index(0, &[("words", &[("1.10.0", 'c')]), ("bells", &[("1.0.0", 'd')])]);
        packed.plugins[0].name = "Words".into();
        let merged = published.with(packed).unwrap();

        let mut expected =
            index(8, &[("bells", &[("1.0.0", 'd')]), ("words", &[("1.0.0", 'a'), ("1.1.0", 'b'), ("1.10.0", 'c')])]);
        expected.plugins[1].name = "Words".into();
        assert_eq!(merged.index, expected);
        assert!(merged.already.is_empty());
    }

    #[test]
    fn a_version_published_already_isnt_published_again_and_not_with_other_bytes() {
        let published = published(index(7, &[("words", &[("1.0.0", 'a')])]));
        let merged = published.with(index(0, &[("words", &[("1.0.0", 'a')]), ("bells", &[("1.0.0", 'b')])])).unwrap();
        assert_eq!(merged.index, index(8, &[("bells", &[("1.0.0", 'b')]), ("words", &[("1.0.0", 'a')])]));
        let files = ["words-1.0.0-arm64.wrenway-plugin", "words-1.0.0-x86-64.wrenway-plugin"];
        assert_eq!(merged.already, files);

        let other = published.with(index(0, &[("words", &[("1.0.0", 'b')])])).unwrap_err();
        assert!(other.contains("words-1.0.0-arm64.wrenway-plugin is published with other bytes"), "{other}");
        let same = published.with(index(0, &[("words", &[("1.0.0", 'a')])])).unwrap_err();
        assert!(same.contains("nothing is new"), "{same}");
    }

    #[test]
    fn an_index_whose_replacing_broke_off_is_written_again() {
        let mut published = published(index(7, &[("words", &[("1.0.0", 'a')])]));
        published.assets.remove(INDEX_FILE);
        let merged = published.with(index(0, &[("words", &[("1.0.0", 'a')])])).unwrap();
        assert_eq!(merged.index, index(8, &[("words", &[("1.0.0", 'a')])]));
        assert_eq!(merged.already.len(), 2);
    }

    #[test]
    fn a_version_whose_file_is_gone_is_withdrawn_for_good() {
        let mut release = published(index(7, &[("words", &[("1.0.0", 'a'), ("1.1.0", 'b')])]));
        release.assets.retain(|name| !name.contains("1.1.0"));
        let files = ["words-1.1.0-arm64.wrenway-plugin", "words-1.1.0-x86-64.wrenway-plugin"];
        let withdrawn = |mut index: Index| {
            index.plugins.last_mut().unwrap().withdrawn = files.map(String::from).to_vec();
            index
        };

        // The version is still the one on main, maybe built of newer crates.
        for bytes in ['b', 'c'] {
            let merged = release.with(index(0, &[("words", &[("1.1.0", bytes)])])).unwrap();
            assert_eq!(merged.index, withdrawn(index(8, &[("words", &[("1.0.0", 'a')])])));
            assert_eq!(merged.withdrawn, files);
            assert!(merged.already.is_empty());
        }

        // A later run knows it too, whatever it publishes.
        let mut later = published(withdrawn(index(8, &[("words", &[("1.0.0", 'a')])])));
        let error = later.with(index(0, &[("words", &[("1.1.0", 'c')])])).unwrap_err();
        assert!(error.contains("nothing is new") && error.contains(files[0]), "{error}");
        let merged = later.with(index(0, &[("words", &[("1.1.0", 'c')]), ("bells", &[("1.0.0", 'd')])])).unwrap();
        let expected = index(9, &[("bells", &[("1.0.0", 'd')]), ("words", &[("1.0.0", 'a')])]);
        assert_eq!(merged.index, withdrawn(expected));
        let merged = later.with(index(0, &[("words", &[("1.1.1", 'c')])])).unwrap();
        assert_eq!(merged.index, withdrawn(index(9, &[("words", &[("1.0.0", 'a'), ("1.1.1", 'c')])])));

        // Nor does it stop the run after one that broke off as it replaced the index.
        later.assets.remove(INDEX_FILE);
        let merged = later.with(index(0, &[("words", &[("1.1.0", 'b')])])).unwrap();
        assert_eq!(merged.index, withdrawn(index(9, &[("words", &[("1.0.0", 'a')])])));
    }

    #[test]
    fn a_release_with_files_and_no_index_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        let read = || Published::read(dir.path(), &Trust::default());
        assert!(read().is_err(), "nothing says what the release has");
        std::fs::write(dir.path().join(ASSETS), "").unwrap();
        assert!(read().unwrap().index.is_none());
        std::fs::write(dir.path().join(ASSETS), "words-1.0.0-arm64.wrenway-plugin\n").unwrap();
        assert!(read().unwrap_err().contains("no index.tar"));
        std::fs::write(dir.path().join(INDEX_FILE), "forged").unwrap();
        assert!(read().is_err());
    }
}
