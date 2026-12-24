//! The plugin files the suite installs, packed as the tracker's are and signed with the development
//! key, which the container's image trusts as a development build does: the example plugin
//! (`plugins/example`) at any version, and the probe (`crates/behaviour/probe`), which tries what a
//! plugin may not do.

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use wrenway_plugin_file::{FAST, PROGRAM, Platform, Source, pack};

use crate::preflight::{self, prepared};

/// The example plugin's `plugin.json`.
const EXAMPLE: &str = "plugins/example/plugin.json";

/// The probe's.
const PROBE: &str = r#"{
  "id": "probe",
  "name": "Probe",
  "summary": "Tries what a plugin may not do.",
  "interface": 1,
  "settings": [{ "name": "try", "label": "What to try", "kind": "text", "default": "whoami" }]
}"#;

/// The plugins' programs, built for this run.
#[derive(Debug)]
pub struct Programs {
    pub example: PathBuf,
    pub probe: PathBuf,
}

/// The example plugin at `version`.
pub fn example(version: &str) -> Vec<u8> {
    packed_example(version, None, &development_key())
}

/// The example plugin at `version`, broken as `how` says: `crash`, `hang` or `flood`
/// (`plugins/example/src/main.rs`).
pub fn broken_example(version: &str, how: &str) -> Vec<u8> {
    packed_example(version, Some(how), &development_key())
}

/// The example plugin at `version`, signed with a key nobody trusts.
pub fn example_signed_by_another(version: &str) -> Vec<u8> {
    packed_example(version, None, &wrenway_upgrade_file::new_key())
}

/// The probe, at version 1.0.0.
pub fn probe() -> Vec<u8> {
    packed(PROBE.as_bytes(), "1.0.0", &[(PROGRAM, &read(&prepared().plugins.probe))], &development_key())
}

fn packed_example(version: &str, how: Option<&str>, key: &[u8]) -> Vec<u8> {
    let program = read(&prepared().plugins.example);
    let mut files = vec![(PROGRAM, program.as_slice()), ("version", version.as_bytes())];
    files.extend(how.map(|how| ("misbehave", how.as_bytes())));
    packed(&read(&preflight::root().join(EXAMPLE)), version, &files, key)
}

fn packed(source: &[u8], version: &str, files: &[(&str, &[u8])], key: &[u8]) -> Vec<u8> {
    let root = tempfile::tempdir().expect("a folder to pack");
    for (name, contents) in files {
        let path = root.path().join(name);
        let mode = if *name == PROGRAM { 0o755 } else { 0o644 };
        std::fs::write(&path, contents).expect("a plugin's file");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).expect("its mode");
    }
    let source = Source::read(source).expect("a plugin.json");
    let version = version.parse().expect("a version");
    let mut file = Vec::new();
    pack(&source, &version, Platform::here(), root.path(), key, b"", FAST, &mut file).expect("the plugin packs");
    file
}

fn development_key() -> Vec<u8> {
    crate::image::development_key(&preflight::root()).expect("the development key")
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}
