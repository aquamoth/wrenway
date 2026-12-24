//! The manifest: the signed word on what a plugin file holds, and the source it is made from.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{
    FORMAT, MOST_UNPACKED, Needs, PROGRAM, Platform, PluginId, Refusal, Setting, Version, check_sha256, check_words,
    file_name, parse, settings,
};

/// The folders systemd makes at the root of a plugin as it starts it, to put what the plugin sees of
/// the router in. No file of a plugin's is in one.
const MADE_BY_SYSTEMD: [&str; 9] = ["dev", "etc", "proc", "root", "run", "sys", "tmp", "usr", "var"];

/// What a plugin file holds, as its manifest says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// [`FORMAT`].
    pub format: u32,
    pub id: PluginId,
    /// Its name, as the owner reads it: `Tailscale`.
    pub name: String,
    /// What it does, in one line.
    pub summary: String,
    pub version: Version,
    pub platform: Platform,
    /// The version of the plugin interface it speaks (`crates/plugin`).
    pub interface: u32,
    /// What it needs of the router.
    #[serde(default, skip_serializing_if = "Needs::are_none")]
    pub needs: Needs,
    pub settings: Vec<Setting>,
    /// Its files, in the archive's order.
    pub files: Vec<File>,
}

/// One of a plugin's files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    /// Where it is in the plugin's root folder: `plugin`, `lib/words.txt`.
    pub path: String,
    /// Its size, in bytes.
    pub size: u64,
    /// Its SHA-256, as lowercase hex.
    pub sha256: String,
    /// Whether it is a program, which the plugin may run.
    #[serde(default)]
    pub program: bool,
}

impl Manifest {
    /// The manifest as the archive holds it, and as it is signed.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("a manifest always serializes")
    }

    /// Reads a manifest whose signature was checked, and checks it keeps the format's rules.
    pub(crate) fn read(bytes: &[u8]) -> Result<Manifest, Refusal> {
        let manifest: Manifest = parse(bytes)?;
        manifest.check().map_err(Refusal::Invalid)?;
        Ok(manifest)
    }

    /// Whether it keeps the format's rules, and why not.
    pub(crate) fn check(&self) -> Result<(), String> {
        check_words(&self.name, &self.summary)?;
        settings::check(&self.settings)?;
        self.needs.check(self.interface)?;
        let mut paths = BTreeSet::new();
        let mut folders = BTreeSet::new();
        for File { path, sha256, .. } in &self.files {
            check_path(path)?;
            if !paths.insert(path.as_str()) {
                return Err(format!("it holds {path} twice"));
            }
            folders.extend(path.match_indices('/').map(|(end, _)| &path[..end]));
            check_sha256(sha256).map_err(|e| format!("{path}: {e}"))?;
        }
        if let Some(both) = paths.intersection(&folders).next() {
            return Err(format!("{both} is a file and a folder"));
        }
        if !self.files.iter().any(|f| f.path == PROGRAM && f.program) {
            return Err(format!("it has no program {PROGRAM}"));
        }
        let unpacked = self.files.iter().try_fold(0u64, |sum, f| sum.checked_add(f.size));
        if unpacked.is_none_or(|unpacked| unpacked > MOST_UNPACKED) {
            return Err(format!("its files take more than {MOST_UNPACKED} bytes"));
        }
        Ok(())
    }

    /// How much its files take on the disk, in bytes.
    pub fn unpacked(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The plugin file's name.
    pub fn file_name(&self) -> String {
        file_name(&self.id, &self.version, self.platform)
    }

    /// Whether it is the version `version` of the plugin `id`, for `platform`: what was asked for.
    pub(crate) fn is_for(&self, id: &PluginId, version: &Version, platform: Platform) -> Result<(), Refusal> {
        if (&self.id, &self.version) != (id, version) {
            return Err(Refusal::AnotherPlugin(format!("{} {}, not {id} {version}", self.id, self.version)));
        }
        if self.platform != platform || platform == Platform::Other {
            return Err(Refusal::AnotherPlatform);
        }
        Ok(())
    }
}

/// Whether `path` may name a plugin's file: relative, of plain names, short enough for the archive,
/// and in none of the folders systemd makes.
fn check_path(path: &str) -> Result<(), String> {
    let plain = |name: &str| {
        !name.is_empty()
            && !name.starts_with('.')
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'+'))
    };
    if path.len() >= 100 || !path.split('/').all(plain) {
        return Err(format!("{path:?} is no path for a plugin's file"));
    }
    match path.split('/').next() {
        Some(top) if MADE_BY_SYSTEMD.contains(&top) => Err(format!("{path} is in /{top}, which systemd makes")),
        _ => Ok(()),
    }
}

/// What a plugin's source says of it, in its `plugin.json`: the rest of the manifest comes from its
/// build. `cargo xtask` reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: PluginId,
    pub name: String,
    pub summary: String,
    /// The version of the plugin interface it speaks: `wrenway_plugin::INTERFACE` of the crate it is
    /// built with.
    pub interface: u32,
    #[serde(default, skip_serializing_if = "Needs::are_none")]
    pub needs: Needs,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

impl Source {
    /// Reads a `plugin.json`.
    pub fn read(bytes: &[u8]) -> Result<Source, String> {
        let source: Source = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        check_words(&source.name, &source.summary)?;
        settings::check(&source.settings)?;
        source.needs.check_source(source.interface)?;
        Ok(source)
    }

    /// The manifest of this plugin at `version`, built for `platform` as `files`.
    pub(crate) fn manifest(&self, version: &Version, platform: Platform, files: Vec<File>) -> Manifest {
        let Source { id, name, summary, interface, needs, settings } = self.clone();
        let version = version.clone();
        Manifest { format: FORMAT, id, name, summary, version, platform, interface, needs, settings, files }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn source() -> Source {
        Source {
            id: "example".parse().unwrap(),
            name: "Example".into(),
            summary: "Says hello.".into(),
            interface: 1,
            needs: Needs::default(),
            settings: vec![],
        }
    }

    fn file(path: &str) -> File {
        File { path: path.into(), size: 3, sha256: "ab".repeat(32), program: path == PROGRAM }
    }

    pub(crate) fn manifest(paths: &[&str]) -> Manifest {
        source().manifest(&"1.2.0".parse().unwrap(), Platform::Arm64, paths.iter().map(|p| file(p)).collect())
    }

    #[test]
    fn a_manifest_reads_back_as_it_was_written() {
        let manifest = manifest(&[PROGRAM, "lib/words.txt", "tailscaled", "lib/c++_1-2.so"]);
        assert_eq!(Manifest::read(&manifest.to_bytes()), Ok(manifest.clone()));
        assert_eq!(manifest.unpacked(), 12);
        assert_eq!(manifest.file_name(), "example-1.2.0-arm64.wrenway-plugin");
    }

    #[test]
    fn a_files_path_is_relative_plain_and_in_no_folder_systemd_makes() {
        let long = "a".repeat(100);
        for bad in [
            "",
            "/plugin2",
            "../a",
            "a/../b",
            "a/..",
            ".",
            "./a",
            "a//b",
            "a/",
            ".hidden",
            "a b",
            "a\\b",
            "a\nb",
            "a\0b",
            "å",
            "C:/a",
            &long,
            "etc",
            "etc/passwd",
            "usr/lib/a",
            "var",
            "proc/1/mem",
            "dev/sda",
            "tmp/a",
            "root/a",
            "run/a",
            "sys/a",
        ] {
            let refused = manifest(&[PROGRAM, bad]).check().unwrap_err();
            assert!(refused.contains("no path") || refused.contains("systemd makes"), "{bad:?}: {refused}");
        }
        for good in ["etcetera", "lib/etc/a", "a.b/c-d_e+f"] {
            assert_eq!(manifest(&[PROGRAM, good]).check(), Ok(()), "{good}");
        }
    }

    #[test]
    fn a_manifest_lists_each_file_once_and_its_program() {
        let refused = |paths: &[&str]| manifest(paths).check().unwrap_err();
        assert!(refused(&[PROGRAM, "a", "a"]).contains("twice"));
        assert!(refused(&[PROGRAM, "a/b", "a"]).contains("a file and a folder"));
        assert!(refused(&["a", "a/b/c", PROGRAM]).contains("a file and a folder"));
        assert!(refused(&["a"]).contains("no program"));
        assert!(refused(&["bin/plugin"]).contains("no program"));

        let mut not_a_program = manifest(&[PROGRAM]);
        not_a_program.files[0].program = false;
        assert!(not_a_program.check().unwrap_err().contains("no program"));
    }

    #[test]
    fn a_manifest_whose_hashes_sizes_or_words_are_off_is_refused() {
        let refused = |change: &dyn Fn(&mut Manifest)| {
            let mut manifest = manifest(&[PROGRAM, "a"]);
            change(&mut manifest);
            manifest.check().unwrap_err()
        };
        assert!(refused(&|m| m.files[1].sha256 = "AB".repeat(32)).contains("SHA-256"));
        assert!(refused(&|m| m.files[1].sha256.clear()).contains("SHA-256"));
        assert!(refused(&|m| m.files[1].size = MOST_UNPACKED).contains("take more"));
        assert!(refused(&|m| m.files[1].size = u64::MAX).contains("take more"), "without overflowing");
        assert!(refused(&|m| m.name = "two\nlines".into()).contains("name"));
        assert!(refused(&|m| m.summary = "a".repeat(121)).contains("summary"));
    }

    #[test]
    fn a_manifest_is_only_for_what_was_asked_for() {
        let manifest = manifest(&[PROGRAM]);
        let is_for = |id: &str, version: &str, platform| {
            manifest.is_for(&id.parse().unwrap(), &version.parse().unwrap(), platform)
        };
        assert_eq!(is_for("example", "1.2.0", Platform::Arm64), Ok(()));
        assert!(matches!(is_for("other", "1.2.0", Platform::Arm64), Err(Refusal::AnotherPlugin(_))));
        assert!(matches!(is_for("example", "1.2.1", Platform::Arm64), Err(Refusal::AnotherPlugin(_))));
        assert_eq!(is_for("example", "1.2.0", Platform::X86_64), Err(Refusal::AnotherPlatform));
    }

    #[test]
    fn a_plugins_source_reads_from_its_plugin_json() {
        let json = br#"{ "id": "example", "name": "Example", "summary": "Says hello.", "interface": 1 }"#;
        assert_eq!(Source::read(json), Ok(source()));
        let misspelt =
            br#"{ "id": "example", "name": "Example", "summary": "Says hello.", "interface": 1, "setting": [] }"#;
        assert!(Source::read(misspelt).unwrap_err().contains("setting"));
        let needy = br#"{ "id": "example", "name": "Example", "summary": "Says hello.", "interface": 2,
            "needs": { "memory": { "usual_mib": 20, "most_mib": 80 }, "hardware": ["raspberry-pi"] } }"#;
        let needy = Source::read(needy).unwrap();
        assert_eq!((needy.needs.memory().most_mib, &needy.needs.hardware[..]), (80, &["raspberry-pi".to_string()][..]));
        let needs = needy.needs.clone();
        assert_eq!(needy.manifest(&"1.0.0".parse().unwrap(), Platform::Arm64, vec![]).needs, needs);
    }
}
