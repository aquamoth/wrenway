//! The plugin index: which plugins there are, and each version's file.

use std::{collections::BTreeSet, io::Read};

use serde::{Deserialize, Serialize};
use wrenway_upgrade_file::{Reader, Trust, Writer};

use crate::{
    INDEX, INDEX_PURPOSE, INDEX_SIGNATURE, MOST_FILE, MOST_UNPACKED, Needs, Platform, PluginId, Refusal, Version,
    check_sha256, check_words, file_name, parse, read_signed, write_signed,
};

/// The plugin index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    /// [`FORMAT`](crate::FORMAT): a router reads no other.
    pub format: u32,
    /// Higher in every index published: a router refuses one older than the newest it has seen.
    pub serial: u64,
    pub plugins: Vec<Listed>,
}

/// One plugin of the index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub id: PluginId,
    pub name: String,
    pub summary: String,
    /// Its versions, one entry per platform. None of a plugin that is no longer made.
    pub versions: Vec<ListedVersion>,
    /// The files of versions withdrawn, whose names are never used again. A router passes over them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withdrawn: Vec<String>,
    /// The plugin that took its place, for one no longer made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<PluginId>,
}

/// One version of a plugin, for one platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedVersion {
    pub version: Version,
    pub platform: Platform,
    /// The version of the plugin interface it speaks.
    pub interface: u32,
    /// What it needs of the router, as its manifest says it.
    #[serde(default, skip_serializing_if = "Needs::are_none")]
    pub needs: Needs,
    /// Its file's name, beside the index: always the one [`file_name`] gives.
    pub file: String,
    /// The file's size, in bytes.
    pub size: u64,
    /// How much its files take on the disk, in bytes.
    pub unpacked: u64,
    /// The file's SHA-256, as lowercase hex.
    pub sha256: String,
}

impl Index {
    /// The plugin `id`, if the index has it.
    pub fn plugin(&self, id: &PluginId) -> Option<&Listed> {
        self.plugins.iter().find(|p| p.id == *id)
    }

    /// Whether it keeps the format's rules, and why not.
    fn check(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        for plugin in &self.plugins {
            let id = &plugin.id;
            if !ids.insert(id) {
                return Err(format!("it lists {id} twice"));
            }
            check_words(&plugin.name, &plugin.summary).map_err(|e| format!("{id}: {e}"))?;
            let mut files = BTreeSet::new();
            // A platform this version doesn't know has a name it doesn't know: it takes nothing of it.
            for version in plugin.versions.iter().filter(|v| v.platform != Platform::Other) {
                let ListedVersion { version, platform, file, size, unpacked, sha256, .. } = version;
                if *file != file_name(id, version, *platform) {
                    return Err(format!("{id} {version} for {platform} is in a file of another name, {file:?}"));
                }
                if !files.insert(file) {
                    return Err(format!("it lists {file} twice"));
                }
                check_sha256(sha256).map_err(|e| format!("{file}: {e}"))?;
                // The router adds the two up, to compare with the room it has.
                if *size > MOST_FILE || *unpacked > MOST_UNPACKED {
                    return Err(format!("{file} takes more than {MOST_FILE} bytes, or {MOST_UNPACKED} unpacked"));
                }
            }
        }
        Ok(())
    }
}

impl Listed {
    /// The versions for a box of `platform` that is `hardware`.
    pub fn for_box(&self, platform: Platform, hardware: &[String]) -> impl Iterator<Item = &ListedVersion> {
        let here = move |v: &&ListedVersion| platform != Platform::Other && v.platform == platform;
        self.versions.iter().filter(here).filter(move |v| v.needs.is_for(hardware))
    }

    /// The newest version for a box of `platform` that is `hardware`, of those that speak one of
    /// `interfaces` and need nothing this Wrenway doesn't know: the one the router installs. One that
    /// `failed` there is taken only when there is no other.
    pub fn newest(
        &self,
        platform: Platform,
        hardware: &[String],
        interfaces: &[u32],
        failed: Option<&Version>,
    ) -> Option<&ListedVersion> {
        self.for_box(platform, hardware)
            .filter(|v| interfaces.contains(&v.interface) && v.needs.are_known())
            .max_by_key(|v| (Some(&v.version) != failed, &v.version))
    }
}

/// The index as a file, signed with `key` (PKCS#8), carrying the signers file `signers` (or none, an
/// empty one). An index that breaks the format's rules, or is larger than a router reads, isn't written.
pub fn write_index(index: &Index, key: &[u8], signers: &[u8]) -> std::io::Result<Vec<u8>> {
    index.check().map_err(std::io::Error::other)?;
    let bytes = serde_json::to_vec_pretty(index).expect("an index always serializes");
    let mut writer = Writer::new(Vec::new());
    write_signed(&mut writer, [INDEX, INDEX_SIGNATURE], INDEX_PURPOSE, &bytes, key, signers)?;
    writer.finish()
}

/// Reads an index from `from`, checked as far as it can be by itself: signed by a key `trust` gives,
/// and by the format's rules. That it is no older than the newest seen ([`Index::serial`]) is the
/// caller's to check.
pub fn read_index(from: impl Read, trust: &Trust) -> Result<Index, Refusal> {
    let [bytes, ..] = read_signed(&mut Reader::new(from), [INDEX, INDEX_SIGNATURE], INDEX_PURPOSE, trust)?;
    let index: Index = parse(&bytes)?;
    index.check().map_err(Refusal::Invalid)?;
    Ok(index)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wrenway_upgrade_file::{new_key, public_key};

    use super::*;
    use crate::{FORMAT, MOST_DOCUMENT, SIGNERS, sign};

    fn version(version: &str, platform: Platform, interface: u32) -> ListedVersion {
        let version: Version = version.parse().unwrap();
        ListedVersion {
            file: file_name(&"example".parse().unwrap(), &version, platform),
            version,
            platform,
            interface,
            needs: Needs::default(),
            size: 1000,
            unpacked: 3000,
            sha256: "ab".repeat(32),
        }
    }

    fn index() -> Index {
        Index {
            format: FORMAT,
            serial: 7,
            plugins: vec![
                Listed {
                    id: "example".parse().unwrap(),
                    name: "Example".into(),
                    summary: "Says hello.".into(),
                    versions: vec![
                        version("1.9.0", Platform::Arm64, 1),
                        version("1.10.0", Platform::Arm64, 1),
                        version("2.0.0", Platform::Arm64, 2),
                        version("1.11.0", Platform::X86_64, 1),
                    ],
                    withdrawn: vec!["example-1.12.0-arm64.wrenway-plugin".into()],
                    replaced_by: None,
                },
                Listed {
                    id: "old-example".parse().unwrap(),
                    name: "Old example".into(),
                    summary: "Said hello.".into(),
                    versions: vec![],
                    withdrawn: vec![],
                    replaced_by: Some("example".parse().unwrap()),
                },
            ],
        }
    }

    fn trust(key: &[u8]) -> Trust {
        Trust { signers: None, keys: vec![public_key(key).unwrap()] }
    }

    /// `json` in an index's archive, signed for `purpose` with `key`.
    fn signed(json: &Value, purpose: &[u8], key: &[u8]) -> Vec<u8> {
        let bytes = serde_json::to_vec(json).unwrap();
        let signature = sign(purpose, &bytes, key).unwrap();
        let mut writer = Writer::new(Vec::new());
        for (name, bytes) in [(INDEX, &bytes), (INDEX_SIGNATURE, &signature), (SIGNERS, &vec![])] {
            writer.member(name, bytes.len() as u64, &mut &bytes[..]).unwrap();
        }
        writer.finish().unwrap()
    }

    #[test]
    fn an_index_signed_by_a_key_the_router_takes_reads_as_it_was_written() {
        let key = new_key();
        let file = write_index(&index(), &key, b"").unwrap();
        assert_eq!(read_index(&file[..], &trust(&key)), Ok(index()));
        assert_eq!(read_index(&file[..], &trust(&new_key())), Err(Refusal::NotSigned));
        assert_eq!(read_index(&file[..], &Trust::default()), Err(Refusal::NotSigned));
    }

    #[test]
    fn the_newest_version_that_fits_is_the_one_to_install() {
        let index = index();
        let example = index.plugin(&"example".parse().unwrap()).unwrap();
        let but = |platform, interfaces: &[u32], failed: Option<&str>| {
            let failed = failed.map(|v| v.parse().unwrap());
            example.newest(platform, &[], interfaces, failed.as_ref()).map(|v| v.version.to_string())
        };
        let newest = |platform, interfaces: &[u32]| but(platform, interfaces, None);
        assert_eq!(newest(Platform::Arm64, &[1]).unwrap(), "1.10.0", "by number, and 2.0.0 speaks another interface");
        assert_eq!(newest(Platform::Arm64, &[1, 2]).unwrap(), "2.0.0");
        assert_eq!(newest(Platform::X86_64, &[1]).unwrap(), "1.11.0");
        assert_eq!(newest(Platform::X86_64, &[2]), None);
        assert_eq!(but(Platform::Arm64, &[1], Some("1.10.0")).unwrap(), "1.9.0", "one that failed is passed over");
        assert_eq!(but(Platform::Arm64, &[1], Some("1.9.0")).unwrap(), "1.10.0");
        assert_eq!(but(Platform::X86_64, &[1], Some("1.11.0")).unwrap(), "1.11.0", "unless it is the only one");
        assert_eq!(index.plugins[1].newest(Platform::Arm64, &[], &[1], None), None, "no longer made");
        assert_eq!(index.plugin(&"unknown".parse().unwrap()), None);
    }

    #[test]
    fn a_version_for_other_hardware_or_with_a_need_not_known_is_passed_over() {
        let mut index = index();
        let needs = |json: Value| -> Needs { serde_json::from_value(json).unwrap() };
        index.plugins[0].versions[2].needs = needs(json!({ "hardware": ["raspberry-pi"] }));
        let newest = |index: &Index, hardware: &[&str]| {
            let hardware: Vec<String> = hardware.iter().map(|kind| kind.to_string()).collect();
            index.plugins[0].newest(Platform::Arm64, &hardware, &[1, 2], None).map(|v| v.version.to_string())
        };
        assert_eq!(newest(&index, &["raspberry-pi"]).unwrap(), "2.0.0");
        assert_eq!(newest(&index, &[]).unwrap(), "1.10.0");
        index.plugins[0].versions[2].needs = needs(json!({ "graphics": true }));
        assert_eq!(newest(&index, &["raspberry-pi"]).unwrap(), "1.10.0");
    }

    #[test]
    fn a_plugins_signature_is_none_of_an_index() {
        let key = new_key();
        let file = signed(&json!(index()), crate::PLUGIN_PURPOSE, &key);
        assert_eq!(read_index(&file[..], &trust(&key)), Err(Refusal::NotSigned));
        let bare = signed(&json!(index()), b"", &key);
        assert_eq!(read_index(&bare[..], &trust(&key)), Err(Refusal::NotSigned));
    }

    #[test]
    fn anything_but_an_index_is_unreadable_and_a_large_one_isnt_read_whole() {
        let trust = trust(&new_key());
        for bytes in [&b""[..], b"not an index", &[0; 2048]] {
            assert!(matches!(read_index(bytes, &trust), Err(Refusal::Unreadable(_))));
        }
        // A member that says it is large, and an endless stream behind it.
        let mut large = Writer::new(Vec::new());
        large.member(INDEX, MOST_DOCUMENT + 1, &mut std::io::repeat(b' ')).unwrap();
        let endless = std::io::Cursor::new(large.finish().unwrap()).chain(std::io::repeat(0));
        assert!(matches!(read_index(endless, &trust), Err(Refusal::Unreadable(_))));
    }

    #[test]
    fn an_index_larger_than_a_router_reads_isnt_written() {
        let key = new_key();
        let mut large = index();
        large.plugins[0].versions = (0..4000).map(|n| version(&format!("1.{n}.0"), Platform::Arm64, 1)).collect();
        assert!(write_index(&large, &key, b"").unwrap_err().to_string().contains("too large"));
        large.plugins[0].versions.truncate(2000);
        assert!(read_index(&write_index(&large, &key, b"").unwrap()[..], &trust(&key)).is_ok());
    }

    #[test]
    fn a_signed_index_that_breaks_the_rules_is_refused_whole() {
        let key = new_key();
        let refusal = |change: &dyn Fn(&mut Value)| {
            let mut json = json!(index());
            change(&mut json);
            read_index(&signed(&json, INDEX_PURPOSE, &key)[..], &trust(&key)).unwrap_err()
        };
        assert_eq!(refusal(&|j| j["format"] = json!(2)), Refusal::AnotherFormat(2));
        let invalid = |change: &dyn Fn(&mut Value)| match refusal(change) {
            Refusal::Invalid(why) => why,
            other => panic!("{other:?}"),
        };
        assert!(invalid(&|j| j["plugins"][1]["id"] = json!("example")).contains("twice"));
        assert!(invalid(&|j| j["plugins"][0]["id"] = json!("../example")).contains("no plugin id"));
        assert!(invalid(&|j| j["plugins"][0]["name"] = json!("Ex\u{7}ample")).contains("name"));
        let elsewhere = json!("../../example-1.9.0-arm64.wrenway-plugin");
        assert!(invalid(&|j| j["plugins"][0]["versions"][0]["file"] = elsewhere.clone()).contains("another name"));
        assert!(
            invalid(&|j| j["plugins"][0]["versions"][1] = j["plugins"][0]["versions"][0].clone()).contains("twice")
        );

        let sized = |field: &str, value: Value| invalid(&|j| j["plugins"][0]["versions"][0][field] = value.clone());
        assert!(sized("sha256", json!("../x")).contains("no SHA-256"));
        assert!(sized("sha256", json!("AB".repeat(32))).contains("no SHA-256"));
        assert!(sized("size", json!(MOST_FILE + 1)).contains("takes more"));
        assert!(sized("unpacked", json!(MOST_UNPACKED + 1)).contains("takes more"));
        assert!(sized("unpacked", json!(u64::MAX)).contains("takes more"));

        let mut two = index();
        two.plugins[1].id = "example".parse().unwrap();
        assert!(write_index(&two, &key, b"").is_err(), "and it isn't written either");
    }

    #[test]
    fn what_a_later_wrenway_adds_doesnt_keep_this_one_from_reading_the_index() {
        let key = new_key();
        let mut json = json!(index());
        json["news"] = json!("something new");
        json["plugins"][0]["versions"][0]["platform"] = json!("riscv64");
        json["plugins"][0]["versions"][0]["file"] = json!("example-1.9.0-riscv64.wrenway-plugin");
        let read = read_index(&signed(&json, INDEX_PURPOSE, &key)[..], &trust(&key)).unwrap();
        assert_eq!(read.plugins[0].versions[0].platform, Platform::Other);
        assert_eq!(read.plugins[0].newest(Platform::Other, &[], &[1], None), None);
    }
}
