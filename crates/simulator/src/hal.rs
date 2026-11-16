//! The HAL that the core talks to: it answers the core's calls from the simulated world, and
//! prints each desired state it is handed.

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use tokio_stream::wrappers::BroadcastStream;
use wrenway_hal::{
    Alarm, ClockReading, Dhcp, Hal, HalError, Handshake, InternetOff, Networks, Observation, RateLimits, Reachability,
};

use crate::world::{self, World};

pub struct SimHal {
    pub world: Arc<World>,
    pub contract_version: u32,
}

#[async_trait]
impl Hal for SimHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        println!("core connected");
        Ok(Handshake {
            contract_version: self.contract_version,
            product: "wrenway-simulator".into(),
            ports: world::PORTS.collect(),
        })
    }

    /// The simulated clock: the OS's, unless someone set it (`wrenway-sim clock`).
    async fn now(&self) -> Result<ClockReading, HalError> {
        Ok(self.world.clock())
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let (known, live) = self.world.observe();
        let live = BroadcastStream::new(live).filter_map(|o| async { o.ok() });
        Ok(futures_util::stream::iter(known).chain(live).boxed())
    }

    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        println!("core handed networks: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_networks(desired);
        Ok(())
    }

    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        println!("core handed reachability: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_reachability(desired);
        Ok(())
    }

    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        println!("core handed rate limits: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_rate_limits(desired);
        Ok(())
    }

    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        println!("core handed DHCP: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_dhcp(desired);
        Ok(())
    }

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        println!("core handed internet off: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_internet_off(desired);
        Ok(())
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        println!("core set the alarm: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_alarm(desired);
        Ok(())
    }
}
