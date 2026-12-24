//! The box's plugins: the example plugin, published in a folder of the simulator's, and the box's host,
//! which runs it with its real interface (`wrenway_fakes::plugins`).

use std::path::Path;

use wrenway_fakes::plugins::{Host, Program, Published};
use wrenway_hal::{PluginRefusal, PluginStates};
use wrenway_plugin_file::PluginId;

pub struct SimPlugins {
    /// What a core started with `--plugins-from` on this folder finds.
    pub published: Published,
    pub host: Host,
}

impl SimPlugins {
    /// Publishes in `folder`, and runs plugins on a box that has none yet. `tell` hears each report.
    pub fn in_folder(folder: &Path, tell: impl Fn(PluginStates) + Send + 'static) -> std::io::Result<Self> {
        let published = Published::in_folder(folder)?;
        let unpacked = folder.join("box");
        if unpacked.exists() {
            std::fs::remove_dir_all(&unpacked)?;
        }
        let host = Host::new(unpacked, published.trust(), tell);
        Ok(SimPlugins { published, host })
    }

    pub fn behaves(&self, program: Option<Program>) {
        self.host.behaves(&example(), program);
    }

    pub fn refuses(&self, why: Option<PluginRefusal>) {
        self.host.refuses(&example(), why);
    }
}

impl std::fmt::Debug for SimPlugins {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SimPlugins").field("folder", &self.published.folder()).finish()
    }
}

fn example() -> PluginId {
    "example".parse().expect("a plugin id")
}
