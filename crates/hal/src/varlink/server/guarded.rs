//! The HAL behind the server, guarded: a call the HAL panics on fails, and the server goes on
//! serving the others ([`crate::restart`]).

use std::{future::Future, panic::AssertUnwindSafe, sync::Arc};

use async_trait::async_trait;
use futures_util::{FutureExt, StreamExt, stream::BoxStream};

use crate::{
    Alarm, ClockReading, DeviceCounters, Dhcp, Disk, FactoryAnswer, Firmware, Hal, HalError, Handshake, Heard,
    InstallPhase, InternetOff, NameFilters, Networks, Observation, Plugins, PortCounters, Radius, RateLimits,
    Reachability, Relay, ServerCounters, SpeedProgress, UpgradeProgress,
};

/// `Arc<dyn Hal>`, each call of which fails when the HAL panics in it. The observation stream ends
/// when the HAL panics in it, which the core sees as the HAL going away: it connects again.
pub(super) struct Guarded(pub(super) Arc<dyn Hal>);

/// `call`, failing when the HAL panics in it. The panic hook has printed the panic already.
async fn guarded<T>(name: &str, call: impl Future<Output = Result<T, HalError>>) -> Result<T, HalError> {
    AssertUnwindSafe(call).catch_unwind().await.unwrap_or_else(|_| {
        tracing::error!("the HAL panicked in {name}");
        Err(HalError::Failed(format!("the HAL panicked in {name}")))
    })
}

/// `stream`, which a panic in it ends with an error, as a failure of `name` does.
fn until_a_panic<T: Send + 'static>(
    name: &'static str,
    stream: BoxStream<'static, Result<T, HalError>>,
) -> BoxStream<'static, Result<T, HalError>> {
    let guarded = AssertUnwindSafe(stream).catch_unwind().scan(false, move |panicked, item| {
        if *panicked {
            return std::future::ready(None);
        }
        std::future::ready(Some(item.unwrap_or_else(|_| {
            *panicked = true;
            tracing::error!("the HAL panicked in {name}");
            Err(HalError::Failed(format!("the HAL panicked in {name}")))
        })))
    });
    guarded.boxed()
}

#[async_trait]
impl Hal for Guarded {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        guarded("the handshake", self.0.handshake()).await
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        guarded("the clock", self.0.now()).await
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let stream = guarded("the observation stream", self.0.observe()).await?;
        let until_a_panic = AssertUnwindSafe(stream)
            .catch_unwind()
            .take_while(|item| {
                if item.is_err() {
                    tracing::error!("the HAL panicked in the observation stream: ending it");
                }
                std::future::ready(item.is_ok())
            })
            .filter_map(|item| std::future::ready(item.ok()));
        Ok(until_a_panic.boxed())
    }

    async fn heard_now(&self) -> Result<Heard, HalError> {
        guarded("the hearing", self.0.heard_now()).await
    }

    async fn apply_wifi(
        &self,
        name: Option<String>,
        password: Option<String>,
        country: Option<String>,
        on_screen: bool,
        on_router: bool,
    ) -> Result<(), HalError> {
        guarded("the local radio", self.0.apply_wifi(name, password, country, on_screen, on_router)).await
    }

    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        guarded("the networks area", self.0.apply_networks(desired)).await
    }

    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        guarded("the reachability area", self.0.apply_reachability(desired)).await
    }

    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        guarded("the rate limits area", self.0.apply_rate_limits(desired)).await
    }

    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        guarded("the DHCP area", self.0.apply_dhcp(desired)).await
    }

    async fn bounce_port(&self, port: u32) -> Result<(), HalError> {
        guarded("the port bounce", self.0.bounce_port(port)).await
    }

    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError> {
        guarded("the drop from the Wi-Fi", self.0.drop_from_wifi(hardware_address)).await
    }

    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError> {
        guarded("the port counters", self.0.port_counters()).await
    }

    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError> {
        guarded("the device counters", self.0.device_counters()).await
    }

    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError> {
        guarded("the server counters", self.0.server_counters()).await
    }

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        guarded("the internet off area", self.0.apply_internet_off(desired)).await
    }

    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError> {
        guarded("the name filters area", self.0.apply_name_filters(desired)).await
    }

    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError> {
        guarded("the RADIUS area", self.0.apply_radius(desired)).await
    }

    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError> {
        guarded("the plugins area", self.0.apply_plugins(desired)).await
    }

    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        guarded("saving a plugin's data", self.0.save_plugin_data(id, file)).await
    }

    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        guarded("restoring a plugin's data", self.0.restore_plugin_data(id, file)).await
    }

    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError> {
        guarded("the RADIUS Disconnect", self.0.radius_disconnect(client, hardware_address)).await
    }

    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError> {
        guarded("the factory probe", self.0.probe_factory(address)).await
    }

    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError> {
        guarded("the relay", self.0.relay(hardware_address, address, port)).await
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        guarded("the alarm", self.0.apply_alarm(desired)).await
    }

    async fn factory_reset(&self) -> Result<(), HalError> {
        guarded("the factory reset", self.0.factory_reset()).await
    }

    async fn power_off(&self) -> Result<(), HalError> {
        guarded("the power off", self.0.power_off()).await
    }

    async fn reboot(&self) -> Result<(), HalError> {
        guarded("the reboot", self.0.reboot()).await
    }

    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        guarded("the disks", self.0.disks()).await
    }

    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        let stream = guarded("the install", self.0.install(disk, carry)).await?;
        Ok(until_a_panic("the install", stream))
    }

    async fn firmware(&self) -> Result<Firmware, HalError> {
        guarded("the firmware", self.0.firmware()).await
    }

    async fn upgrade(&self, file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        let stream = guarded("the upgrade", self.0.upgrade(file)).await?;
        Ok(until_a_panic("the upgrade", stream))
    }

    async fn go_back(&self) -> Result<(), HalError> {
        guarded("going back", self.0.go_back()).await
    }

    async fn cancel_upgrade(&self) -> Result<(), HalError> {
        guarded("cancelling the upgrade", self.0.cancel_upgrade()).await
    }
    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let stream = guarded("the internet speed test", self.0.internet_speed()).await?;
        Ok(until_a_panic("the internet speed test", stream))
    }

    async fn node_speed(
        &self,
        address: &str,
        port: u16,
        upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let stream = guarded("the speed test at home", self.0.node_speed(address, port, upload)).await?;
        Ok(until_a_panic("the speed test at home", stream))
    }
}
