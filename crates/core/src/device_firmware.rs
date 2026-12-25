//! The firmware of adopted switches and access points (#416, ADR 0021): where their makers' files come
//! from, which newer version the router offers and which it installs by itself, and what each item shows
//! of it. Upgrading one is the engine's (`engine::device_firmware`), and how, its driver's.
//!
//! **By the router's own ring** ([`Ring`]), as the router's own versions: on Stable fixes alone, once
//! they have been out as long as the router's own wait; on Nightly also a new release line this Wrenway
//! was tested with; on Canary everything. The owner may install the rest by hand.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use wrenway_adoption::{
    FirmwareFile, FirmwareRelease, FirmwareStep, FirmwareTrouble, Internet, ModelSpec, ModelSupport, Page,
    firmware_token,
};

use crate::{
    adoption::{Adoptions, Catalog},
    fetching::{Place, Trouble},
    releases::{SPARE, STABLE_WAITS, free},
    resources::{AdoptionState, DeviceUpgrade, Infrastructure, NewerFirmware},
    state::{InfrastructureId, Ring, State},
};

/// The largest page of a maker's site the core reads: OpenWrt's list of images for a target takes 1 MB.
const MOST_PAGE: u64 = 8 * 1024 * 1024;

/// The largest file the core fetches: Zyxel's largest for an access point takes 60 MB.
const MOST_FILE: u64 = 256 * 1024 * 1024;

/// The makers' own sites, or a folder on this computer in their place.
pub struct Makers {
    from: Place,
    /// A page or a file that brings no more than a trickle for this long is given up.
    stalled: Duration,
}

impl Makers {
    /// Their own sites, over HTTPS.
    pub fn on_the_web(stalled: Duration) -> Result<Makers, String> {
        Ok(Makers { from: Place::the_web()?, stalled })
    }

    /// The folder on this computer at the absolute path `folder`, where the file of each address is at
    /// its host and path ([`file_of`]): the hardware simulator's, or a test's.
    pub fn in_folder(folder: &Path, stalled: Duration) -> Result<Makers, String> {
        Ok(Makers { from: Place::named(&folder.to_string_lossy())?, stalled })
    }

    /// What `address` is called where it comes from.
    fn name(&self, address: &str) -> Result<String, FirmwareTrouble> {
        match (address.starts_with("https://"), self.from.is_web()) {
            (false, _) => Err(FirmwareTrouble::Internet(format!("{address} isn't an https:// address"))),
            (true, true) => Ok(address.into()),
            (true, false) => Ok(file_of(address).to_string_lossy().into_owned()),
        }
    }

    async fn page(&self, address: &str, body: Option<String>) -> Result<Page, FirmwareTrouble> {
        let page = self.from.page(&self.name(address)?, body, MOST_PAGE, self.stalled).await;
        let page = page.map_err(|e| FirmwareTrouble::Internet(e.to_string()))?;
        Ok(Page { status: page.status, body: page.body, modified: page.modified })
    }

    /// Fetches `file` to `to`, and checks that it is the one its maker names. `progress` hears how much
    /// of it is here, in percent. One that isn't it, or didn't come whole, is deleted again.
    pub async fn file(&self, file: &FirmwareFile, to: &Path, progress: impl FnMut(u32)) -> Result<(), Trouble> {
        let fetched = self.whole(file, to, progress).await;
        if fetched.is_err() {
            let _ = tokio::fs::remove_file(to).await;
        }
        fetched
    }

    async fn whole(&self, file: &FirmwareFile, to: &Path, mut progress: impl FnMut(u32)) -> Result<(), Trouble> {
        let name = self.name(&file.address).map_err(|e| Trouble::Refused(e.to_string()))?;
        let most = file.size.unwrap_or(MOST_FILE);
        if most > MOST_FILE {
            return Err(Trouble::Refused(format!("{name}: it is too large")));
        }
        if to.parent().and_then(free).is_some_and(|free| free < most + SPARE) {
            return Err(Trouble::Failed(format!("{name}: there isn't enough room on the router's disk")));
        }
        let told = file.size;
        let progress = |here: u64, of: Option<u64>| {
            if let Some(of) = told.or(of).filter(|of| *of > 0) {
                progress(u32::try_from(here.min(of) * 100 / of).unwrap_or(100));
            }
        };
        let (sha256, size) = self.from.up_to(&name, most, to, self.stalled, progress).await?;
        if told.is_some_and(|told| size < told) {
            return Err(Trouble::Unreachable(format!("{name}: only {size} bytes of {most} came")));
        }
        if sha256 != file.sha256 {
            return Err(Trouble::Refused(format!("{name}: it isn't the file its maker names")));
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl Internet for Makers {
    async fn get(&self, address: &str) -> Result<Page, FirmwareTrouble> {
        self.page(address, None).await
    }

    async fn post(&self, address: &str, body: String) -> Result<Page, FirmwareTrouble> {
        self.page(address, Some(body)).await
    }
}

/// The file in a folder for `address`: its host, then its path, a query part of the last name, and
/// `_` for whatever a file name is better without.
fn file_of(address: &str) -> PathBuf {
    let plain = |c: char| if c.is_ascii_alphanumeric() || ".-_()".contains(c) { c } else { '_' };
    let address = address.strip_prefix("https://").unwrap_or(address);
    let parts = address.split('/').map(|part| part.chars().map(plain).collect::<String>());
    parts.filter(|part| !matches!(part.as_str(), "" | "." | "..")).collect()
}

/// What the router found of one adopted item's newer firmware since it started: live state, in memory.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// The version it ran then.
    pub running: Option<String>,
    /// The newer ones its maker had, oldest first; `None` where its driver can't look.
    pub newer: Option<Vec<FirmwareRelease>>,
    /// When they last came.
    pub came: Option<tokio::time::Instant>,
    /// Whether its maker's site couldn't be read the last time.
    pub unreachable: bool,
}

/// Whether a router on `ring` installs `release` on a device of `model` by itself, once it has been out
/// long enough.
fn suits(release: &FirmwareRelease, ring: Ring, model: Option<&ModelSpec>) -> bool {
    let fix = release.step == FirmwareStep::Fix;
    match ring {
        Ring::Stable => fix,
        Ring::Nightly => {
            fix || model.is_some_and(|m| m.support(Some(&release.version), false) == ModelSupport::Confirmed)
        }
        Ring::Canary => true,
    }
}

/// The version a router on `ring` offers the owner for a device of `model`, of the `newer` ones, oldest
/// first: the newest it would install by itself, or else the newest fix, or else the newest.
pub fn offered<'a>(newer: &'a [FirmwareRelease], ring: Ring, model: Option<&ModelSpec>) -> Option<&'a FirmwareRelease> {
    let newest = |of: &dyn Fn(&FirmwareRelease) -> bool| newer.iter().rev().find(|release| of(release));
    newest(&|r| suits(r, ring, model)).or_else(|| newest(&|r| r.step == FirmwareStep::Fix)).or(newer.last())
}

/// The version a router on `ring` installs on a device of `model` by itself at `now`, of the `newer`
/// ones, oldest first, none of those `failed` already.
pub fn takes_by_itself<'a>(
    newer: &'a [FirmwareRelease],
    ring: Ring,
    model: Option<&ModelSpec>,
    failed: &[String],
    now: jiff::Timestamp,
) -> Option<&'a FirmwareRelease> {
    let out = |release: &FirmwareRelease| {
        // One its maker gives no date for is as good as published now.
        ring != Ring::Stable || release.published_at.is_some_and(|at| now.duration_since(at) >= STABLE_WAITS)
    };
    let takes = |r: &&FirmwareRelease| r.installs && suits(r, ring, model) && out(r) && !failed.contains(&r.version);
    newer.iter().rev().find(takes)
}

/// Why the upgrade to `version` didn't work, as the owner reads it.
pub fn failure(version: &str, why: &str) -> String {
    format!("The upgrade to {version} failed: {}.", why.trim_end_matches('.'))
}

/// Shows on each adopted item the version it runs (`read`, as last read of it), the newer one there is,
/// and how its last upgrade went.
pub fn annotate(
    items: &mut [Infrastructure],
    state: &State,
    adoptions: &Adoptions,
    catalog: &Catalog,
    read: &BTreeMap<InfrastructureId, String>,
) {
    for item in items.iter_mut() {
        let Some(adoption) = item.status.adoption.as_mut().filter(|a| a.state == AdoptionState::Adopted) else {
            continue;
        };
        let found = adoptions.firmware.get(&item.id);
        let running = read.get(&item.id).or(found.and_then(|found| found.running.as_ref()));
        let running = running.map(|running| firmware_token(running).to_string());
        if running.is_some() {
            adoption.firmware = running.clone();
        }
        let model = catalog.lookup(item.status.model.as_deref()).map(|(_, model)| model);
        let newer = found
            // Upgraded meanwhile by hand, what was found is of the version before.
            .filter(|found| found.running.as_deref().map(firmware_token) == running.as_deref())
            .and_then(|found| offered(found.newer.as_deref()?, state.firmware.ring, model));
        let ended = adoptions.upgraded.get(&item.id);
        let address = item.status.hardware_address.as_deref().unwrap_or_default().to_ascii_lowercase();
        let kept = state.failed_upgrades.get(&address).filter(|kept| running.as_deref() != Some(&kept.version));
        let upgrading = adoptions.running.as_ref().filter(|r| r.item == item.id).map(|r| r.job.clone());
        let failure = match (&upgrading, ended) {
            (Some(_), _) => None,
            (None, Some((_, why))) => why.clone(),
            (None, None) => kept.map(|kept| failure(&kept.version, kept.why())),
        };
        let shown = DeviceUpgrade {
            newer: newer.map(|r| NewerFirmware { version: r.version.clone(), installs: r.installs }),
            upgrading: upgrading.is_some(),
            unreachable: found.is_some_and(|found| found.unreachable),
            failure,
            job: upgrading.or_else(|| ended.map(|(job, _)| job.clone())),
        };
        adoption.upgrade = Some(shown).filter(|shown| *shown != DeviceUpgrade::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str, step: FirmwareStep, published_at: Option<&str>) -> FirmwareRelease {
        let published_at = published_at.map(|at| at.parse().unwrap());
        FirmwareRelease { version: version.into(), step, published_at, installs: true }
    }

    /// A model tested with 26.06.0.
    fn model() -> ModelSpec {
        ModelSpec {
            pattern: wrenway_adoption::ModelPattern::Exact("OpenWrt switch".into()),
            kind: wrenway_adoption::DeviceKind::Switch,
            confirmed_firmware: vec!["25.12.6".into(), "26.06.0".into()],
            steps: Vec::new(),
            mac_authentication: wrenway_adoption::MacAuthSupport::Unknown,
            wifi: None,
            lldp_numeric_ports: None,
            ports: Default::default(),
            managed_on: Default::default(),
            poe: false,
            speed_test: false,
        }
    }

    #[test]
    fn each_ring_takes_of_a_device_what_it_takes_of_the_router() {
        use FirmwareStep::{Fix, NewLine};
        let newer = [
            release("25.12.7", Fix, Some("2030-01-01T00:00:00Z")),
            release("26.06.0", NewLine, Some("2030-01-01T00:00:00Z")),
            release("26.06.1", NewLine, Some("2030-01-01T00:00:00Z")),
        ];
        let now = |at: &str| at.parse::<jiff::Timestamp>().unwrap();
        let takes = |ring, failed: &[&str], at| {
            let failed: Vec<String> = failed.iter().map(|v| v.to_string()).collect();
            takes_by_itself(&newer, ring, Some(&model()), &failed, now(at)).map(|r| r.version.as_str())
        };
        assert_eq!(takes(Ring::Stable, &[], "2030-01-02T00:00:00Z"), None, "out for a day");
        assert_eq!(takes(Ring::Stable, &[], "2030-01-05T00:00:00Z"), Some("25.12.7"), "fixes alone");
        assert_eq!(takes(Ring::Nightly, &[], "2030-01-01T00:00:00Z"), Some("26.06.0"), "the newest tested");
        assert_eq!(takes(Ring::Nightly, &["26.06.0"], "2030-01-01T00:00:00Z"), Some("25.12.7"));
        assert_eq!(takes(Ring::Canary, &[], "2030-01-01T00:00:00Z"), Some("26.06.1"), "everything");

        let undated = [release("25.12.7", Fix, None)];
        let undated = takes_by_itself(&undated, Ring::Stable, None, &[], now("2030-01-05T00:00:00Z"));
        assert_eq!(undated, None);
        let told = [FirmwareRelease { installs: false, ..newer[0].clone() }];
        assert_eq!(takes_by_itself(&told, Ring::Canary, None, &[], now("2030-01-05T00:00:00Z")), None);
    }

    #[test]
    fn the_owner_is_offered_what_the_ring_takes_and_else_whatever_is_newer() {
        use FirmwareStep::{Fix, NewLine};
        let newer = [release("25.12.7", Fix, None), release("26.06.1", NewLine, None)];
        let offers = |newer: &[FirmwareRelease], ring| offered(newer, ring, Some(&model())).map(|r| r.version.clone());
        assert_eq!(offers(&newer, Ring::Stable).as_deref(), Some("25.12.7"));
        assert_eq!(offers(&newer, Ring::Nightly).as_deref(), Some("25.12.7"), "26.06.1 isn't tested");
        assert_eq!(offers(&newer, Ring::Canary).as_deref(), Some("26.06.1"));
        assert_eq!(offers(&newer[1..], Ring::Stable).as_deref(), Some("26.06.1"), "for the owner to choose");
        assert_eq!(offers(&[], Ring::Canary), None);
    }

    #[tokio::test]
    async fn a_file_is_taken_only_as_its_maker_names_it() {
        let folder = tempfile::tempdir().unwrap();
        let makers = Makers::in_folder(folder.path(), Duration::from_secs(5)).unwrap();
        let address = "https://download.example.com/a%20model/fw.zip".to_string();
        std::fs::create_dir_all(folder.path().join("download.example.com/a_20model")).unwrap();
        std::fs::write(folder.path().join("download.example.com/a_20model/fw.zip"), b"firmware").unwrap();
        let mut sum = wrenway_upgrade_file::Sha256::default();
        sum.update(b"firmware");
        let file = FirmwareFile { address, sha256: sum.finish(), size: None };
        let to = folder.path().join("fetched");
        makers.file(&file, &to, |_| {}).await.unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"firmware");

        let other = FirmwareFile { sha256: "ab".repeat(32), ..file.clone() };
        assert!(matches!(makers.file(&other, &to, |_| {}).await, Err(Trouble::Refused(_))));
        assert!(!to.exists(), "thrown away");
        let short = FirmwareFile { size: Some(9), ..file.clone() };
        assert!(matches!(makers.file(&short, &to, |_| {}).await, Err(Trouble::Unreachable(_))));
        let gone = FirmwareFile { address: "https://example.com/none.zip".into(), ..file };
        assert!(matches!(makers.file(&gone, &to, |_| {}).await, Err(Trouble::Unreachable(_))));
        assert_eq!(makers.get("https://example.com/none").await.unwrap().status, 404);
        assert!(makers.get("http://example.com/").await.is_err(), "HTTPS alone");
        assert_eq!(file_of("https://example.com/../../etc/passwd?a=b"), Path::new("example.com/etc/passwd_a_b"));
    }
}
