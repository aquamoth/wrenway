//! What a configuration file with everything holds beside the store (#400): the traffic history, the sites,
//! the floor plans, and what each plugin keeps, such as its sign-in. Each is a file with a name of its own,
//! the same in the configuration file, in a snapshot ([`crate::snapshot`]) and beside the store, so it is
//! only ever moved.
//!
//! What a plugin keeps is the HAL's to read and to put back
//! ([`wrenway_hal::Hal::restore_plugin_data`]). Its file waits beside the store until the HAL has done so,
//! and the plugin doesn't run before: it would start as another one.

use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use crate::{factory_reset::Files, floor_plans, own_file, sites, state::PluginId, usage};

/// The directory beside the store that a file is made in and unpacked in, emptied as the core starts.
pub const DIR: &str = "backup";

const PLUGIN: (&str, &str) = ("plugin-data-", ".tar");

/// The newest schema this core knows of the database `name`; `None` for what is none of these files.
pub fn schema(name: &str) -> Option<usize> {
    match name {
        usage::FILE => Some(usage::SCHEMA_VERSION),
        sites::FILE => Some(sites::SCHEMA_VERSION),
        floor_plans::FILE => Some(floor_plans::SCHEMA_VERSION),
        _ => None,
    }
}

/// The name of the file with what the plugin `id` keeps.
pub fn plugin_file(id: &PluginId) -> String {
    format!("{}{id}{}", PLUGIN.0, PLUGIN.1)
}

/// The plugin whose data the file `name` has.
pub fn plugin_of(name: &str) -> Option<PluginId> {
    name.strip_prefix(PLUGIN.0)?.strip_suffix(PLUGIN.1)?.parse().ok()
}

/// Whether `name` is one of these files.
pub fn is_one(name: &str) -> bool {
    schema(name).is_some() || plugin_of(name).is_some()
}

/// The names of these files in the directory `dir`, in order.
pub fn all_in(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries.filter_map(|entry| entry.file_name().into_string().ok()).collect();
    names.retain(|name| is_one(name));
    names.sort();
    names
}

/// The plugins whose data waits in `dir`, and the file with it.
pub fn plugins_in(dir: &Path) -> Vec<(PluginId, PathBuf)> {
    all_in(dir).iter().filter_map(|name| Some((plugin_of(name)?, dir.join(name)))).collect()
}

/// Copies the databases that the core with `files` has open into `to`, each as it is now, and what waits of
/// the plugins.
pub fn copy_into(files: &Files, to: &Path) -> io::Result<()> {
    for path in [files.usage(), files.sites(), files.floor_plans()].into_iter().filter(|path| path.exists()) {
        let name = path.file_name().expect("each has a name");
        own_file::copy(&path, &to.join(name))?;
    }
    for (_, file) in plugins_in(files.dir()) {
        std::fs::copy(&file, to.join(file.file_name().expect("it has a name")))?;
    }
    Ok(())
}

/// A directory of its own in [`DIR`], deleted with all in it when this goes.
#[derive(Debug)]
pub struct Scratch(PathBuf);

impl Scratch {
    /// Beside the store of `files`; a core that keeps nothing on the disk has it among the OS's own.
    pub fn new(files: Option<&Files>) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = match files {
            Some(files) => std::path::absolute(files.dir())?.join(DIR).join(n.to_string()),
            None => std::env::temp_dir().join(format!("wrenway-{DIR}-{}-{n}", std::process::id())),
        };
        let mut options = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut options, 0o700);
        options.recursive(true).create(&dir)?;
        Ok(Scratch(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// A file without a name: it is gone once it is closed.
    pub fn file(&self) -> io::Result<std::fs::File> {
        let path = self.0.join("file");
        let file = std::fs::File::options().read(true).write(true).create_new(true).open(&path)?;
        std::fs::remove_file(&path)?;
        Ok(file)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The bytes free on the disk that `dir` is on, as far as anyone can tell.
pub fn free_bytes(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    return rustix::fs::statvfs(dir).ok().and_then(|disk| disk.f_bavail.checked_mul(disk.f_frsize));
    #[cfg(not(unix))]
    {
        let _ = dir;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_cores_own_files_and_a_plugins_data_are_any_of_these() {
        for name in ["traffic.sqlite", "sites.sqlite", "floor-plans.sqlite", "plugin-data-tailscale.tar"] {
            assert!(is_one(name), "{name}");
        }
        for name in ["store.sqlite", "private-key.pem", "plugin-data-../x.tar", "plugin-data-.tar", "../traffic.sqlite"]
        {
            assert!(!is_one(name), "{name}");
        }
        let id: PluginId = "tailscale".parse().unwrap();
        assert_eq!(plugin_of(&plugin_file(&id)), Some(id));
    }
}
