//! Newer firmware of an adopted device (#416, ADR 0020): which versions its maker has out, where the
//! file for this very device is, and having the device install it.
//!
//! A driver knows its maker's addresses and what is there; the core fetches ([`Internet`]), decides
//! what is installed and when, and says how it went. A driver installs nothing it wasn't asked to.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::Failure;

/// How far a version is from the one a device runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirmwareStep {
    /// Of the same release line: fixes alone, such as 25.12.7 for 25.12.6.
    Fix,
    /// Of a later release line, with new features, such as 26.6.0 for 25.12.6.
    NewLine,
}

/// A version newer than the one a device runs, that its maker has out for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareRelease {
    /// As the device tells it once it runs it: the first word of [`crate::ItemReading::firmware`], and
    /// of [`crate::ModelSpec::confirmed_firmware`].
    pub version: String,
    pub step: FirmwareStep,
    /// When its maker published it, where that is told.
    pub published_at: Option<Timestamp>,
    /// Whether the driver can install it on this device; otherwise the owner does, on the device's own
    /// settings page.
    pub installs: bool,
}

/// What a driver found of a device's firmware.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareNews {
    /// What it runs, as in [`crate::ItemReading::firmware`].
    pub running: Option<String>,
    /// The newer versions its maker has out for it, oldest first, none further on than an upgrade may
    /// go at once; `None` where the driver doesn't know where to look.
    pub newer: Option<Vec<FirmwareRelease>>,
}

/// The file that holds a version for one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareFile {
    /// Its https:// address.
    pub address: String,
    /// Its SHA-256, as its maker says it: 64 lowercase hex digits. A file with another is thrown away.
    pub sha256: String,
    /// Its size in bytes, where its maker says it.
    pub size: Option<u64>,
}

/// Why newer firmware couldn't be found, or its file prepared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "trouble", content = "why", rename_all = "snake_case")]
pub enum FirmwareTrouble {
    /// Its maker's site couldn't be reached, or answered nothing that reads: it may work later.
    Internet(String),
    /// The device didn't answer, or not as it should.
    Device(Failure),
    /// Its maker has no such file for this device: a sentence for the owner.
    NoFile(String),
}

impl std::fmt::Display for FirmwareTrouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FirmwareTrouble::Internet(why) | FirmwareTrouble::NoFile(why) => f.write_str(why),
            FirmwareTrouble::Device(why) => why.fmt(f),
        }
    }
}

/// What a maker's site answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// The HTTP status.
    pub status: u16,
    pub body: Vec<u8>,
    /// When the site says it last changed (`Last-Modified`).
    pub modified: Option<Timestamp>,
}

impl Page {
    /// Its body as text, when the site had it (200).
    pub fn text(&self) -> Option<String> {
        (self.status == 200).then(|| String::from_utf8_lossy(&self.body).into_owned())
    }
}

/// The makers' sites, as the core reaches them for a driver: over HTTPS alone, the certificates
/// checked. Nothing of the household goes with a request but what the driver puts in it, which is
/// what the maker needs to know to say what is newer: the model, the version, the packages.
#[async_trait::async_trait]
pub trait Internet: Send + Sync {
    /// The page at `address`, whatever its status.
    async fn get(&self, address: &str) -> Result<Page, FirmwareTrouble>;

    /// What `address` answers to the JSON `body` posted to it, whatever its status.
    async fn post(&self, address: &str, body: String) -> Result<Page, FirmwareTrouble>;
}
