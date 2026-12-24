//! What the HAL has of plugins, and what each is doing: its side of the plugins area
//! ([`crate::Plugins`]). See `docs/design/plugins.md`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Every plugin the HAL has on its disk, its files or only what it kept, or was handed, as it is now
/// (contract version 50). The HAL sends a report whenever it changes, and again once the plugins' disk
/// has gained or lost some space; a new report replaces the one before, and a core that starts observing
/// hears the latest first. A HAL that never sends one runs no plugins.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PluginStates {
    // The `serial` of the area this is about, the last the core handed; none before the first since the
    // HAL started. No plugin's state here is left over from the area before: one that was refused then,
    // and is tried again, is no longer told as refused, and `Erased` answers this area's
    // `erase` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<u64>,
    // The plugins, by id.
    pub plugins: Vec<PluginState>,
    // The bytes free on the disk the plugins' files and data are on, as far as a plugin may fill it:
    // what is kept for the core isn't counted. None when the HAL can't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
    // The memory the plugins may use together, in MiB (contract version 54): what the box has, less
    // what the HAL keeps for Wrenway and the household's connections. None when the HAL can't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<u32>,
    // What the box is, by the names a plugin may ask for in its manifest: `raspberry-pi`.
    #[serde(default)]
    pub hardware: Vec<String>,
}

/// One plugin, as the HAL has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PluginState {
    // The plugin's id: `tailscale`.
    pub id: String,
    // The versions on the disk whose signature stands. A damaged one is left out.
    #[serde(default)]
    pub on_disk: Vec<PluginOnDisk>,
    // The version that runs, or is being started again; none while none does. While `state` is about
    // a new version (it is unpacked, or was refused), this is the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running: Option<String>,
    // What it is doing.
    pub state: PluginActivity,
    // Why it was refused, while `state` says it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<PluginRefusal>,
    // Where the core reaches the plugin (`unix:/run/wrenway-plugins/tailscale.sock`), as
    // `varlink::Endpoint` writes it, while `running` names a version: org.wrenway.Plugin1 is served
    // there. A call waits there while the plugin is started again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    // How many times the version that runs has stopped by itself since the HAL started it, and so been
    // started again, or is about to be. 0 again each time the HAL starts one.
    #[serde(default)]
    pub restarts: u32,
}

/// One version of a plugin on the HAL's disk, as its signed manifest says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PluginOnDisk {
    // The version: `1.2.0`.
    pub version: String,
    // The version of the plugin interface it speaks.
    pub interface: u32,
    // Its name, as the owner reads it: `Tailscale`.
    pub name: String,
    // What it does, in one line.
    pub summary: String,
    // What it needs of the router, as its manifest has it (`crates/plugin-file`'s `Needs`); null when it
    // says nothing. The HAL holds it to the memory it may use.
    #[serde(default)]
    pub needs: Value,
    // The settings it declares, each as its manifest has it (`crates/plugin-file`'s `Setting`). The
    // HAL reads nothing into them.
    #[serde(default)]
    pub settings: Vec<Value>,
}

/// What a plugin is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum PluginActivity {
    // Nothing: it isn't to run, or the HAL has neither the version nor its file.
    Stopped,
    // The version wanted is being unpacked and checked.
    Unpacking,
    // It runs.
    Running,
    // It stopped by itself, and is started again after a while.
    Restarting,
    // The version wanted can't be run: `reason` says why.
    Refused,
    // Its files and its data are gone, as the core asked. It is told for as long as the core asks it.
    Erased,
}

/// Why the HAL doesn't run a version of a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum PluginRefusal {
    // Not signed by a key the box takes.
    NotSigned,
    // Not a plugin file, not the version asked for, or not as its manifest says.
    Damaged,
    // For another platform.
    WrongPlatform,
    // It doesn't fit on the disk.
    NoSpace,
    // The box failed at it, not the file: the disk, or a program of the HAL's. Trying again may help
    // ([`crate::Plugins`]).
    Failed,
}
