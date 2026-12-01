//! The contract, as the Debian HAL answers it.
//!
//! So far it answers the handshake with its ports, and the clock: the time now, and readings on the
//! observation stream when the alarm goes off or the clock jumps. Every area it doesn't converge
//! yet is refused, saying so, so a core sees at once what is missing. Each area gets a module of its
//! own as it is built, and its `apply_*` call here.

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use tokio_stream::wrappers::BroadcastStream;
use wrenway_hal::{
    Alarm, CONTRACT_VERSION, ClockReading, Dhcp, Hal, HalError, Handshake, InternetOff, Networks, Observation,
    RateLimits, Reachability,
};

use crate::{clock::Clock, ports::Port};

/// What the HAL tells the core it is.
pub const PRODUCT: &str = "wrenway-debian-hal";

/// The Debian HAL. It holds no business logic and keeps nothing between boots.
pub struct DebianHal {
    ports: Vec<Port>,
    clock: Clock,
}

impl DebianHal {
    /// The HAL of a box with these ports. Making it changes nothing on the box: the HAL waits for
    /// the core.
    pub fn new(ports: Vec<Port>) -> Self {
        DebianHal { ports, clock: Clock::default() }
    }

    /// Its clock, which the program runs on the box's timer ([`Clock::run`]).
    pub fn clock(&self) -> &Clock {
        &self.clock
    }
}

/// An area this HAL doesn't converge yet.
fn not_yet(area: &str) -> HalError {
    HalError::Failed(format!("the Debian HAL doesn't converge the {area} area yet"))
}

#[async_trait]
impl Hal for DebianHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        Ok(Handshake {
            contract_version: CONTRACT_VERSION,
            product: PRODUCT.into(),
            ports: self.ports.iter().map(|p| p.number).collect(),
        })
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        Ok(self.clock.now())
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        // Only the clock is observed yet. Its readings are about their moment, so a new observer
        // hears only those after it. The stream stays open until the HAL goes away.
        let readings = BroadcastStream::new(self.clock.readings()).filter_map(|r| async { r.ok() });
        Ok(readings.map(Observation::clock).boxed())
    }

    async fn apply_networks(&self, _: Networks) -> Result<(), HalError> {
        Err(not_yet("networks"))
    }

    async fn apply_reachability(&self, _: Reachability) -> Result<(), HalError> {
        Err(not_yet("reachability"))
    }

    async fn apply_rate_limits(&self, _: RateLimits) -> Result<(), HalError> {
        Err(not_yet("rate limits"))
    }

    async fn apply_dhcp(&self, _: Dhcp) -> Result<(), HalError> {
        Err(not_yet("DHCP"))
    }

    async fn apply_internet_off(&self, _: InternetOff) -> Result<(), HalError> {
        Err(not_yet("internet off"))
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        self.clock.set_alarm(desired);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::Nic;

    fn hal() -> DebianHal {
        let port = |number, name: &str| Port { number, nic: Nic::Name(name.into()), interface: None };
        DebianHal::new(vec![port(1, "wp1"), port(2, "wp2")])
    }

    #[tokio::test]
    async fn the_handshake_names_this_contract_and_every_port_plugged_in_or_not() {
        let handshake = hal().handshake().await.unwrap();

        assert_eq!(
            handshake,
            Handshake { contract_version: CONTRACT_VERSION, product: PRODUCT.into(), ports: vec![1, 2] }
        );
    }

    #[tokio::test]
    async fn an_area_it_doesnt_converge_yet_is_refused_saying_so() {
        let hal = hal();

        let refused = hal.apply_reachability(Reachability::default()).await.unwrap_err();

        assert_eq!(refused, HalError::Failed("the Debian HAL doesn't converge the reachability area yet".into()));
        assert!(hal.apply_networks(Networks::default()).await.is_err());
        assert!(hal.apply_rate_limits(RateLimits::default()).await.is_err());
        assert!(hal.apply_dhcp(Dhcp::default()).await.is_err());
        assert!(hal.apply_internet_off(InternetOff::default()).await.is_err());
    }
}
