//! The core's end of the HAL's socket, as the suite plays it.
//!
//! It is `VarlinkHal`, the core's own client, with the core's time limit on each call, so the suite
//! never writes a second client and never imports the core. Every call and every observation is
//! recorded, and left on disk when a test fails.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use serde_json::{Value, json};
use wrenway_hal::{
    Alarm, ClockReading, DeviceCounters, Dhcp, Disk, FactoryAnswer, Firmware, Hal, HalError, Handshake, Heard,
    InstallPhase, InternetOff, NameFilters, Networks, Observation, Plugins, PortCounters, Radius, RateLimits,
    Reachability, Relay, ServerCounters, SpeedProgress, UpgradeProgress,
    varlink::{Endpoint, VarlinkHal},
};

/// What the core did and heard in one test, in order, each stamped with the seconds since the
/// testbed started.
#[derive(Debug)]
pub(crate) struct Record {
    started: Instant,
    pub calls: Mutex<Vec<Value>>,
    pub observations: Mutex<Vec<Value>>,
    /// The observations as they came, for a test to wait for.
    heard: Mutex<Vec<Observation>>,
}

impl Record {
    pub fn new() -> Arc<Self> {
        Arc::new(Record {
            started: Instant::now(),
            calls: Mutex::default(),
            observations: Mutex::default(),
            heard: Mutex::default(),
        })
    }

    fn stamp(&self, mut entry: Value) -> Value {
        entry["t"] = json!((self.started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0);
        entry
    }

    fn call(&self, call: &str, handed: Option<Value>, result: Result<Value, &HalError>) {
        let mut entry = json!({ "call": call });
        if let Some(handed) = handed {
            entry["desired"] = handed;
        }
        match result {
            Ok(answer) => entry["answer"] = answer,
            Err(e) => entry["error"] = json!(e.to_string()),
        }
        let entry = self.stamp(entry);
        self.calls.lock().unwrap().push(entry);
    }

    fn observed(&self, observation: &Observation) {
        let entry = self.stamp(json!({ "observation": observation }));
        self.observations.lock().unwrap().push(entry);
        self.heard.lock().unwrap().push(observation.clone());
    }
}

/// The core, as the suite plays it: every call of the contract, recorded.
pub struct Core {
    hal: VarlinkHal,
    /// Where the HAL's socket is, beside which its relays' sockets are.
    endpoint: Endpoint,
    record: Arc<Record>,
}

impl Core {
    pub(crate) fn new(socket: Endpoint, record: Arc<Record>) -> Self {
        Core { hal: VarlinkHal::new(socket.clone()), endpoint: socket, record }
    }

    /// Where to connect for `relay`, as the core finds it ([`Relay::endpoint`]): its socket beside
    /// the HAL's own, here the testbed's socket directory on the host.
    pub fn relay_endpoint(&self, relay: &Relay) -> Result<Endpoint, HalError> {
        relay.endpoint(&self.endpoint)
    }

    /// Connects as the core does: the handshake, then the observation stream, recorded as it
    /// comes, then whom the HAL heard so far, which the core asks before it hands any area. It is
    /// how the core connects again after the HAL went away too.
    pub async fn connect(&self) -> Result<Handshake, HalError> {
        let handshake = self.handshake().await?;
        let mut stream = self.observe().await?;
        // The observations are recorded as they come, until the HAL goes away.
        tokio::spawn(async move { while stream.next().await.is_some() {} });
        self.heard_now().await?;
        Ok(handshake)
    }

    /// How many observations the core has heard so far, over every connection.
    pub fn heard_so_far(&self) -> usize {
        self.record.heard.lock().unwrap().len()
    }

    /// Every observation after the first `since`, as heard so far.
    pub fn heard_after(&self, since: usize) -> Vec<Observation> {
        self.record.heard.lock().unwrap().iter().skip(since).cloned().collect()
    }

    /// The first observation after the first `since` that `matches`, waiting up to `within` for it.
    pub async fn heard(
        &self,
        since: usize,
        within: Duration,
        matches: impl Fn(&Observation) -> bool,
    ) -> Result<Observation, String> {
        let deadline = Instant::now() + within;
        loop {
            let found = self.record.heard.lock().unwrap().iter().skip(since).find(|o| matches(o)).cloned();
            match found {
                Some(observation) => return Ok(observation),
                None if Instant::now() > deadline => {
                    return Err(format!("no such observation within {} s", within.as_secs_f64()));
                }
                None => tokio::time::sleep(Duration::from_millis(50)).await,
            }
        }
    }

    fn recorded<T: serde::Serialize>(
        &self,
        call: &str,
        handed: Option<Value>,
        result: Result<T, HalError>,
    ) -> Result<T, HalError> {
        let answer = match &result {
            Ok(answer) => Ok(serde_json::to_value(answer).unwrap_or(Value::Null)),
            Err(e) => Err(e),
        };
        self.record.call(call, handed, answer);
        result
    }
}

#[async_trait]
impl Hal for Core {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        let result = self.hal.handshake().await;
        self.recorded("handshake", None, result)
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        let result = self.hal.now().await;
        self.recorded("now", None, result)
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let result = self.hal.observe().await;
        self.record.call("observe", None, result.as_ref().map(|_| Value::Null));
        let record = self.record.clone();
        Ok(result?.inspect(move |o| record.observed(o)).boxed())
    }

    async fn heard_now(&self) -> Result<Heard, HalError> {
        let result = self.hal.heard_now().await;
        self.recorded("heard_now", None, result)
    }

    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_networks(desired).await;
        self.recorded("apply_networks", Some(handed), result)
    }

    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_reachability(desired).await;
        self.recorded("apply_reachability", Some(handed), result)
    }

    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_rate_limits(desired).await;
        self.recorded("apply_rate_limits", Some(handed), result)
    }

    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_dhcp(desired).await;
        self.recorded("apply_dhcp", Some(handed), result)
    }

    async fn bounce_port(&self, port: u32) -> Result<(), HalError> {
        let result = self.hal.bounce_port(port).await;
        self.recorded("bounce_port", Some(json!({ "port": port })), result)
    }

    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError> {
        let handed = json!({ "hardware_address": hardware_address });
        let result = self.hal.drop_from_wifi(hardware_address).await;
        self.recorded("drop_from_wifi", Some(handed), result)
    }

    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError> {
        let result = self.hal.port_counters().await;
        self.recorded("port_counters", None, result)
    }

    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError> {
        let result = self.hal.device_counters().await;
        self.recorded("device_counters", None, result)
    }

    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError> {
        let result = self.hal.server_counters().await;
        self.recorded("server_counters", None, result)
    }

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_internet_off(desired).await;
        self.recorded("apply_internet_off", Some(handed), result)
    }

    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_name_filters(desired).await;
        self.recorded("apply_name_filters", Some(handed), result)
    }

    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_radius(desired).await;
        self.recorded("apply_radius", Some(handed), result)
    }

    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_plugins(desired).await;
        self.recorded("apply_plugins", Some(handed), result)
    }

    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        let result = self.hal.save_plugin_data(id, file).await;
        self.recorded("save_plugin_data", Some(json!({ "id": id, "file": file })), result)
    }

    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        let result = self.hal.restore_plugin_data(id, file).await;
        self.recorded("restore_plugin_data", Some(json!({ "id": id, "file": file })), result)
    }

    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError> {
        let handed = json!({ "client": client, "hardware_address": hardware_address });
        let result = self.hal.radius_disconnect(client, hardware_address).await;
        self.recorded("radius_disconnect", Some(handed), result)
    }

    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError> {
        let handed = json!({ "address": address });
        let result = self.hal.probe_factory(address).await;
        self.recorded("probe_factory", Some(handed), result)
    }

    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError> {
        let handed = json!({ "hardware_address": hardware_address, "address": address, "port": port });
        let result = self.hal.relay(hardware_address, address, port).await;
        self.recorded("relay", Some(handed), result)
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        let handed = json!(desired);
        let result = self.hal.apply_alarm(desired).await;
        self.recorded("apply_alarm", Some(handed), result)
    }

    async fn factory_reset(&self) -> Result<(), HalError> {
        let result = self.hal.factory_reset().await;
        self.recorded("factory_reset", None, result)
    }

    async fn power_off(&self) -> Result<(), HalError> {
        let result = self.hal.power_off().await;
        self.recorded("power_off", None, result)
    }

    async fn reboot(&self) -> Result<(), HalError> {
        let result = self.hal.reboot().await;
        self.recorded("reboot", None, result)
    }

    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        let result = self.hal.disks().await;
        self.recorded("disks", None, result)
    }

    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        let result = self.hal.install(disk, carry).await;
        self.record.call(
            "install",
            Some(json!({ "disk": disk, "carry": carry })),
            result.as_ref().map(|_| Value::Null),
        );
        result
    }

    async fn firmware(&self) -> Result<Firmware, HalError> {
        let result = self.hal.firmware().await;
        self.recorded("firmware", None, result)
    }

    async fn upgrade(&self, file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        let result = self.hal.upgrade(file).await;
        self.record.call("upgrade", Some(json!({ "file": file })), result.as_ref().map(|_| Value::Null));
        result
    }

    async fn go_back(&self) -> Result<(), HalError> {
        let result = self.hal.go_back().await;
        self.recorded("go_back", None, result)
    }

    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let result = self.hal.internet_speed().await;
        self.record.call("internet_speed", None, result.as_ref().map(|_| Value::Null));
        result
    }

    async fn node_speed(
        &self,
        address: &str,
        port: u16,
        upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let result = self.hal.node_speed(address, port, upload).await;
        self.record.call(
            "node_speed",
            Some(json!({ "address": address, "port": port, "upload": upload })),
            result.as_ref().map(|_| Value::Null),
        );
        result
    }
}
