//! The example plugin as the project would publish it.

use std::{
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Mutex,
};

use wrenway_plugin_file::{
    FAST, FORMAT, INDEX_FILE, Index, Listed, ListedVersion, PROGRAM, Platform, PluginId, Source, pack, write_index,
};
use wrenway_upgrade_file::{KEYS, Trust, new_key, public_key};

use super::Program;

/// The versions of the example plugin, and how each behaves: the last never works.
pub const VERSIONS: [(&str, Program); 3] =
    [("1.0.0", Program::Works), ("1.1.0", Program::Works), ("1.2.0", Program::Stops)];

/// What `plugins/example` is made from.
const EXAMPLE: &str = include_str!("../../../../plugins/example/plugin.json");

/// What the index says of the example plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// Its versions up to this one.
    UpTo(String),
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
            "newer-wrenway" => Ok(Listing::NewerWrenway),
            "withdrawn" => Ok(Listing::Withdrawn),
            "unreachable" => Ok(Listing::Unreachable),
            version if VERSIONS.iter().any(|(v, _)| *v == version) => Ok(Listing::UpTo(version.into())),
            _ => {
                let versions = VERSIONS.map(|(version, _)| version).join(", ");
                Err(format!("what is on offer is one of {versions}, newer-wrenway, withdrawn, unreachable"))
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
    /// The number of the last index.
    serial: Mutex<u64>,
}

impl Published {
    /// Makes `folder`, emptied first when a run before left it, with every version of the example plugin,
    /// on offer up to the first.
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
        let mut versions = vec![];
        for (version, program) in VERSIONS {
            fs::create_dir(&packing)?;
            write_program(&packing.join(PROGRAM), &program.to_string())?;
            let version = version.parse().map_err(io::Error::other)?;
            let source: Source = serde_json::from_str(EXAMPLE)?;
            let name = wrenway_plugin_file::file_name(&source.id, &version, Platform::here());
            let file = fs::File::create(folder.join(name))?;
            versions.push(pack(&source, &version, Platform::here(), &packing, &key, b"", FAST, file)?.listed());
            fs::remove_dir_all(&packing)?;
        }
        let published = Published { folder: folder.into(), key, versions, serial: Mutex::new(now()) };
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
        let example: Source = serde_json::from_str(EXAMPLE)?;
        let (versions, replaced_by) = match listing {
            Listing::UpTo(last) => {
                let last = self.versions.iter().position(|v| v.version.as_str() == last).unwrap_or_default();
                (self.versions[..=last].to_vec(), None)
            }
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
        self.publishes_as(serial, plugins)
    }

    /// Publishes an index numbered `serial`, of `plugins`: an old one again, say.
    fn publishes_as(&self, serial: u64, plugins: Vec<Listed>) -> io::Result<()> {
        let index = write_index(&Index { format: FORMAT, serial, plugins }, &self.key, b"")?;
        let new = self.folder.join("index.new");
        fs::write(&new, index)?;
        fs::rename(new, self.folder.join(INDEX_FILE))
    }

    /// The index as it is now, its file's bytes.
    pub fn index(&self) -> io::Result<Vec<u8>> {
        fs::read(self.folder.join(INDEX_FILE))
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
