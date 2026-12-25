//! The example plugin as the project would publish it.

use std::{
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Mutex,
};

use wrenway_plugin_file::{
    FAST, FORMAT, INDEX_FILE, Index, Listed, ListedVersion, PROGRAM, Platform, PluginId, Source, pack, read_index,
    write_index,
};
use wrenway_upgrade_file::{KEYS, Trust, new_key, public_key};

use super::Program;

/// The versions of the example plugin, and how each behaves: the last never works.
pub const VERSIONS: [(&str, Program); 3] =
    [("1.0.0", Program::Works), ("1.1.0", Program::Works), ("1.2.0", Program::Stops)];

/// What `plugins/example` is made from.
const EXAMPLE: &str = include_str!("../../../../plugins/example/plugin.json");

/// The family filter (`plugins/family-filter-hagezi`).
const FAMILY_FILTER: &str = include_str!("../../../../plugins/family-filter-hagezi/plugin.json");

/// Another plugin, which takes much more memory: beside the example it fits in no small router.
pub const BELLS: &str = r#"{ "id": "bells", "name": "Bells", "summary": "Rings every hour.", "interface": 2,
    "needs": { "memory": { "usual_mib": 100, "most_mib": 200 } } }"#;

/// A plugin for a Raspberry Pi alone. It has no file: it is there to be listed, or not.
const FAN: &str = r#"{ "id": "fan", "name": "Fan", "summary": "Keeps a Raspberry Pi cool.", "interface": 2,
    "needs": { "memory": { "usual_mib": 10, "most_mib": 20 }, "hardware": ["raspberry-pi"] } }"#;

/// What the index says of the example plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// Its versions up to this one.
    UpTo(String),
    /// Its first version, and two other plugins: [`BELLS`], and one for a Raspberry Pi alone.
    Others,
    /// Not the example, but the family filter.
    FamilyFilter,
    /// Every version speaks a plugin interface of a later Wrenway's.
    NewerWrenway,
    /// No longer made, and another plugin took its place.
    Withdrawn,
    /// The index isn't there: it can't be fetched.
    Unreachable,
}

impl FromStr for Listing {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "others" => Ok(Listing::Others),
            "family-filter" => Ok(Listing::FamilyFilter),
            "newer-wrenway" => Ok(Listing::NewerWrenway),
            "withdrawn" => Ok(Listing::Withdrawn),
            "unreachable" => Ok(Listing::Unreachable),
            version if VERSIONS.iter().any(|(v, _)| *v == version) => Ok(Listing::UpTo(version.into())),
            _ => {
                let versions = VERSIONS.map(|(version, _)| version).join(", ");
                Err(format!(
                    "what is on offer is one of {versions}, others, family-filter, newer-wrenway, withdrawn, unreachable"
                ))
            }
        }
    }
}

/// A folder of plugins, signed by a key made for it, whose public half is in it as in a development image
/// (`upgrade-keys/`).
pub struct Published {
    folder: PathBuf,
    key: Vec<u8>,
    versions: Vec<ListedVersion>,
    /// The version of [`BELLS`].
    bells: ListedVersion,
    /// The version of [`FAMILY_FILTER`].
    family_filter: ListedVersion,
    /// The number of the last index.
    serial: Mutex<u64>,
}

impl Published {
    /// Makes `folder`, emptied first when a run before left it, with every version of the example plugin,
    /// on offer up to the first, and of the others.
    pub fn in_folder(folder: &Path) -> io::Result<Published> {
        fs::create_dir_all(folder)?;
        let keys = folder.join(KEYS);
        let packing = folder.join("packing");
        for left in [&keys, &packing] {
            if left.exists() {
                fs::remove_dir_all(left)?;
            }
        }
        fs::create_dir(&keys)?;
        let key = new_key();
        fs::write(keys.join("example"), public_key(&key).map_err(io::Error::other)?)?;
        let packed = |source: &str, version: &str, program: Program| -> io::Result<ListedVersion> {
            fs::create_dir(&packing)?;
            write_program(&packing.join(PROGRAM), &program.to_string())?;
            let version = version.parse().map_err(io::Error::other)?;
            let source = Source::read(source.as_bytes()).map_err(io::Error::other)?;
            let name = wrenway_plugin_file::file_name(&source.id, &version, Platform::here());
            let file = fs::File::create(folder.join(name))?;
            let packed = pack(&source, &version, Platform::here(), &packing, &key, b"", FAST, file)?;
            fs::remove_dir_all(&packing)?;
            Ok(packed.listed())
        };
        let versions = VERSIONS.iter().map(|(version, program)| packed(EXAMPLE, version, *program));
        let versions = versions.collect::<io::Result<_>>()?;
        let bells = packed(BELLS, "1.0.0", Program::Works)?;
        let family_filter = packed(FAMILY_FILTER, "1.0.0", Program::Works)?;
        let serial = Mutex::new(now());
        let published = Published { folder: folder.into(), key, versions, bells, family_filter, serial };
        published.lists(&Listing::UpTo(VERSIONS[0].0.into()))?;
        Ok(published)
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Whom to trust, to take these plugins.
    pub fn trust(&self) -> Trust {
        Trust::read(&self.folder)
    }

    /// Publishes another index, which says `listing`.
    pub fn lists(&self, listing: &Listing) -> io::Result<()> {
        if *listing == Listing::FamilyFilter {
            let source: Source = serde_json::from_str(FAMILY_FILTER)?;
            return self.publishes(vec![only(source, self.family_filter.clone())]);
        }
        let example: Source = serde_json::from_str(EXAMPLE)?;
        let (versions, replaced_by) = match listing {
            Listing::UpTo(last) => {
                let last = self.versions.iter().position(|v| v.version.as_str() == last).unwrap_or_default();
                (self.versions[..=last].to_vec(), None)
            }
            Listing::Others | Listing::FamilyFilter => (self.versions[..1].to_vec(), None),
            Listing::NewerWrenway => {
                (self.versions.iter().map(|v| ListedVersion { interface: 99, ..v.clone() }).collect(), None)
            }
            Listing::Withdrawn => (vec![], Some(successor())),
            Listing::Unreachable => {
                let _ = fs::remove_file(self.folder.join(INDEX_FILE));
                return Ok(());
            }
        };
        let listed = Listed {
            id: example.id,
            name: example.name,
            summary: example.summary,
            versions,
            withdrawn: vec![],
            replaced_by,
        };
        let mut plugins = vec![listed];
        if *listing == Listing::Others {
            let fan: Source = serde_json::from_str(FAN)?;
            let file = wrenway_plugin_file::file_name(&fan.id, &self.bells.version, Platform::here());
            let first = ListedVersion { file, needs: fan.needs.clone(), ..self.bells.clone() };
            plugins.push(only(serde_json::from_str(BELLS)?, self.bells.clone()));
            plugins.push(only(fan, first));
        }
        if *listing == Listing::Withdrawn {
            // It has no file here: installing it only says that it can't be fetched.
            let first = ListedVersion {
                file: wrenway_plugin_file::file_name(&successor(), &self.versions[0].version, Platform::here()),
                ..self.versions[0].clone()
            };
            plugins.push(Listed {
                id: successor(),
                name: "Example Two".into(),
                summary: "Took the example's place.".into(),
                versions: vec![first],
                withdrawn: vec![],
                replaced_by: None,
            });
        }
        self.publishes(plugins)
    }

    /// Publishes another index, of `plugins`.
    pub fn publishes(&self, plugins: Vec<Listed>) -> io::Result<()> {
        let serial = {
            let mut serial = self.serial.lock().expect("the serial's lock");
            *serial += 1;
            *serial
        };
        self.publishes_index(&Index { format: FORMAT, serial, plugins })
    }

    /// Publishes `index`: one of a later format, say.
    pub fn publishes_index(&self, index: &Index) -> io::Result<()> {
        let index = write_index(index, &self.key, b"")?;
        let new = self.folder.join("index.new");
        fs::write(&new, index)?;
        fs::rename(new, self.folder.join(INDEX_FILE))
    }

    /// The index as it is now, its file's bytes.
    pub fn index(&self) -> io::Result<Vec<u8>> {
        fs::read(self.folder.join(INDEX_FILE))
    }

    /// The plugins the index lists now.
    pub fn offered(&self) -> io::Result<Vec<Listed>> {
        let index = read_index(&self.index()?[..], &self.trust()).map_err(io::Error::other)?;
        Ok(index.plugins)
    }

    /// Damages the file of `version`, as a server that was broken into might: a byte in its
    /// middle is another. The index still lists it as it was.
    pub fn damages(&self, version: &str) -> io::Result<()> {
        let listed = self.versions.iter().find(|v| v.version.as_str() == version);
        let listed = listed.ok_or_else(|| io::Error::other(format!("no version {version}")))?;
        let file = self.folder.join(&listed.file);
        let mut bytes = fs::read(&file)?;
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        fs::write(file, bytes)
    }
}

/// A plugin on offer in `version` alone.
fn only(source: Source, version: ListedVersion) -> Listed {
    let Source { id, name, summary, .. } = source;
    Listed { id, name, summary, versions: vec![version], withdrawn: vec![], replaced_by: None }
}

/// The plugin that takes the example's place.
fn successor() -> PluginId {
    "example-two".parse().expect("a plugin id")
}

/// Milliseconds since 1970: higher at each start of the simulator, so that a core with a store of before takes
/// its first index.
fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

fn write_program(path: &Path, text: &str) -> io::Result<()> {
    fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
