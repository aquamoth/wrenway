//! The HAL that the core talks to: it answers the core's calls from the simulated world, and
//! prints each desired state it is handed.

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use wrenway_hal::{
    Alarm, ClockReading, Dhcp, Disk, FactoryAnswer, Hal, HalError, Handshake, Heard, InstallPhase, InternetOff,
    Networks, Observation, Radius, RateLimits, Reachability, Relay,
};

use crate::world::{self, Power, World};

/// The box's model, as the simulator's handshake names it: a configuration file made on it records it.
pub const MODEL: &str = "Simulated box";

pub struct SimHal {
    pub world: Arc<World>,
    pub contract_version: u32,
    /// Which box it is, as its handshake names it.
    pub box_id: String,
}

#[async_trait]
impl Hal for SimHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        println!("core connected");
        Ok(Handshake {
            radio: false,
            setup_radio: false,
            contract_version: self.contract_version,
            product: "wrenway-simulator".into(),
            ports: world::PORTS.collect(),
            box_id: self.box_id.clone(),
            model: MODEL.into(),
            live: self.world.live(),
        })
    }

    /// The simulated clock: the OS's, unless someone set it (`wrenway-sim clock`).
    async fn now(&self) -> Result<ClockReading, HalError> {
        Ok(self.world.clock())
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let (known, live) = self.world.observe();
        // A core that falls behind sees the stream end, and observes again.
        let live = wrenway_hal::live_until_behind(live);
        Ok(futures_util::stream::iter(known).chain(live).boxed())
    }

    async fn heard_now(&self) -> Result<Heard, HalError> {
        Ok(self.world.heard())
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

    async fn bounce_port(&self, port: u32) -> Result<(), HalError> {
        println!("core bounced port {port}");
        self.world.bounce_port(port).map_err(HalError::Failed)
    }

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        println!("core handed internet off: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_internet_off(desired);
        Ok(())
    }

    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError> {
        println!("core handed RADIUS: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_radius(desired);
        Ok(())
    }

    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError> {
        println!("core sent a RADIUS Disconnect for {hardware_address} to {client}");
        self.world.radius_disconnect(client, hardware_address).map_err(HalError::Failed)
    }

    /// The devices the simulated world puts at `address` ([`World::probe_factory`]): none yet.
    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError> {
        address
            .parse::<std::net::Ipv4Addr>()
            .map_err(|_| HalError::Failed(format!("{address:?} isn't an IPv4 address")))?;
        let answers = self.world.probe_factory(address.clone());
        println!("core probed {address}: {} answered", answers.len());
        Ok(answers)
    }

    /// The device's own listener on the loopback ([`World::relay`]).
    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError> {
        let relay = self.world.relay(&hardware_address, &address, port).map_err(HalError::Failed)?;
        println!("core opened a relay to {address}:{port} at {hardware_address}");
        Ok(relay)
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        println!("core set the alarm: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_alarm(desired);
        Ok(())
    }

    /// Forgets every lease the box's DHCP server handed out.
    async fn factory_reset(&self) -> Result<(), HalError> {
        println!("factory reset: the leases are forgotten");
        self.world.factory_reset();
        Ok(())
    }

    /// The simulator stops once this has answered, as a box that is turned off.
    async fn power_off(&self) -> Result<(), HalError> {
        println!("powering off");
        self.world.power(Power::Off);
        Ok(())
    }

    /// The HAL's socket closes once this has answered, and opens again on a fresh HAL, as on a box
    /// that restarted: the core connects again and hands it everything.
    async fn reboot(&self) -> Result<(), HalError> {
        println!("rebooting");
        self.world.power(Power::Reboot(0));
        Ok(())
    }

    /// The stick it runs from and each disk put in it (`disk`), while it runs live.
    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        Ok(self.world.disks())
    }

    /// Streams each phase a moment apart, then waits for the stick to be pulled (`stick out`): the
    /// box then restarts, installed, and the stream ends with the HAL's socket. The carried snapshot
    /// stays where the core wrote it: on this computer, the live box's store is the disk's too.
    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        self.world.install(disk).map_err(HalError::Failed)?;
        println!("installing onto {disk}, carrying {carry}");
        let phases = [InstallPhase::Erasing, InstallPhase::Copying, InstallPhase::Finishing, InstallPhase::RemoveMedia];
        let stream = futures_util::stream::iter(phases)
            .then(|phase| async move {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                if phase == InstallPhase::RemoveMedia {
                    println!("installed: remove the stick (`wrenway-sim stick out`) to finish");
                }
                Ok(phase)
            })
            .chain(futures_util::stream::pending());
        Ok(stream.boxed())
    }
}
