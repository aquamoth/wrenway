//! The core's end of the socket.

use std::time::Duration;

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    sync::Mutex,
    time::{Instant, timeout_at},
};
use zlink::Call;

use super::{Connection, Endpoint, names};
use crate::{
    Alarm, ClockReading, DeviceCounters, Dhcp, Disk, FactoryAnswer, Firmware, Hal, HalError, Handshake, Heard,
    InstallPhase, InstallProgress, InternetOff, NameFilters, Networks, Observation, Plugins, PortCounters, Radius,
    RateLimits, Reachability, Relay, ServerCounters, SpeedProgress, Time, UpgradeProgress,
};

/// What the HAL says at the end of a long call ([`VarlinkHal::done`]).
#[derive(Debug, Deserialize)]
struct Done {
    done: bool,
}

/// How long the HAL has to answer each call, connecting included. The first call after the core
/// starts, or after the HAL went away, waits while systemd starts the HAL, so this covers its start.
pub const CALL_TIME_LIMIT: Duration = Duration::from_secs(10);

/// How many times as long it has for the name filters: a million names take a small box's resolver longer
/// than any other call takes.
const FILTERS_TAKE: u32 = 6;

/// How many times as long it has for the box's own Wi-Fi: a radio that doesn't start with everything it says
/// it can do is tried again plainly, and each of several alone.
const WIFI_TAKES: u32 = 6;

/// A HAL on the far end of a socket, seen through the same [`Hal`] trait as the mock.
///
/// Plain calls share one connection, opened on first use and opened again after the HAL went away.
/// The observation stream gets a connection of its own, since a Varlink connection carries one
/// streaming call at a time. Each call has [`CALL_TIME_LIMIT`], and the name filters and the Wi-Fi longer: one the HAL doesn't answer in time
/// fails as [`HalError::Unreachable`], so the core takes the HAL for gone and connects again.
pub struct VarlinkHal {
    endpoint: Endpoint,
    time_limit: Duration,
    /// The connection plain calls share. A call takes it out while it waits for its answer and puts
    /// it back once answered. So a call that runs out of time, or is dropped, takes it along: its
    /// answer could still come, and the next call would read it as its own.
    conn: Mutex<Option<Connection>>,
}

impl VarlinkHal {
    pub fn new(endpoint: Endpoint) -> Self {
        VarlinkHal { endpoint, time_limit: CALL_TIME_LIMIT, conn: Mutex::new(None) }
    }

    /// The same HAL, with another time limit on each call than [`CALL_TIME_LIMIT`]: for tests.
    pub fn with_time_limit(self, time_limit: Duration) -> Self {
        VarlinkHal { time_limit, ..self }
    }

    /// Calls `method` with `parameters` and reads its one reply as `R`.
    async fn call<R: DeserializeOwned>(&self, method: &str, parameters: Value) -> Result<R, HalError> {
        self.call_on(Reuse::Shared, method, parameters, self.time_limit).await
    }

    /// Calls `method` within `limit`, on the shared connection or a fresh one.
    async fn call_on<R: DeserializeOwned>(
        &self,
        reuse: Reuse,
        method: &str,
        parameters: Value,
        limit: Duration,
    ) -> Result<R, HalError> {
        let deadline = Instant::now() + limit;
        let late = || HalError::Unreachable(format!("{}: {method} got no answer within {limit:?}", self.endpoint));
        let mut shared = timeout_at(deadline, self.conn.lock()).await.map_err(|_| late())?;
        let conn = match reuse {
            Reuse::Shared => shared.take(),
            Reuse::Fresh => None,
        };
        let (reply, conn) =
            timeout_at(deadline, exchange(&self.endpoint, conn, method, parameters)).await.map_err(|_| late())?;
        *shared = conn;
        reply
    }
}

/// Which connection a call goes over.
enum Reuse {
    /// The one plain calls share, or a new one when there is none.
    Shared,
    /// A new one: the shared one is dropped.
    Fresh,
}

/// One call and its reply, on `conn`, or on a new connection when there is none. The connection
/// comes back with the reply, unless it broke.
async fn exchange<R: DeserializeOwned>(
    endpoint: &Endpoint,
    conn: Option<Connection>,
    method: &str,
    parameters: Value,
) -> (Result<R, HalError>, Option<Connection>) {
    let mut conn = match conn {
        Some(conn) => conn,
        None => match connect(endpoint).await {
            Ok(conn) => conn,
            Err(e) => return (Err(e), None),
        },
    };
    let call = Call::new(MethodCall { method, parameters });
    let reply = match conn.send_call(&call).await {
        Ok(()) => conn.receive_reply::<Value, WireError>().await,
        Err(e) => Err(e),
    };
    match reply {
        Ok(Ok(reply)) => (parse(method, reply.into_parameters().unwrap_or(json!({}))), Some(conn)),
        Ok(Err(error)) => (Err(error.into()), Some(conn)),
        // The connection is broken: forget it, so the next call connects again.
        Err(e) => (Err(HalError::Unreachable(format!("{endpoint}: {e}"))), None),
    }
}

#[async_trait]
impl Hal for VarlinkHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        // A handshake starts a fresh connection, so the core never reuses one to a HAL that left.
        self.call_on(Reuse::Fresh, &format!("{}.Handshake", names::CONTRACT), json!({}), self.time_limit).await
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        #[derive(Deserialize)]
        struct Reading {
            now: String,
            #[serde(default)]
            since_boot_ms: u64,
            #[serde(default)]
            boot: String,
        }
        let reading: Reading = self.call(&format!("{}.Now", names::CLOCK), json!({})).await?;
        let now = reading
            .now
            .parse()
            .map_err(|e| HalError::Failed(format!("the HAL's clock said {:?}: {e}", reading.now)))?;
        Ok(ClockReading { now: Time(now), since_boot_ms: reading.since_boot_ms, boot: reading.boot })
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let method = format!("{}.Observe", names::OBSERVATIONS);
        // Opening the stream has the time limit too; the stream itself runs for as long as the HAL.
        let open = async {
            let mut conn = connect(&self.endpoint).await?;
            let call = Call::new(MethodCall { method: &method, parameters: json!({}) }).set_more(true);
            conn.send_call(&call).await.map_err(|e| HalError::Unreachable(format!("{}: {e}", self.endpoint)))?;
            Ok::<_, HalError>(conn)
        };
        let conn = tokio::time::timeout(self.time_limit, open).await.map_err(|_| {
            HalError::Unreachable(format!("{}: {method} got no answer within {:?}", self.endpoint, self.time_limit))
        })??;
        // The stream owns its connection and reads one reply per observation. It ends when the
        // HAL goes away, or answers something that isn't an observation.
        let stream = futures_util::stream::unfold(Some(conn), |conn| async move {
            let mut conn = conn?;
            let reply = conn.receive_reply::<Observation, WireError>().await;
            match reply {
                Ok(Ok(reply)) => {
                    let more = reply.continues() == Some(true);
                    let observation = reply.into_parameters()?;
                    Some((observation, more.then_some(conn)))
                }
                Ok(Err(error)) => {
                    tracing::warn!("the observation stream ended with an error: {error}");
                    None
                }
                Err(e) => {
                    tracing::debug!("the observation stream ended: {e}");
                    None
                }
            }
        });
        Ok(stream.boxed())
    }

    async fn heard_now(&self) -> Result<Heard, HalError> {
        self.call(&format!("{}.HeardNow", names::OBSERVATIONS), json!({})).await
    }

    async fn apply_wifi(
        &self,
        name: Option<String>,
        password: Option<String>,
        country: Option<String>,
        on_screen: bool,
        on_router: bool,
    ) -> Result<(), HalError> {
        let args = json!({
            "name": name, "password": password, "country": country, "on_screen": on_screen, "on_router": on_router
        });
        let (method, limit) = (format!("{}.ApplyWifi", names::NETWORKS), self.time_limit * WIFI_TAKES);
        let _: Value = self.call_on(Reuse::Shared, &method, args, limit).await?;
        Ok(())
    }

    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::NETWORKS), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::REACHABILITY), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::RATE_LIMITS), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::DHCP), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn bounce_port(&self, port: u32) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.BouncePort", names::NETWORKS), json!({ "port": port })).await?;
        Ok(())
    }

    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError> {
        let parameters = json!({ "hardware_address": hardware_address });
        let _: Value = self.call(&format!("{}.DropFromWifi", names::NETWORKS), parameters).await?;
        Ok(())
    }

    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError> {
        #[derive(Deserialize)]
        struct Reply {
            ports: Vec<PortCounters>,
        }
        let reply: Reply = self.call(&format!("{}.Counters", names::NETWORKS), json!({})).await?;
        Ok(reply.ports)
    }

    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError> {
        #[derive(Deserialize)]
        struct Reply {
            devices: Vec<DeviceCounters>,
        }
        let reply: Reply = self.call(&format!("{}.Devices", names::COUNTERS), json!({})).await?;
        Ok(reply.devices)
    }

    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError> {
        #[derive(Deserialize)]
        struct Reply {
            servers: Vec<ServerCounters>,
        }
        let method = format!("{}.Servers", names::COUNTERS);
        let reply: Value = self.call(&method, json!({})).await?;
        // The answer isn't in the error, as in any other's: which servers the devices use is in no log.
        let reply: Reply = serde_json::from_value(reply)
            .map_err(|_| HalError::Failed(format!("what {method} answered isn't the contract")))?;
        Ok(reply.servers)
    }

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::INTERNET_OFF), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError> {
        let (method, limit) = (format!("{}.Apply", names::NAME_FILTERS), self.time_limit * FILTERS_TAKE);
        let _: Value = self.call_on(Reuse::Shared, &method, json!({ "desired": desired }), limit).await?;
        Ok(())
    }

    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::RADIUS), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::PLUGINS), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        self.done(&format!("{}.SaveData", names::PLUGINS), json!({ "id": id, "file": file })).await
    }

    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        self.done(&format!("{}.RestoreData", names::PLUGINS), json!({ "id": id, "file": file })).await
    }

    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError> {
        let parameters = json!({ "client": client, "hardware_address": hardware_address });
        let _: Value = self.call(&format!("{}.Disconnect", names::RADIUS), parameters).await?;
        Ok(())
    }

    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError> {
        #[derive(Deserialize)]
        struct Answers {
            answers: Vec<FactoryAnswer>,
        }
        let probed: Answers = self.call(&format!("{}.Probe", names::FACTORY), json!({ "address": address })).await?;
        Ok(probed.answers)
    }

    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError> {
        #[derive(Deserialize)]
        struct Reply {
            relay: Relay,
        }
        let parameters = json!({ "hardware_address": hardware_address, "address": address, "port": port });
        let reply: Reply = self.call(&format!("{}.OpenRelay", names::FACTORY), parameters).await?;
        Ok(reply.relay)
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.ApplyAlarm", names::CLOCK), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn factory_reset(&self) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.FactoryReset", names::SYSTEM), json!({})).await?;
        Ok(())
    }

    async fn power_off(&self) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.PowerOff", names::SYSTEM), json!({})).await?;
        Ok(())
    }

    async fn reboot(&self) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Reboot", names::SYSTEM), json!({})).await?;
        Ok(())
    }

    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        #[derive(Deserialize)]
        struct Disks {
            disks: Vec<Disk>,
        }
        let listed: Disks = self.call(&format!("{}.Disks", names::INSTALL), json!({})).await?;
        Ok(listed.disks)
    }

    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        let stream = self
            .streamed::<InstallProgress>(
                &format!("{}.Install", names::INSTALL),
                json!({ "disk": disk, "carry": carry }),
            )
            .await?;
        Ok(stream.map(|progress| progress.map(|p| p.phase)).boxed())
    }

    async fn firmware(&self) -> Result<Firmware, HalError> {
        self.call(&format!("{}.FirmwareNow", names::INSTALL), json!({})).await
    }

    async fn upgrade(&self, file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        self.streamed::<UpgradeProgress>(&format!("{}.Upgrade", names::INSTALL), json!({ "file": file })).await
    }

    async fn go_back(&self) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.GoBack", names::INSTALL), json!({})).await?;
        Ok(())
    }

    async fn cancel_upgrade(&self) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.CancelUpgrade", names::INSTALL), json!({})).await?;
        Ok(())
    }

    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        self.streamed(&format!("{}.Internet", names::SPEED), json!({})).await
    }

    async fn node_speed(
        &self,
        address: &str,
        port: u16,
        upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let parameters = json!({ "address": address, "port": port, "upload": upload });
        self.streamed(&format!("{}.Node", names::SPEED), parameters).await
    }
}

impl VarlinkHal {
    /// A call that takes as long as what it is given to do, so it is streamed ([`VarlinkHal::streamed`]):
    /// the HAL says once that it is done.
    async fn done(&self, method: &str, parameters: Value) -> Result<(), HalError> {
        let said = self.streamed::<Done>(method, parameters).await?.next().await;
        match said {
            Some(Ok(Done { done: true })) => Ok(()),
            Some(Err(e)) => Err(e),
            _ => Err(HalError::Unreachable(format!("{}: {method} got no answer", self.endpoint))),
        }
    }

    /// A streamed call, on a connection of its own: starting it has the time limit, and it runs for
    /// as long as it takes. It ends after an error, after the last reply, or when the HAL goes away,
    /// as it does when the box restarts.
    async fn streamed<T: DeserializeOwned + std::fmt::Debug + Send + 'static>(
        &self,
        method: &str,
        parameters: Value,
    ) -> Result<BoxStream<'static, Result<T, HalError>>, HalError> {
        let open = async {
            let mut conn = connect(&self.endpoint).await?;
            let call = Call::new(MethodCall { method, parameters }).set_more(true);
            conn.send_call(&call).await.map_err(|e| HalError::Unreachable(format!("{}: {e}", self.endpoint)))?;
            Ok::<_, HalError>(conn)
        };
        let conn = tokio::time::timeout(self.time_limit, open).await.map_err(|_| {
            HalError::Unreachable(format!("{}: {method} got no answer within {:?}", self.endpoint, self.time_limit))
        })??;
        let endpoint = self.endpoint.to_string();
        let method = method.to_string();
        let stream = futures_util::stream::unfold(Some(conn), move |conn| {
            let endpoint = endpoint.clone();
            let method = method.clone();
            async move {
                let mut conn = conn?;
                match conn.receive_reply::<T, WireError>().await {
                    Ok(Ok(reply)) => {
                        let more = reply.continues() == Some(true);
                        let progress = reply.into_parameters()?;
                        Some((Ok(progress), more.then_some(conn)))
                    }
                    Ok(Err(error)) => Some((Err(error.into()), None)),
                    Err(e) => {
                        tracing::debug!("{method}'s stream ended: {endpoint}: {e}");
                        None
                    }
                }
            }
        });
        Ok(stream.boxed())
    }
}

async fn connect(endpoint: &Endpoint) -> Result<Connection, HalError> {
    let socket = endpoint.connect().await.map_err(|e| HalError::Unreachable(format!("{endpoint}: {e}")))?;
    Ok(Connection::new(socket))
}

fn parse<R: DeserializeOwned>(method: &str, value: Value) -> Result<R, HalError> {
    serde_json::from_value(value.clone())
        .map_err(|e| HalError::Failed(format!("{method} answered {value}, which isn't the contract: {e}")))
}

/// A method call on the wire: `{"method": "org.wrenway.hal.Clock.Now", "parameters": {}}`.
#[derive(Debug, Serialize)]
struct MethodCall<'a> {
    method: &'a str,
    parameters: Value,
}

/// A Varlink error reply: `{"error": "org.wrenway.hal.Reachability.Failed", "parameters": {...}}`.
#[derive(Debug, Deserialize)]
struct WireError {
    error: String,
    #[serde(default)]
    parameters: Option<Value>,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = self.parameters.as_ref().and_then(|p| p["message"].as_str());
        match message {
            Some(m) => write!(f, "{}: {m}", self.error),
            None => write!(f, "{}", self.error),
        }
    }
}

impl From<WireError> for HalError {
    fn from(e: WireError) -> Self {
        HalError::Failed(e.to_string())
    }
}
