//! HAL side: serve a `Dispatch` on a Unix socket with zlink.

use std::{os::fd::OwnedFd, path::Path, pin::Pin, sync::Arc};

use async_trait::async_trait;
use futures::{Stream, StreamExt, stream::BoxStream};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wrenway_hal::{Hal, HookError, iface};
use zlink::{
    Call, Connection, Reply, Server,
    connection::Socket,
    service::{HandleResult, MethodReply, Service},
};

/// A Varlink error reply: `{"error": "<interface>.<Name>", "parameters": {...}}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WireError {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}
impl WireError {
    pub fn failed(interface: &str, message: impl Into<String>) -> Self {
        WireError {
            error: format!("{interface}.Failed"),
            parameters: Some(json!({ "message": message.into() })),
        }
    }
    pub fn named(error: impl Into<String>, parameters: Value) -> Self {
        WireError { error: error.into(), parameters: Some(parameters) }
    }
}

/// Items of a streamed reply: the parameters, and whether more replies follow.
pub type ReplyStream = BoxStream<'static, Result<(Value, bool), WireError>>;

/// Anything that answers Varlink calls by full method name (`org.wrenway.hal.Firewall1.Apply`).
#[async_trait]
pub trait Dispatch: Send + Sync + 'static {
    fn product(&self) -> String;
    /// The interfaces listed by `GetInfo`. This *is* the version handshake.
    fn interfaces(&self) -> Vec<String>;
    fn idl(&self, interface: &str) -> Option<String> {
        wrenway_hal::idl(interface).map(str::to_string)
    }
    /// A call that gets one reply.
    async fn call(&self, method: &str, params: Value) -> Result<Value, WireError>;
    /// A call made with `more`. `None` means the method doesn't stream.
    fn stream(&self, _method: &str, _params: Value) -> Option<ReplyStream> {
        None
    }
}

/// Bind `path` (replacing a stale socket) and serve `d` until the process ends.
///
/// zlink's server is not `Send` and handles one call at a time: while a call is awaited (say a
/// person typing an answer at the CLI HAL), no other call and no reply stream makes progress.
pub async fn serve(d: Arc<dyn Dispatch>, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let listener = zlink::tokio::unix::bind(path)?;
    eprintln!("[{}] serving on {}", d.product(), path.display());
    Server::new(listener, Served(d)).run().await?;
    Ok(())
}

#[derive(Debug, Deserialize)]
pub(crate) struct AnyMethod {
    method: String,
    #[serde(default)]
    parameters: Option<Value>,
}

struct Served(Arc<dyn Dispatch>);

type Items = Pin<Box<dyn Stream<Item = (Result<Reply<Value>, WireError>, Vec<OwnedFd>)>>>;

impl<Sock: Socket> Service<Sock> for Served {
    type MethodCall<'de> = AnyMethod;
    type ReplyParams<'ser> = Value;
    type ReplyStreamParams = Value;
    type ReplyStreamError = WireError;
    type ReplyStream = Items;
    type ReplyError<'ser> = WireError;
    type Upgrade = ();

    fn handle<'ser>(
        &'ser mut self,
        call: &'ser Call<Self::MethodCall<'_>>,
        _conn: &mut Connection<Sock>,
        _fds: Vec<OwnedFd>,
    ) -> impl Future<Output = HandleResult<Value, Items, WireError, ()>> {
        let d = self.0.clone();
        let more = call.more();
        let method = call.method().method.clone();
        let params = call.method().parameters.clone().unwrap_or(json!({}));
        async move {
            let reply = match method.as_str() {
                "org.varlink.service.GetInfo" => {
                    let mut interfaces = d.interfaces();
                    interfaces.push("org.varlink.service".into());
                    MethodReply::Single(Some(json!({
                        "vendor": "wrenway prototype",
                        "product": d.product(),
                        "version": "0.0.0",
                        "url": "",
                        "interfaces": interfaces,
                    })))
                }
                "org.varlink.service.GetInterfaceDescription" => {
                    let name = params["interface"].as_str().unwrap_or_default();
                    match d.idl(name) {
                        Some(desc) => MethodReply::Single(Some(json!({ "description": desc }))),
                        None => MethodReply::Error(WireError::named(
                            "org.varlink.service.InterfaceNotFound",
                            json!({ "interface": name }),
                        )),
                    }
                }
                _ if more => match d.stream(&method, params) {
                    Some(s) => MethodReply::Multi(Box::pin(s.map(|item| {
                        let r = item.map(|(v, continues)| {
                            Reply::new(Some(v)).set_continues(Some(continues))
                        });
                        (r, vec![])
                    })) as Items),
                    None => not_found(&method),
                },
                _ => match d.call(&method, params).await {
                    Ok(v) => MethodReply::Single(Some(v)),
                    Err(e) => MethodReply::Error(e),
                },
            };
            (reply, vec![])
        }
    }
}

fn not_found(method: &str) -> MethodReply<Value, Items, WireError, ()> {
    MethodReply::Error(WireError::named(
        "org.varlink.service.MethodNotFound",
        json!({ "method": method }),
    ))
}

// ---------------------------------------------------------------------------------------------
// A typed HAL behind the dispatcher.
// ---------------------------------------------------------------------------------------------

/// Serves a typed `dyn Hal`: every HAL written against the traits gets the wire for free.
pub struct HalDispatch {
    pub product: String,
    pub hal: Arc<dyn Hal>,
}

fn arg<T: serde::de::DeserializeOwned>(iface: &str, params: &Value, name: &str) -> Result<T, WireError> {
    serde_json::from_value(params[name].clone()).map_err(|e| {
        WireError::named(
            "org.varlink.service.InvalidParameter",
            json!({ "parameter": name, "interface": iface, "why": e.to_string() }),
        )
    })
}
fn out<T: Serialize>(iface: &str, r: Result<T, HookError>) -> Result<Value, WireError> {
    match r {
        Ok(v) => Ok(serde_json::to_value(v).unwrap()),
        Err(e) => Err(WireError::failed(iface, e.to_string())),
    }
}

#[async_trait]
impl Dispatch for HalDispatch {
    fn product(&self) -> String {
        self.product.clone()
    }
    fn interfaces(&self) -> Vec<String> {
        wrenway_hal::interfaces_of(self.hal.as_ref())
    }
    async fn call(&self, method: &str, p: Value) -> Result<Value, WireError> {
        let (i, m) = method.rsplit_once('.').unwrap_or(("", method));
        let h = &self.hal;
        match (i, m) {
            (iface::FIREWALL1, "Apply") => out(i, h.firewall().apply(arg(i, &p, "desired")?).await),
            (iface::NETWORKS1, "Apply") => out(i, h.networks().apply(arg(i, &p, "desired")?).await),
            (iface::INTERNET_OFF1, "Apply") => {
                out(i, h.internet_off().apply(arg(i, &p, "desired")?).await)
            }
            (iface::COUNTERS1, "Apply") => out(i, h.counters().apply(arg(i, &p, "desired")?).await),
            (iface::COUNTERS1, "Read") => out(i, h.counters().read().await),
            (iface::DNS1, "Apply") => out(i, h.dns().apply(arg(i, &p, "desired")?).await),
            (iface::DHCP1, "Apply") => out(i, h.dhcp().apply(arg(i, &p, "desired")?).await),
            (iface::SCHEDULES1, "Apply") => match h.schedules() {
                Some(s) => out(i, s.apply(arg(i, &p, "desired")?).await),
                None => Err(not_found_err(method)),
            },
            _ => Err(not_found_err(method)),
        }
    }
    fn stream(&self, method: &str, _p: Value) -> Option<ReplyStream> {
        match method.rsplit_once('.')? {
            (iface::WAN1, "SpeedTest") => Some(
                self.hal
                    .wan()
                    .speed_test()
                    .map(|r| match r {
                        Ok(p) => {
                            let done = p.done;
                            Ok((serde_json::to_value(p).unwrap(), !done))
                        }
                        Err(e) => Err(WireError::failed(iface::WAN1, e.to_string())),
                    })
                    .boxed(),
            ),
            (iface::OBSERVE1, "Observe") => Some(
                self.hal
                    .observe()
                    .observe()
                    .map(|o| Ok((serde_json::to_value(o).unwrap(), true)))
                    .boxed(),
            ),
            _ => None,
        }
    }
}

fn not_found_err(method: &str) -> WireError {
    WireError::named("org.varlink.service.MethodNotFound", json!({ "method": method }))
}
