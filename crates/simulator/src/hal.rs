//! The HAL that the core talks to: it answers the core's calls from the simulated world, and
//! prints each desired state it is handed.

use std::sync::Arc;

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use wrenway_hal::{
    Alarm, ClockReading, DeviceCounters, Dhcp, Disk, FactoryAnswer, Firmware, Hal, HalError, Handshake, Heard,
    InstallPhase, InternetOff, NameFilters, Networks, Observation, Plugins, PortCounters, Radius, RateLimits,
    Reachability, Relay, ServerCounters, SpeedPhase, SpeedProgress, UpgradeProgress,
};

use crate::world::{Power, Radio, World};

/// The box's model, as the simulator's handshake names it: a configuration file made on it records it.
pub const MODEL: &str = "Simulated box";

pub struct SimHal {
    pub world: Arc<World>,
    pub contract_version: u32,
    /// Which box it is, as its handshake names it.
    pub box_id: String,
    /// Why its card couldn't take its layout, as its handshake says (`run --card`).
    pub card: Option<wrenway_hal::CardProblem>,
    /// Whether it runs plugins, as its handshake says (`run --no-plugins`).
    pub plugins: bool,
}

#[async_trait]
impl Hal for SimHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        println!("core connected");
        let radio = self.world.radio();
        Ok(Handshake {
            radio: radio.serves(),
            radio_unusable: radio == Radio::Unusable,
            setup_radio: radio == Radio::Pair,
            fast_handover: radio == Radio::Pair,
            channel_survey: radio == Radio::Pair,
            contract_version: self.contract_version,
            product: "wrenway-simulator".into(),
            ports: self.world.ports().collect(),
            box_id: self.box_id.clone(),
            model: MODEL.into(),
            live: self.world.live(),
            card: self.card,
            plugins: self.plugins,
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

    /// The box's own radio is handed its Wi-Fi: recorded with its country, and never the password
    /// printed. A radio that serves one network at a time serves the setup Wi-Fi as one open network,
    /// as the Debian HAL's does.
    async fn apply_wifi(
        &self,
        name: Option<String>,
        _password: Option<String>,
        country: Option<String>,
        on_screen: bool,
        on_router: bool,
    ) -> Result<(), HalError> {
        match (&name, self.world.radio()) {
            (Some(name), _) if !on_router => {
                println!("core handed Wi-Fi: the household's, {name:?}, off in the router")
            }
            (Some(name), _) => println!("core handed Wi-Fi: the household's, {name:?}, country {country:?}"),
            (None, Radio::Pair) => println!("core handed Wi-Fi: the setup Wi-Fi, the Enhanced Open pair"),
            (None, _) => println!("core handed Wi-Fi: the setup Wi-Fi, one open network"),
        }
        self.world.handed_wifi(name, country, on_screen, on_router);
        Ok(())
    }

    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        println!("core handed networks: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_networks(desired);
        Ok(())
    }

    /// Only how many names it refuses is printed: they may be a million.
    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError> {
        let handed = self.world.handed_name_filters(desired);
        println!("core handed name filters: {}", serde_json::to_string(&handed).unwrap_or_default());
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

    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError> {
        println!("core took {hardware_address} off the box's Wi-Fi");
        self.world.drop_from_wifi(hardware_address).map_err(HalError::Failed)
    }

    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError> {
        Ok(self.world.port_counters())
    }

    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError> {
        let counters = self.world.device_counters();
        counters.ok_or_else(|| HalError::Failed("the reachability area hasn't been handed yet".into()))
    }

    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError> {
        let counters = self.world.server_counters();
        counters.ok_or_else(|| HalError::Failed("the reachability area hasn't been handed yet".into()))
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

    /// The box's host does the rest ([`World::takes_plugins`]); without one it runs none.
    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError> {
        println!("core handed plugins: {}", serde_json::to_string(&desired).unwrap_or_default());
        self.world.handed_plugins(desired).map_err(HalError::Failed)
    }

    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        println!("core saves what plugin {id} keeps");
        self.world.plugin_data(id, file, false).map_err(HalError::Failed)
    }

    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        println!("core puts back what plugin {id} kept");
        self.world.plugin_data(id, file, true).map_err(HalError::Failed)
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

    /// The box's two slots and the upgrade files on its sticks (`upgrade-stick`).
    async fn firmware(&self) -> Result<Firmware, HalError> {
        Ok(self.world.firmware())
    }

    /// Streams how much is written, a fifth at a time a moment apart, then restarts the box into it,
    /// on trial: the stream ends with the HAL's socket. Cancelled meanwhile, it ends with an error at
    /// its next fifth, and the box runs on.
    async fn upgrade(&self, file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        const STEPS: [u32; 6] = [0, 20, 40, 60, 80, 100];
        let version = self.world.start_upgrade(file).map_err(HalError::Failed)?;
        println!("upgrading to {version}, from the upgrade file {file}");
        let world = self.world.clone();
        let stream = futures_util::stream::unfold(Some(0), move |at| {
            let (world, version) = (world.clone(), version.clone());
            async move {
                let step: usize = at?;
                if step > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                }
                if !world.writing_upgrade() {
                    println!("the upgrade to {version} is cancelled");
                    return Some((Err(HalError::Failed("the upgrade failed: cancelled".into())), None));
                }
                let percent = STEPS[step];
                if percent == 100 {
                    println!("upgraded: restarting into {version}, on trial");
                    world.upgrade_written();
                    return Some((Ok(UpgradeProgress { percent }), None));
                }
                Some((Ok(UpgradeProgress { percent }), Some(step + 1)))
            }
        })
        .chain(futures_util::stream::pending());
        Ok(stream.boxed())
    }

    /// Streams each phase for about a second and a half, a step at a time, then what `speed-test` says it
    /// measures. Dropped, it stops.
    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        println!("measuring the speed of the internet");
        let measures = self.world.internet_speed();
        Ok(paced(measures.map(|m| {
            vec![
                SpeedProgress::delay(m.delay_us),
                SpeedProgress::measured(SpeedPhase::Download, m.download_bps),
                SpeedProgress::measured(SpeedPhase::Upload, m.upload_bps),
            ]
        })))
    }

    /// Streams one direction as [`SimulatedHal::internet_speed`] does, to the node at `address`.
    async fn node_speed(
        &self,
        address: &str,
        port: u16,
        upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        println!("measuring the speed {} {address}:{port}", if upload { "from" } else { "to" });
        let measures = self.world.node_speed(address);
        Ok(paced(measures.map(|m| {
            vec![match upload {
                true => SpeedProgress::measured(SpeedPhase::Upload, m.upload_bps),
                false => SpeedProgress::measured(SpeedPhase::Download, m.download_bps),
            }]
        })))
    }

    /// Cancels the upgrade being written: its stream ends with an error at its next fifth.
    async fn cancel_upgrade(&self) -> Result<(), HalError> {
        self.world.cancel_upgrade().map_err(HalError::Failed)?;
        println!("cancelling the upgrade");
        Ok(())
    }

    /// The HAL's socket closes once this has answered, as a restart's does: into the previous version
    /// on trial, or, on trial, back on the version before it.
    async fn go_back(&self) -> Result<(), HalError> {
        self.world.go_back().map_err(HalError::Failed)?;
        println!("going back: restarting");
        Ok(())
    }
}

/// A speed test as the HAL streams it: each phase that `measured` ends, wavering a little under what it
/// measures until then, or why it fails after a moment.
fn paced(measured: Result<Vec<SpeedProgress>, String>) -> BoxStream<'static, Result<SpeedProgress, HalError>> {
    const STEP: std::time::Duration = std::time::Duration::from_millis(250);
    // How fast it goes at each step, in percent of what it measures.
    const GOES: [u64; 6] = [40, 85, 97, 92, 99, 95];
    let steps = match measured {
        Err(why) => vec![Ok(SpeedProgress::running(SpeedPhase::Download, 0)), Err(HalError::Failed(why))],
        Ok(phases) => phases
            .into_iter()
            .flat_map(|end| {
                let goes =
                    GOES.map(|percent| Ok(SpeedProgress::running(end.phase, end.bits_per_second / 100 * percent)));
                goes.into_iter().chain([Ok(end)])
            })
            .collect(),
    };
    futures_util::stream::iter(steps)
        .then(|step| async move {
            tokio::time::sleep(STEP).await;
            step
        })
        .boxed()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A simulated box as `run` makes it, before the options that shape it.
    fn hal() -> SimHal {
        let world = World::new(([127, 0, 0, 1], 8443).into(), 0);
        SimHal {
            world: Arc::new(world),
            contract_version: wrenway_hal::CONTRACT_VERSION,
            box_id: "a box".into(),
            card: None,
            plugins: true,
        }
    }

    #[tokio::test]
    async fn the_box_has_four_ports_and_no_radio_unless_started_otherwise() {
        let handshake = hal().handshake().await.unwrap();

        assert_eq!(handshake.ports, [1, 2, 3, 4]);
        assert_eq!((handshake.radio, handshake.setup_radio), (false, false));
    }

    #[tokio::test]
    async fn it_runs_a_plugin_and_a_core_that_connects_later_hears_of_it() {
        use wrenway_hal::{PluginActivity, PluginRun};
        let folder = tempfile::tempdir().unwrap();
        let hal = hal();
        hal.world.takes_plugins(folder.path()).unwrap();
        let file = std::fs::read_dir(folder.path()).unwrap().flatten().map(|entry| entry.path());
        let file = file.filter(|path| path.display().to_string().contains("example-1.0.0-")).last().unwrap();
        let run = PluginRun { id: "example".into(), version: "1.0.0".into(), file: Some(file.display().to_string()) };
        let mut heard = hal.observe().await.unwrap();

        hal.apply_plugins(Plugins { serial: 1, run: vec![run], erase: vec![] }).await.unwrap();

        let running = |o: &Observation| {
            o.plugins.as_ref().is_some_and(|p| p.plugins.iter().any(|p| p.state == PluginActivity::Running))
        };
        while !running(&heard.next().await.unwrap()) {}
        let mut later = hal.observe().await.unwrap();
        while !running(&later.next().await.unwrap()) {}

        hal.world.booted();
        assert_eq!(hal.world.areas().plugins, None);
        while running(&heard.next().await.unwrap()) {}
    }

    #[tokio::test]
    async fn a_box_started_with_one_port_names_that_port_alone() {
        let hal = hal();
        hal.world.set_ports(1);

        assert_eq!(hal.handshake().await.unwrap().ports, [1]);
        assert_eq!(hal.world.ports(), 1..=1);
    }

    #[tokio::test]
    async fn the_handshake_tells_of_the_radio_and_what_it_can_do() {
        let hal = hal();
        let says = async |radio| {
            hal.world.set_radio(radio);
            let h = hal.handshake().await.unwrap();
            assert_eq!(h.radio_unusable, radio == Radio::Unusable);
            (h.radio, h.setup_radio, h.fast_handover, h.channel_survey)
        };

        assert_eq!(says(Radio::None).await, (false, false, false, false));
        assert_eq!(says(Radio::Unusable).await, (false, false, false, false));
        assert_eq!(says(Radio::Pair).await, (true, true, true, true));
        assert_eq!(says(Radio::OneNetwork).await, (true, false, false, false), "one network, as a Raspberry Pi's")
    }

    #[tokio::test]
    async fn the_wifi_the_core_hands_the_radio_is_recorded_and_forgotten_at_a_restart() {
        let hal = hal();
        hal.world.set_radio(Radio::OneNetwork);
        assert_eq!(hal.world.areas().wifi, None);

        hal.apply_wifi(None, None, None, true, true).await.unwrap();
        let setup = crate::world::HandedWifi { name: None, country: None, on_screen: true, on_router: true };
        assert_eq!(hal.world.areas().wifi, Some(setup), "the setup Wi-Fi");

        hal.apply_wifi(Some("Attic Loft".into()), Some("a password".into()), None, true, true).await.unwrap();
        assert_eq!(hal.world.areas().wifi.unwrap().name.as_deref(), Some("Attic Loft"));

        hal.apply_wifi(Some("Attic Loft".into()), Some("a password".into()), Some("CA".into()), false, false)
            .await
            .unwrap();
        assert_eq!(hal.world.areas().wifi.unwrap().country.as_deref(), Some("CA"), "the country it follows");
        assert!(!hal.world.areas().wifi.unwrap().on_screen, "off the screen");
        assert!(!hal.world.areas().wifi.unwrap().on_router, "off in the router");

        hal.world.booted();
        assert_eq!(hal.world.areas().wifi, None, "a fresh HAL has been handed nothing");
    }
}
