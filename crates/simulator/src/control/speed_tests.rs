//! `org.wrenway.simulator.SpeedTests`: what the speed tests measure from now on (#417).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::devices::normalise;
use crate::world::{Measures, World};

pub struct SpeedTestsInterface(pub Arc<World>);

/// What is measured now.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Set {
    pub target: String,
}

#[zlink::interface("org.wrenway.simulator.SpeedTests")]
impl SpeedTestsInterface {
    /// A test of `target` (`internet`, or a switch's or an access point's hardware address) measures
    /// `download_bps`, `upload_bps` and, of the internet, `delay_us` from now on.
    async fn measures(
        &self,
        target: String,
        download_bps: u64,
        upload_bps: u64,
        delay_us: u32,
    ) -> Result<Set, SpeedTestsError> {
        self.set(target, Ok(Measures { download_bps, upload_bps, delay_us }))
    }

    /// A test of `target` fails from now on, with `why` as the HAL says it: its code first, as in
    /// `busy: the test server takes no more tests for 57 minutes`.
    async fn fails(&self, target: String, why: String) -> Result<Set, SpeedTestsError> {
        self.set(target, Err(why))
    }
}

impl SpeedTestsInterface {
    fn set(&self, target: String, measures: Result<Measures, String>) -> Result<Set, SpeedTestsError> {
        let target = match target.as_str() {
            "internet" => target,
            _ => normalise(&target).ok_or(SpeedTestsError::InvalidTarget { target })?,
        };
        println!("a speed test of {target}: {measures:?}");
        self.0.set_speed_test(&target, measures);
        Ok(Set { target })
    }
}

#[zlink::proxy("org.wrenway.simulator.SpeedTests")]
pub trait SpeedTestsProxy {
    async fn measures(
        &mut self,
        target: &str,
        download_bps: u64,
        upload_bps: u64,
        delay_us: u32,
    ) -> zlink::Result<Result<Set, SpeedTestsError>>;
    async fn fails(&mut self, target: &str, why: &str) -> zlink::Result<Result<Set, SpeedTestsError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.SpeedTests")]
pub enum SpeedTestsError {
    /// Neither `internet` nor a hardware address.
    InvalidTarget { target: String },
}
