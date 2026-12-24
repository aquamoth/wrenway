//! `org.wrenway.simulator.Makers`: the firmware the makers of switches and access points publish (#416),
//! for a core started with `--device-firmware-from` on the simulator's folder, and how an upgrade goes on
//! a switch or an access point it runs.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_fakes::makers::Makers;

use crate::world::{UpgradeGoes, World};

pub struct MakersInterface(pub Arc<World>);

/// Done.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Told {
    // What is so from now on, in words.
    pub now: String,
}

#[zlink::interface("org.wrenway.simulator.Makers")]
impl MakersInterface {
    /// OpenWrt releases `version` (`25.12.7`), as at `published_at` (RFC 3339, long ago unless given).
    async fn publish_openwrt(&self, version: String, published_at: Option<String>) -> Result<Told, MakersError> {
        let at = published_at.unwrap_or_else(|| "2030-01-01T10:00:00Z".into());
        let at = at.parse::<jiff::Timestamp>().map_err(|e| MakersError::Invalid { why: format!("{at}: {e}") })?;
        self.makers()?.openwrt(&version, at.into(), &[]).map_err(failed)?;
        done(format!("OpenWrt {version} is out"))
    }

    /// Zyxel publishes `version` (`V7.12(ACGE.1)`) for its model `model` (`NWA50AX PRO`), on `day`
    /// (`October 22, 2026`, the default).
    async fn publish_zyxel(&self, model: String, version: String, day: Option<String>) -> Result<Told, MakersError> {
        let day = day.unwrap_or_else(|| "October 22, 2026".into());
        self.makers()?.zyxel(&model, &version, &day).map_err(failed)?;
        done(format!("{version} is out for the {model}"))
    }

    /// The upgrades of the switch or access point `hardware_address` go `how` from now on: `well`,
    /// `refused`, `back` on the version it had, or `broken`.
    async fn upgrades_go(&self, hardware_address: String, how: String) -> Result<Told, MakersError> {
        let goes = match how.as_str() {
            "well" => UpgradeGoes::Well,
            "refused" => UpgradeGoes::Refused,
            "back" => UpgradeGoes::Back,
            "broken" => UpgradeGoes::Broken,
            _ => return Err(MakersError::Invalid { why: format!("{how}: well, refused, back or broken") }),
        };
        match self.0.upgrade_goes(&hardware_address, goes) {
            true => done(format!("{hardware_address}'s upgrades go {how}")),
            false => Err(MakersError::NoSuchItem { hardware_address }),
        }
    }
}

impl MakersInterface {
    fn makers(&self) -> Result<&Makers, MakersError> {
        self.0.makers().ok_or_else(|| MakersError::Failed { why: "it publishes no firmware".into() })
    }
}

fn failed(e: std::io::Error) -> MakersError {
    MakersError::Failed { why: e.to_string() }
}

fn done(now: String) -> Result<Told, MakersError> {
    println!("{now}");
    Ok(Told { now })
}

#[zlink::proxy("org.wrenway.simulator.Makers")]
pub trait MakersProxy {
    async fn publish_openwrt(
        &mut self,
        version: &str,
        published_at: Option<&str>,
    ) -> zlink::Result<Result<Told, MakersError>>;
    async fn publish_zyxel(
        &mut self,
        model: &str,
        version: &str,
        day: Option<&str>,
    ) -> zlink::Result<Result<Told, MakersError>>;
    async fn upgrades_go(&mut self, hardware_address: &str, how: &str) -> zlink::Result<Result<Told, MakersError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Makers")]
pub enum MakersError {
    /// Not something it can read.
    Invalid { why: String },
    /// It runs no OpenWrt switch or Zyxel NWA with that hardware address.
    NoSuchItem { hardware_address: String },
    /// This computer failed at it.
    Failed { why: String },
}
