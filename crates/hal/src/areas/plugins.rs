use serde::{Deserialize, Serialize};

/// Area: plugins (`docs/design/plugins.md`). Which plugins run, each at which version, and whose data
/// to erase.
///
/// The HAL answers at once and does the work beside: unpacking a version it doesn't have from the file
/// the core names, stopping the version before, checking every file against the signed manifest, and
/// starting it. What comes of it is told in [`crate::PluginStates`]. It trusts nothing of the core's
/// here: it checks each file's signature itself.
///
/// A plugin in neither list is stopped, and nothing of it is erased: its files and its data stay, so
/// that it runs at once when it is named again.
///
/// A plugin that was refused is tried again each time the area is handed with another `serial`, even
/// when nothing else in it changed. With the same `serial` it isn't.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Plugins {
    // The core's number for this hand-over, which the HAL sends back in [`crate::PluginStates`]. The
    // core uses each once for as long as the HAL runs, across its own restarts too; the HAL reads no
    // order into them.
    #[serde(default)]
    pub serial: u64,
    // The plugins that run, each once.
    #[serde(default)]
    pub run: Vec<PluginRun>,
    // The plugins, by id, to stop and erase whole: their files and what they kept. None of them is in
    // `run`. Erasing one that isn't there does no harm.
    #[serde(default)]
    pub erase: Vec<String>,
}

/// One plugin that runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PluginRun {
    // The plugin's id, as its manifest says it: `tailscale`.
    pub id: String,
    // The version that runs: `1.2.0`.
    pub version: String,
    // The plugin file of that version, by its absolute path, while the HAL doesn't have the version
    // on its disk; none once it does. The version before runs on while the HAL unpacks it. Without a
    // file, a version the HAL doesn't have isn't run. Once it is unpacked, the plugin's other versions
    // are deleted, except the one that runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}
