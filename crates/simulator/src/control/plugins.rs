//! `org.wrenway.simulator.Plugins`: the example plugin the simulator publishes and runs: what is on offer,
//! how it behaves, and the room and memory there are.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_fakes::plugins::{Listing, Program};
use wrenway_hal::PluginRefusal;

use crate::{plugins::SimPlugins, world::World};

pub struct PluginsInterface(pub Arc<World>);

/// Done.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Done {
    // What the simulator does from now on, in words.
    pub now: String,
}

#[zlink::interface("org.wrenway.simulator.Plugins", types = [PluginRefusal])]
impl PluginsInterface {
    /// The index lists `listing` from now on: a version, for the example up to that one; `others`, the
    /// example, one that takes more memory and one for a Raspberry Pi; `family-filter`, the family
    /// filter in its place; `newer-wrenway`, each version needs a newer Wrenway; `withdrawn`, another plugin took its place; or `unreachable`,
    /// there is no index. The core hears it when it next asks.
    async fn list(&self, listing: String) -> Result<Done, PluginsError> {
        let listing: Listing = listing.parse().map_err(|why| PluginsError::Invalid { why })?;
        self.plugins()?.published.lists(&listing).map_err(|e| PluginsError::Failed { why: e.to_string() })?;
        done(format!("the plugin index: {listing:?}"))
    }

    /// The example behaves as `program` says from now on, whichever version runs: `works`, `stops`,
    /// `hangs` or `hostile`. It is started again to do so. Null: as each version's own file says.
    async fn behave(&self, program: Option<String>) -> Result<Done, PluginsError> {
        let program = program.map(|p| p.parse::<Program>()).transpose().map_err(|why| PluginsError::Invalid { why })?;
        self.plugins()?.behaves(program);
        done(match program {
            Some(program) => format!("the example plugin: {program}"),
            None => "the example plugin does as each version's file says".into(),
        })
    }

    /// The box refuses, for `why`, each file of the example it is handed from now on. Null: it takes them.
    async fn refuse(&self, why: Option<PluginRefusal>) -> Result<Done, PluginsError> {
        self.plugins()?.refuses(why);
        done(match why {
            Some(why) => format!("the box refuses the example's files: {why:?}"),
            None => "the box takes the example's files".into(),
        })
    }

    /// The plugins' disk has `mib` MiB free.
    async fn room(&self, mib: u32) -> Result<Done, PluginsError> {
        self.plugins()?.host.has_free(u64::from(mib) << 20);
        done(format!("the plugins' disk has {mib} MiB free"))
    }

    /// The plugins may use `mib` MiB of memory together.
    async fn memory(&self, mib: u32) -> Result<Done, PluginsError> {
        self.plugins()?.host.has_memory(mib);
        done(format!("the plugins have {mib} MiB of memory"))
    }
}

impl PluginsInterface {
    fn plugins(&self) -> Result<&SimPlugins, PluginsError> {
        self.0.plugins().ok_or_else(|| PluginsError::Failed { why: "this box takes no plugins".into() })
    }
}

fn done(now: String) -> Result<Done, PluginsError> {
    println!("{now}");
    Ok(Done { now })
}

#[zlink::proxy("org.wrenway.simulator.Plugins")]
pub trait PluginsProxy {
    async fn list(&mut self, listing: &str) -> zlink::Result<Result<Done, PluginsError>>;
    async fn behave(&mut self, program: Option<&str>) -> zlink::Result<Result<Done, PluginsError>>;
    async fn refuse(&mut self, why: Option<PluginRefusal>) -> zlink::Result<Result<Done, PluginsError>>;
    async fn room(&mut self, mib: u32) -> zlink::Result<Result<Done, PluginsError>>;
    async fn memory(&mut self, mib: u32) -> zlink::Result<Result<Done, PluginsError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Plugins")]
pub enum PluginsError {
    /// Not one of the words it takes.
    Invalid { why: String },
    /// This computer failed at it.
    Failed { why: String },
}
