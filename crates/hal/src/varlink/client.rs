//! The core's end of the socket.

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use zlink::Call;

use super::{Connection, Endpoint, names};
use crate::{
    Alarm, ClockReading, Dhcp, Hal, HalError, Handshake, InternetOff, Networks, Observation, RateLimits, Reachability,
    Time,
};

/// A HAL on the far end of a socket, seen through the same [`Hal`] trait as the mock.
///
/// Plain calls share one connection, opened on first use and opened again after the HAL went away.
/// The observation stream gets a connection of its own, since a Varlink connection carries one
/// streaming call at a time.
pub struct VarlinkHal {
    endpoint: Endpoint,
    conn: Mutex<Option<Connection>>,
}

impl VarlinkHal {
    pub fn new(endpoint: Endpoint) -> Self {
        VarlinkHal { endpoint, conn: Mutex::new(None) }
    }

    /// Calls `method` with `parameters` and reads its one reply as `R`.
    async fn call<R: DeserializeOwned>(&self, method: &str, parameters: Value) -> Result<R, HalError> {
        let mut guard = self.conn.lock().await;
        if guard.is_none() {
            *guard = Some(connect(&self.endpoint).await?);
        }
        let conn = guard.as_mut().expect("connected just above");
        let call = Call::new(MethodCall { method, parameters });
        let sent = conn.send_call(&call, vec![]).await;
        let reply = match sent {
            Ok(()) => conn.receive_reply::<Value, WireError>().await.map(|(reply, _fds)| reply),
            Err(e) => Err(e),
        };
        match reply {
            Ok(Ok(reply)) => parse(method, reply.into_parameters().unwrap_or(json!({}))),
            Ok(Err(error)) => Err(error.into()),
            Err(e) => {
                // The connection is broken: forget it, so the next call connects again.
                *guard = None;
                Err(HalError::Unreachable(format!("{}: {e}", self.endpoint)))
            }
        }
    }
}

#[async_trait]
impl Hal for VarlinkHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        // A handshake starts a fresh connection, so the core never reuses one to a HAL that left.
        *self.conn.lock().await = None;
        self.call(&format!("{}.Handshake", names::CONTRACT), json!({})).await
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        #[derive(Deserialize)]
        struct Reading {
            now: String,
            zone: String,
        }
        let reading: Reading = self.call(&format!("{}.Now", names::CLOCK), json!({})).await?;
        let now = reading
            .now
            .parse()
            .map_err(|e| HalError::Failed(format!("the HAL's clock said {:?}: {e}", reading.now)))?;
        Ok(ClockReading { now: Time(now), zone: reading.zone })
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let mut conn = connect(&self.endpoint).await?;
        let method = format!("{}.Observe", names::OBSERVATIONS);
        let call = Call::new(MethodCall { method: &method, parameters: json!({}) }).set_more(true);
        conn.send_call(&call, vec![]).await.map_err(|e| HalError::Unreachable(format!("{}: {e}", self.endpoint)))?;
        // The stream owns its connection and reads one reply per observation. It ends when the
        // HAL goes away, or answers something that isn't an observation.
        let stream = futures_util::stream::unfold(Some(conn), |conn| async move {
            let mut conn = conn?;
            let reply = conn.receive_reply::<Observation, WireError>().await;
            match reply {
                Ok((Ok(reply), _fds)) => {
                    let more = reply.continues() == Some(true);
                    let observation = reply.into_parameters()?;
                    Some((observation, more.then_some(conn)))
                }
                Ok((Err(error), _)) => {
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

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.Apply", names::INTERNET_OFF), json!({ "desired": desired })).await?;
        Ok(())
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        let _: Value = self.call(&format!("{}.ApplyAlarm", names::CLOCK), json!({ "desired": desired })).await?;
        Ok(())
    }
}

async fn connect(endpoint: &Endpoint) -> Result<Connection, HalError> {
    let stream: Box<dyn super::ByteStream> = match endpoint {
        Endpoint::Unix(path) => Box::new(
            tokio::net::UnixStream::connect(path)
                .await
                .map_err(|e| HalError::Unreachable(format!("{endpoint}: {e}")))?,
        ),
    };
    Ok(Connection::new(stream.into()))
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
