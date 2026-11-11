//! Core side: call a HAL (or a HAL plugin) over its socket.

use std::{
    path::{Path, PathBuf},
    sync::RwLock,
};

use async_trait::async_trait;
use futures::{StreamExt, stream::BoxStream};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use wrenway_hal::*;
use zlink::{Call, tokio::unix::Connection};

use crate::serve::WireError;

#[derive(Debug, Serialize)]
struct RawMethod<'a> {
    method: &'a str,
    parameters: Value,
}

fn transport(e: zlink::Error) -> HookError {
    match e {
        zlink::Error::VarlinkService(e) => HookError::Failed(format!("{e:?}")),
        zlink::Error::UnknownErrorReply(e) => HookError::Failed(e),
        e => HookError::Unreachable(e.to_string()),
    }
}
fn from_wire(e: WireError) -> HookError {
    let msg = e.parameters.as_ref().and_then(|p| p["message"].as_str()).unwrap_or_default();
    HookError::Failed(format!("{} {}", e.error, msg).trim().to_string())
}

/// An untyped Varlink client for one socket. One connection for plain calls; each stream gets a
/// connection of its own (zlink's advice for subscriptions).
pub struct Link {
    path: PathBuf,
    conn: tokio::sync::Mutex<Option<Connection>>,
}

impl Link {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Link { path: path.as_ref().into(), conn: tokio::sync::Mutex::new(None) }
    }
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Forget the current connection; the next call connects again.
    pub async fn reset(&self) {
        *self.conn.lock().await = None;
    }

    pub async fn call(&self, method: &str, parameters: Value) -> HookResult<Value> {
        let mut guard = self.conn.lock().await;
        if guard.is_none() {
            let c = zlink::tokio::unix::connect(&self.path)
                .await
                .map_err(|e| HookError::Unreachable(format!("{}: {e}", self.path.display())))?;
            *guard = Some(c);
        }
        let conn = guard.as_mut().unwrap();
        let call = Call::new(RawMethod { method, parameters });
        let res = async {
            conn.send_call(&call, vec![]).await?;
            let (r, _fds) = conn.receive_reply::<Value, WireError>().await?;
            Ok::<_, zlink::Error>(r)
        }
        .await;
        match res {
            Ok(Ok(reply)) => Ok(reply.into_parameters().unwrap_or(json!({}))),
            Ok(Err(e)) => Err(from_wire(e)),
            Err(e) => {
                let e = transport(e);
                if matches!(e, HookError::Unreachable(_)) {
                    *guard = None;
                }
                Err(e)
            }
        }
    }

    /// A `more` call on a fresh connection. The stream ends after the last reply, or when the
    /// other side goes away (which is how the core notices a HAL crash).
    pub fn stream(&self, method: &str, parameters: Value) -> BoxStream<'static, HookResult<Value>> {
        let path = self.path.clone();
        let method = method.to_string();
        let start = async move {
            let mut conn = zlink::tokio::unix::connect(&path)
                .await
                .map_err(|e| HookError::Unreachable(e.to_string()))?;
            let call = Call::new(RawMethod { method: &method, parameters }).set_more(true);
            conn.send_call(&call, vec![]).await.map_err(transport)?;
            Ok::<_, HookError>(conn)
        };
        futures::stream::once(start)
            .flat_map(|r| match r {
                Err(e) => futures::stream::iter(vec![Err(e)]).boxed(),
                Ok(conn) => futures::stream::unfold(Some(conn), |c| async move {
                    let mut conn = c?;
                    match conn.receive_reply::<Value, WireError>().await {
                        Ok((Ok(reply), _)) => {
                            let more = reply.continues() == Some(true);
                            let v = reply.into_parameters().unwrap_or(json!({}));
                            Some((Ok(v), if more { Some(conn) } else { None }))
                        }
                        Ok((Err(e), _)) => Some((Err(from_wire(e)), None)),
                        Err(e) => Some((Err(transport(e)), None)),
                    }
                })
                .boxed(),
            })
            .boxed()
    }

    pub async fn get_info(&self) -> HookResult<HalInfo> {
        let v = self.call("org.varlink.service.GetInfo", json!({})).await?;
        let interfaces = serde_json::from_value::<Vec<String>>(v["interfaces"].clone())
            .map_err(|e| HookError::BadReply(e.to_string()))?
            .into_iter()
            .filter(|i| i != "org.varlink.service")
            .collect();
        Ok(HalInfo {
            product: v["product"].as_str().unwrap_or_default().into(),
            version: v["version"].as_str().unwrap_or_default().into(),
            interfaces,
        })
    }
}

/// A remote HAL, seen through the same `Hal` trait as the in-process mock.
pub struct VarlinkHal {
    link: Link,
    interfaces: RwLock<Vec<String>>,
}

impl VarlinkHal {
    pub fn new(path: impl AsRef<Path>) -> Self {
        VarlinkHal { link: Link::new(path), interfaces: RwLock::new(vec![]) }
    }
    pub fn path(&self) -> &Path {
        self.link.path()
    }
    async fn apply<T: Serialize>(&self, interface: &str, desired: T) -> HookResult<Applied> {
        self.typed(interface, "Apply", json!({ "desired": desired })).await
    }
    async fn typed<R: DeserializeOwned>(&self, i: &str, m: &str, params: Value) -> HookResult<R> {
        let v = self.link.call(&format!("{i}.{m}"), params).await?;
        serde_json::from_value(v).map_err(|e| HookError::BadReply(format!("{i}.{m}: {e}")))
    }
}

#[async_trait]
impl Hal for VarlinkHal {
    async fn handshake(&self) -> HookResult<HalInfo> {
        self.link.reset().await;
        let info = self.link.get_info().await?;
        *self.interfaces.write().unwrap() = info.interfaces.clone();
        Ok(info)
    }
    fn firewall(&self) -> &dyn Firewall {
        self
    }
    fn networks(&self) -> &dyn Networks {
        self
    }
    fn internet_off(&self) -> &dyn InternetOffHook {
        self
    }
    fn counters(&self) -> &dyn Counters {
        self
    }
    fn dns(&self) -> &dyn Dns {
        self
    }
    fn dhcp(&self) -> &dyn Dhcp {
        self
    }
    fn wan(&self) -> &dyn Wan {
        self
    }
    fn observe(&self) -> &dyn Observe {
        self
    }
    /// The HAL takes the feature over exactly when its handshake listed the interface.
    fn schedules(&self) -> Option<&dyn Schedules> {
        let has = self.interfaces.read().unwrap().iter().any(|i| i == iface::SCHEDULES1);
        if has { Some(self) } else { None }
    }
}

#[async_trait]
impl Firewall for VarlinkHal {
    async fn apply(&self, desired: FirewallState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::FIREWALL1, desired).await
    }
}
#[async_trait]
impl Networks for VarlinkHal {
    async fn apply(&self, desired: NetworksState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::NETWORKS1, desired).await
    }
}
#[async_trait]
impl InternetOffHook for VarlinkHal {
    async fn apply(&self, desired: InternetOffState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::INTERNET_OFF1, desired).await
    }
}
#[async_trait]
impl Counters for VarlinkHal {
    async fn apply(&self, desired: CountersState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::COUNTERS1, desired).await
    }
    async fn read(&self) -> HookResult<CounterReadings> {
        self.typed(iface::COUNTERS1, "Read", json!({})).await
    }
}
#[async_trait]
impl Dns for VarlinkHal {
    async fn apply(&self, desired: DnsState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::DNS1, desired).await
    }
}
#[async_trait]
impl Dhcp for VarlinkHal {
    async fn apply(&self, desired: DhcpState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::DHCP1, desired).await
    }
}
#[async_trait]
impl Schedules for VarlinkHal {
    async fn apply(&self, desired: SchedulesState) -> HookResult<Applied> {
        VarlinkHal::apply(self, iface::SCHEDULES1, desired).await
    }
}
impl Wan for VarlinkHal {
    fn speed_test(&self) -> BoxStream<'static, HookResult<SpeedTestProgress>> {
        self.link
            .stream(&format!("{}.SpeedTest", iface::WAN1), json!({}))
            .map(|r| r.and_then(|v| serde_json::from_value(v).map_err(|e| HookError::BadReply(e.to_string()))))
            .boxed()
    }
}
impl Observe for VarlinkHal {
    /// Ends when the HAL goes away. Unparseable items are dropped (and logged).
    fn observe(&self) -> BoxStream<'static, Observation> {
        self.link
            .stream(&format!("{}.Observe", iface::OBSERVE1), json!({}))
            .take_while(|r| futures::future::ready(r.is_ok()))
            .filter_map(|r| async move {
                let v = r.ok()?;
                match serde_json::from_value(v.clone()) {
                    Ok(o) => Some(o),
                    Err(e) => {
                        eprintln!("core: dropped an observation the HAL got wrong ({e}): {v}");
                        None
                    }
                }
            })
            .boxed()
    }
}
