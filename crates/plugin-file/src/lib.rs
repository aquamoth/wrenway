//! The plugin file, `<id>-<version>-<platform>.wrenway-plugin`, and the plugin index, `index.tar`
//! (`docs/design/plugins.md`, ADR 0017).
//!
//! - **The plugin file** ([`pack`], [`open`]) is a tar archive compressed with Zstandard: the
//!   [`Manifest`] as JSON, its signature, the signers file its build carried, and the plugin's files
//!   in the manifest's order. The router unpacks it ([`Opened::unpack_into`]) into a folder it can
//!   check again at any time ([`verify_folder`]):
//!
//!   ```text
//!   <version>/manifest.json, manifest.sig, signers.md   what the file said, as it said it
//!   <version>/root/                                     the plugin's files: its root folder as it runs
//!   ```
//!
//! - **The index** ([`write_index`], [`read_index`]) is a tar archive, uncompressed, of the
//!   [`Index`] as JSON, its signature and the signers file: which plugins there are, and where each
//!   version's file is.
//!
//! Both are signed with Ed25519 by the keys upgrade files are ([`wrenway_upgrade_file::Trust`]), each
//! over a line of its own first, so that no signature of one thing passes for another's. Nothing
//! that isn't signed is believed: what comes before the signature is read up to a limit, and the
//! manifest is the only word on what the archive holds.

mod file;
mod index;
mod manifest;
mod needs;
pub mod settings;

use std::{
    cmp::Ordering,
    fmt,
    io::{self, Read, Write},
    str::FromStr,
};

use serde::{Deserialize, Serialize};
pub use wrenway_upgrade_file::Trust;
use wrenway_upgrade_file::{Reader, Writer};

pub use file::{FAST, HARDEST, Opened, Packed, manifest_in, open, open_for, pack, verify_folder};
pub use index::{Index, Listed, ListedVersion, read_index, write_index};
pub use manifest::{File, Manifest, Source};
pub use needs::{Memory, Needs};
pub use settings::{Choice, Kind, Setting};

/// The format of both files that this crate writes and reads.
pub const FORMAT: u32 = 1;

/// A plugin file's extension.
pub const EXTENSION: &str = "wrenway-plugin";

/// The plugin index's file name.
pub const INDEX_FILE: &str = "index.tar";

/// The largest plugin index a router downloads: far more than some hundred plugins take.
pub const MOST_INDEX_FILE: u64 = 2 * 1024 * 1024;

/// What a manifest's signature covers before the manifest's bytes.
pub const PLUGIN_PURPOSE: &[u8] = b"wrenway-plugin-v1\n";

/// What an index's signature covers before the index's bytes.
pub const INDEX_PURPOSE: &[u8] = b"wrenway-plugin-index-v1\n";

/// The names in the plugin file, before the plugin's own files, and in an unpacked version's folder.
pub const MANIFEST: &str = "manifest.json";
pub const SIGNATURE: &str = "manifest.sig";
pub const SIGNERS: &str = "signers.md";

/// The folder of the plugin's own files in an unpacked version's folder: its root as it runs.
pub const ROOT: &str = "root";

/// The one program a plugin starts by, at the top of its files.
pub const PROGRAM: &str = "plugin";

/// The names in the index, before the signers file.
const INDEX: &str = "index.json";
const INDEX_SIGNATURE: &str = "index.sig";

/// The largest document, signature and signers file read before their signature is checked.
const MOST_DOCUMENT: u64 = 1024 * 1024;
const MOST_SIGNATURE: u64 = 1024;
const MOST_SIGNERS: u64 = 768 * 1024;

/// The largest plugin file an index lists, and the most a plugin's files take on the disk together.
const MOST_FILE: u64 = 1024 * 1024 * 1024;
const MOST_UNPACKED: u64 = 1024 * 1024 * 1024;

/// A plugin's name for Wrenway, such as `tailscale`: 2 to 24 of `a-z`, `0-9` and `-`, starting with a
/// letter. It names a folder, a systemd unit and a user (`plugin-<id>`, and a user's name ends at 31).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PluginId(String);

impl PluginId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for PluginId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let ok = (2..=24).contains(&s.len())
            && s.starts_with(|c: char| c.is_ascii_lowercase())
            && s.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
        ok.then(|| PluginId(s.into()))
            .ok_or_else(|| format!("{s:?} is no plugin id: 2 to 24 of a-z, 0-9 and -, starting with a letter"))
    }
}

/// A plugin's version: three numbers with an optional pre-release (`1.2.0`, `1.3.0-rc.1`), spelled in
/// the one way semantic versioning allows, so that two are equal only when their text is. It names a
/// folder too. Versions are ordered as semantic versioning orders them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version(String);

impl Version {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for Version {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        // Short enough for a number to fit in a u64, which the comparison needs.
        fn number(s: &str) -> bool {
            (1..=18).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
        }
        fn identifier(s: &str) -> bool {
            match s.bytes().all(|b| b.is_ascii_digit()) {
                true => number(s),
                false => s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            }
        }
        let (numbers, pre) = s.split_once('-').map_or((s, None), |(numbers, pre)| (numbers, Some(pre)));
        let ok = s.len() <= 64
            && numbers.split('.').count() == 3
            && numbers.split('.').all(number)
            && pre.is_none_or(|pre| pre.split('.').all(identifier));
        ok.then(|| Version(s.into()))
            .ok_or_else(|| format!("{s:?} is no version: three numbers with an optional pre-release, as in 1.2.0-rc.1"))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        wrenway_upgrade_file::compare(&self.0, &other.0)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Both are text that was checked: written as it is, and read by checking it again.
macro_rules! checked_text {
    ($type:ty) => {
        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl TryFrom<String> for $type {
            type Error = String;

            fn try_from(s: String) -> Result<Self, String> {
                s.parse()
            }
        }

        impl From<$type> for String {
            fn from(checked: $type) -> String {
                checked.0
            }
        }
    };
}
checked_text!(PluginId);
checked_text!(Version);

/// What a plugin is built for: a processor. What else it needs of the router is in its [`Needs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Platform {
    #[serde(rename = "x86-64")]
    X86_64,
    #[serde(rename = "arm64")]
    Arm64,
    /// One a later Wrenway runs on, which this one doesn't know: an index may list it.
    #[serde(other, rename = "other")]
    Other,
}

impl Platform {
    /// The platform this program was built for.
    pub fn here() -> Platform {
        match std::env::consts::ARCH {
            "x86_64" => Platform::X86_64,
            "aarch64" => Platform::Arm64,
            _ => Platform::Other,
        }
    }

    /// Its name, as the manifest and the file's name spell it.
    pub fn name(self) -> &'static str {
        match self {
            Platform::X86_64 => "x86-64",
            Platform::Arm64 => "arm64",
            Platform::Other => "other",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A plugin file's name: `example-1.2.0-arm64.wrenway-plugin`.
pub fn file_name(id: &PluginId, version: &Version, platform: Platform) -> String {
    format!("{id}-{version}-{platform}.{EXTENSION}")
}

/// Why the router doesn't take a plugin file, an unpacked version or an index.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// It isn't one, or it breaks off before its signature.
    #[error("isn't readable: {0}")]
    Unreadable(String),
    /// Not signed by a key the router takes, or changed since.
    #[error("isn't signed by a key this router takes")]
    NotSigned,
    /// Signed, but of a format this version doesn't know.
    #[error("is of format {0}, which this version doesn't know")]
    AnotherFormat(u32),
    /// Signed, but it breaks a rule of the format.
    #[error("breaks the format's rules: {0}")]
    Invalid(String),
    /// Another plugin's, or another version, than the one asked for.
    #[error("is {0}")]
    AnotherPlugin(String),
    /// Built for another platform.
    #[error("is for another platform")]
    AnotherPlatform,
    /// A file isn't as the signed manifest says.
    #[error("isn't as its manifest says: {0}")]
    Damaged(String),
    /// The disk is full.
    #[error("doesn't fit on the disk")]
    NoSpace,
    /// The disk or the operating system failed, reading or writing: no fault of the file's, and trying
    /// again may help.
    #[error("can't be read or written: {0}")]
    Failed(String),
}

/// Writes what each archive starts with: `document` and its signature, for `purpose` with `key`, by
/// `names`, and the signers file `signers`. Fails for one larger than [`read_signed`] takes.
fn write_signed(
    archive: &mut Writer<impl Write>,
    names: [&str; 2],
    purpose: &[u8],
    document: &[u8],
    key: &[u8],
    signers: &[u8],
) -> io::Result<()> {
    let signature = sign(purpose, document, key)?;
    let [name, signature_name] = names;
    for (name, bytes, most) in [
        (name, document, MOST_DOCUMENT),
        (signature_name, &signature[..], MOST_SIGNATURE),
        (SIGNERS, signers, MOST_SIGNERS),
    ] {
        if bytes.len() as u64 > most {
            return Err(io::Error::other(format!("{name} is too large: {} bytes, not {most} at most", bytes.len())));
        }
        archive.member(name, bytes.len() as u64, &mut &bytes[..])?;
    }
    Ok(())
}

/// Reads what [`write_signed`] writes, the document, its signature and the signers file, and checks the
/// signature with the keys `trust` gives.
fn read_signed(
    archive: &mut Reader<impl Read>,
    names: [&str; 2],
    purpose: &[u8],
    trust: &Trust,
) -> Result<[Vec<u8>; 3], Refusal> {
    let mut small = |name, most| archive.small(name, most).map_err(|e| cant_read(e, Refusal::Unreadable));
    let [name, signature_name] = names;
    let document = small(name, MOST_DOCUMENT)?;
    let signature = small(signature_name, MOST_SIGNATURE)?;
    let signers = small(SIGNERS, MOST_SIGNERS)?;
    check_signed(purpose, &document, &signature, &signers, trust)?;
    Ok([document, signature, signers])
}

/// What `e`, met while reading, says of the file: `bad` when it is the file's own fault, such as one that
/// breaks off. An error of the operating system's isn't, except that something isn't there.
fn cant_read(e: io::Error, bad: impl FnOnce(String) -> Refusal) -> Refusal {
    let missing = matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory);
    match e.raw_os_error() {
        Some(_) if !missing => Refusal::Failed(e.to_string()),
        _ => bad(e.to_string()),
    }
}

/// Whether `document` is signed for `purpose` by a key `trust` gives, and of a format this version
/// reads. Nothing in it is believed before that.
fn check_signed(
    purpose: &[u8],
    document: &[u8],
    signature: &[u8],
    signers: &[u8],
    trust: &Trust,
) -> Result<(), Refusal> {
    let signed = [purpose, document].concat();
    if !wrenway_upgrade_file::verify(&signed, signature, &trust.keys_for(signers)) {
        return Err(Refusal::NotSigned);
    }
    // The format alone first: another may hold anything else.
    #[derive(Deserialize)]
    struct Format {
        format: u32,
    }
    let Format { format } = parse(document)?;
    if format != FORMAT {
        return Err(Refusal::AnotherFormat(format));
    }
    Ok(())
}

fn parse<'a, T: Deserialize<'a>>(document: &'a [u8]) -> Result<T, Refusal> {
    serde_json::from_slice(document).map_err(|e| Refusal::Invalid(e.to_string()))
}

fn sign(purpose: &[u8], document: &[u8], key: &[u8]) -> io::Result<Vec<u8>> {
    wrenway_upgrade_file::sign(&[purpose, document].concat(), key).map_err(io::Error::other)
}

/// Whether `text` is one line a person can read: something, at most `most` characters, and no
/// control character.
fn one_line(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= most && !text.chars().any(char::is_control)
}

/// Whether `text` is a SHA-256 as this format spells one.
fn check_sha256(text: &str) -> Result<(), String> {
    let ok = text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    ok.then_some(()).ok_or_else(|| "it has no SHA-256, 64 lowercase hex digits".into())
}

/// The rules for what a person reads of a plugin, in its manifest and in the index.
fn check_words(name: &str, summary: &str) -> Result<(), String> {
    if !one_line(name, 40) {
        return Err("its name isn't one line of at most 40 characters".into());
    }
    if !one_line(summary, 120) {
        return Err("its summary isn't one line of at most 120 characters".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_id_is_short_plain_and_starts_with_a_letter() {
        for ok in ["ab", "tailscale", "x-1", "a23456789012345678901234"] {
            assert_eq!(ok.parse::<PluginId>().unwrap().to_string(), ok);
        }
        for bad in
            ["", "a", "1a", "-a", "Tail", "a_b", "a.b", "a/b", "..", "a b", "å1", "a234567890123456789012345", "ab\n"]
        {
            assert!(bad.parse::<PluginId>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_version_is_three_numbers_with_an_optional_pre_release() {
        for ok in ["0.0.0", "1.2.0", "10.20.30", "1.0.0-rc1", "1.0.0-rc.1", "1.0.0-0.a-b"] {
            assert_eq!(ok.parse::<Version>().unwrap().to_string(), ok);
        }
        let long = format!("1.0.0-{}", "a".repeat(60));
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.2.x",
            "1.2.3-",
            "1.2.3-a..b",
            "1.2.3-01",
            "1.2.3+build",
            "1.2.3-a/b",
            "../1.2.3",
            "1.2.3 ",
            "+1.2.3",
            "1.2.99999999999999999999",
            &long,
        ] {
            assert!(bad.parse::<Version>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn versions_are_ordered_by_number_and_a_pre_release_comes_before_its_release() {
        let mut versions: Vec<Version> =
            ["1.10.0", "1.2.0", "1.2.0-rc.10", "1.2.0-rc.9", "0.9.9"].map(|v| v.parse().unwrap()).into();
        versions.sort();
        assert_eq!(
            versions.iter().map(Version::as_str).collect::<Vec<_>>(),
            ["0.9.9", "1.2.0-rc.9", "1.2.0-rc.10", "1.2.0", "1.10.0"]
        );
    }

    #[test]
    fn an_id_or_a_version_that_breaks_the_rules_doesnt_read_from_json_either() {
        assert!(serde_json::from_str::<PluginId>("\"tailscale\"").is_ok());
        assert!(serde_json::from_str::<PluginId>("\"../etc\"").is_err());
        assert!(serde_json::from_str::<Version>("\"1.2\"").is_err());
    }

    #[test]
    fn a_files_name_says_the_plugin_the_version_and_the_platform() {
        let (id, version) = ("example".parse().unwrap(), "1.2.0".parse().unwrap());
        assert_eq!(file_name(&id, &version, Platform::X86_64), "example-1.2.0-x86-64.wrenway-plugin");
        assert_eq!(file_name(&id, &version, Platform::Arm64), "example-1.2.0-arm64.wrenway-plugin");
    }

    #[test]
    fn an_unknown_platform_reads_as_another() {
        assert_eq!(serde_json::from_str::<Platform>("\"riscv64\"").unwrap(), Platform::Other);
        assert_eq!(serde_json::from_str::<Platform>("\"arm64\"").unwrap(), Platform::Arm64);
        assert_eq!(serde_json::to_string(&Platform::X86_64).unwrap(), "\"x86-64\"");
    }
}
