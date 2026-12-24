//! `org.wrenway.simulator.Releases`: the releases of Wrenway the simulator publishes, for a core started
//! with `--releases-from` on its folder.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_fakes::releases::Published;

use crate::world::World;

pub struct ReleasesInterface(pub Arc<World>);

/// Done.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Listed {
    // What the list says from now on, in words.
    pub now: String,
}

#[zlink::interface("org.wrenway.simulator.Releases")]
impl ReleasesInterface {
    /// `version` is published, as at `published_at` (RFC 3339, now unless given). `damaged`, its file isn't
    /// the one the list names. The core hears of it when it next asks.
    async fn publish(
        &self,
        version: String,
        published_at: Option<String>,
        damaged: Option<bool>,
    ) -> Result<Listed, ReleasesError> {
        let at = published_at.unwrap_or_else(|| jiff::Timestamp::now().to_string());
        at.parse::<jiff::Timestamp>().map_err(|e| ReleasesError::Invalid { why: format!("{at}: {e}") })?;
        let damaged = damaged.unwrap_or(false);
        let releases = self.releases()?;
        releases.withdraws(&version).map_err(failed)?;
        releases.publishes(&version, &at).map_err(failed)?;
        if damaged {
            releases.damages(&version).map_err(failed)?;
        }
        done(format!("{version} is published{}", if damaged { ", its file damaged" } else { "" }))
    }

    /// `version` is out of the list again.
    async fn withdraw(&self, version: String) -> Result<Listed, ReleasesError> {
        self.releases()?.withdraws(&version).map_err(failed)?;
        done(format!("{version} is withdrawn"))
    }

    /// There is no list, until the next release is published.
    async fn go_away(&self) -> Result<Listed, ReleasesError> {
        self.releases()?.is_unreachable().map_err(failed)?;
        done("the list of releases can't be reached".into())
    }
}

impl ReleasesInterface {
    fn releases(&self) -> Result<&Published, ReleasesError> {
        self.0.releases().ok_or_else(|| ReleasesError::Failed { why: "it publishes no releases".into() })
    }
}

fn failed(e: std::io::Error) -> ReleasesError {
    ReleasesError::Failed { why: e.to_string() }
}

fn done(now: String) -> Result<Listed, ReleasesError> {
    println!("{now}");
    Ok(Listed { now })
}

#[zlink::proxy("org.wrenway.simulator.Releases")]
pub trait ReleasesProxy {
    async fn publish(
        &mut self,
        version: &str,
        published_at: Option<&str>,
        damaged: Option<bool>,
    ) -> zlink::Result<Result<Listed, ReleasesError>>;
    async fn withdraw(&mut self, version: &str) -> zlink::Result<Result<Listed, ReleasesError>>;
    async fn go_away(&mut self) -> zlink::Result<Result<Listed, ReleasesError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Releases")]
pub enum ReleasesError {
    /// Not a time it can read.
    Invalid { why: String },
    /// This computer failed at it.
    Failed { why: String },
}
