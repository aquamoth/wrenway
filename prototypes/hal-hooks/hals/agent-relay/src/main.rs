//! PROTOTYPE. The agent-driven HAL: a relay. The core calls hooks on the HAL socket as usual; an
//! agent sees them and answers through a control interface on a second socket,
//! `$XDG_RUNTIME_DIR/wrenway-proto/relay.sock`, interface `org.wrenway.dev.Relay1`:
//!
//!   Next()                  the oldest unanswered hook call (with --more: every call, as it comes)
//!   Answer(id, reply?, continues?, fail?)   answer it; `continues: true` for a streamed reply
//!   Emit(observation)       put an observation on the HAL's observation stream
//!
//! Drive it with `varlinkctl`, or with this binary's tiny CLI:
//!   hal-agent-relay                 serve (the HAL socket and the control socket)
//!   hal-agent-relay next            print the oldest waiting call
//!   hal-agent-relay watch           print every call as it arrives
//!   hal-agent-relay answer <id> ['<json reply>'] [--continues]
//!   hal-agent-relay fail <id> <message>
//!   hal-agent-relay emit '<json observation>'

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_stream::wrappers::{BroadcastStream, UnboundedReceiverStream};
use wrenway_hal::iface;
use wrenway_hal_varlink::{Dispatch, Link, ReplyStream, WireError, base_dir, hal_socket, serve};

const RELAY1: &str = "org.wrenway.dev.Relay1";
const RELAY_IDL: &str = "\
# PROTOTYPE. The control side of the agent-driven HAL relay.
interface org.wrenway.dev.Relay1

# The oldest unanswered hook call. With 'more': every call, as it arrives.
# [Supports 'more' flag]
method Next() -> (id: int, method: string, parameters: object, more: bool)

# Answer call `id`. For a streamed hook, send continues: true on all but the last reply.
method Answer(id: int, reply: ?object, continues: ?bool, fail: ?string) -> ()

# Put an observation on the HAL's observation stream.
method Emit(observation: object) -> ()

error NoCallWaiting ()
error UnknownCall (id: int)
";

enum Responder {
    Once(oneshot::Sender<Result<Value, WireError>>),
    Stream(mpsc::UnboundedSender<Result<(Value, bool), WireError>>),
}

struct Shared {
    next_id: AtomicU64,
    waiting: Mutex<BTreeMap<u64, (Value, Responder)>>,
    new_calls: broadcast::Sender<Value>,
    obs: broadcast::Sender<Value>,
}

impl Shared {
    fn register(&self, method: &str, params: Value, more: bool, r: Responder) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let info = json!({ "id": id, "method": method, "parameters": params, "more": more });
        println!("[relay] hook call #{id}: {method}  (waiting for an agent to Answer)");
        self.waiting.lock().unwrap().insert(id, (info.clone(), r));
        let _ = self.new_calls.send(info);
    }
}

/// The HAL side: every hook call waits for the agent.
struct HalSide(Arc<Shared>);

#[async_trait]
impl Dispatch for HalSide {
    fn product(&self) -> String {
        "hal-agent-relay".into()
    }
    fn interfaces(&self) -> Vec<String> {
        let mut v: Vec<String> = iface::PRIMITIVES.iter().map(|s| s.to_string()).collect();
        if std::env::args().any(|a| a == "--schedules") {
            v.push(iface::SCHEDULES1.into());
        }
        v
    }
    async fn call(&self, method: &str, params: Value) -> Result<Value, WireError> {
        let (tx, rx) = oneshot::channel();
        self.0.register(method, params, false, Responder::Once(tx));
        rx.await.unwrap_or_else(|_| Err(WireError::failed(method, "relay dropped the call")))
    }
    fn stream(&self, method: &str, params: Value) -> Option<ReplyStream> {
        if method == format!("{}.Observe", iface::OBSERVE1) {
            return Some(
                BroadcastStream::new(self.0.obs.subscribe()).filter_map(|r| async move { r.ok().map(|v| Ok((v, true))) }).boxed(),
            );
        }
        let (tx, rx) = mpsc::unbounded_channel();
        self.0.register(method, params, true, Responder::Stream(tx));
        Some(UnboundedReceiverStream::new(rx).boxed())
    }
}

/// The control side, for the agent.
struct Control(Arc<Shared>);

#[async_trait]
impl Dispatch for Control {
    fn product(&self) -> String {
        "hal-agent-relay control".into()
    }
    fn interfaces(&self) -> Vec<String> {
        vec![RELAY1.into()]
    }
    fn idl(&self, i: &str) -> Option<String> {
        (i == RELAY1).then(|| RELAY_IDL.into())
    }
    async fn call(&self, method: &str, p: Value) -> Result<Value, WireError> {
        match method.strip_prefix(RELAY1).unwrap_or_default() {
            ".Next" => {
                let w = self.0.waiting.lock().unwrap();
                w.values().next().map(|(info, _)| info.clone()).ok_or(WireError::named(format!("{RELAY1}.NoCallWaiting"), json!({})))
            }
            ".Answer" => {
                let id = p["id"].as_u64().unwrap_or(u64::MAX);
                let mut w = self.0.waiting.lock().unwrap();
                let Some((info, r)) = w.remove(&id) else {
                    return Err(WireError::named(format!("{RELAY1}.UnknownCall"), json!({ "id": id })));
                };
                let hook = info["method"].as_str().unwrap_or_default().to_string();
                let i = hook.rsplit_once('.').map_or(hook.as_str(), |x| x.0).to_string();
                let reply = match p["fail"].as_str() {
                    Some(m) => Err(WireError::failed(&i, m)),
                    None => Ok(p.get("reply").cloned().unwrap_or(json!({}))),
                };
                let continues = p["continues"].as_bool().unwrap_or(false);
                match r {
                    Responder::Once(tx) => {
                        let _ = tx.send(reply);
                    }
                    Responder::Stream(tx) => {
                        let _ = tx.send(reply.map(|v| (v, continues)));
                        if continues {
                            w.insert(id, (info, Responder::Stream(tx)));
                        }
                    }
                }
                println!("[relay] call #{id} ({hook}) answered by the agent");
                Ok(json!({}))
            }
            ".Emit" => {
                let n = self.0.obs.send(p["observation"].clone()).unwrap_or(0);
                println!("[relay] observation emitted to {n} observer(s)");
                Ok(json!({}))
            }
            _ => Err(WireError::named("org.varlink.service.MethodNotFound", json!({ "method": method }))),
        }
    }
    fn stream(&self, method: &str, _p: Value) -> Option<ReplyStream> {
        if method != format!("{RELAY1}.Next") {
            return None;
        }
        let live = BroadcastStream::new(self.0.new_calls.subscribe()).filter_map(|r| async move { r.ok() });
        let now: Vec<Value> = self.0.waiting.lock().unwrap().values().map(|(i, _)| i.clone()).collect();
        Some(futures::stream::iter(now).chain(live).map(|v| Ok((v, true))).boxed())
    }
}

fn control_socket() -> std::path::PathBuf {
    base_dir().join("relay.sock")
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).filter(|a| a != "--schedules").collect();
    let ctl = Link::new(control_socket());
    let m = |n: &str| format!("{RELAY1}.{n}");
    let print = |r: Result<Value, wrenway_hal::HookError>| match r {
        Ok(v) => println!("{v}"),
        Err(e) => println!("error: {e}"),
    };
    match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => {
            let shared = Arc::new(Shared {
                next_id: AtomicU64::new(1),
                waiting: Mutex::default(),
                new_calls: broadcast::channel(64).0,
                obs: broadcast::channel(64).0,
            });
            // Two servers in one task: while the HAL server waits on an answer, the control
            // server is free to take it.
            let (hp, cp) = (hal_socket(), control_socket());
            let (h, c) = tokio::join!(
                serve(Arc::new(HalSide(shared.clone())), &hp),
                serve(Arc::new(Control(shared)), &cp),
            );
            h?;
            c?;
        }
        ["next"] => print(ctl.call(&m("Next"), json!({})).await),
        ["watch"] => {
            let mut s = ctl.stream(&m("Next"), json!({}));
            while let Some(v) = s.next().await {
                print(v);
            }
        }
        ["answer", id, rest @ ..] => {
            let reply: Value = rest
                .iter()
                .find(|x| !x.starts_with("--"))
                .map(|j| serde_json::from_str(j).expect("the reply must be JSON"))
                .unwrap_or(json!({ "summary": "answered by an agent" }));
            let continues = rest.contains(&"--continues");
            let id: u64 = id.parse()?;
            print(ctl.call(&m("Answer"), json!({ "id": id, "reply": reply, "continues": continues })).await);
        }
        ["fail", id, msg @ ..] => {
            let id: u64 = id.parse()?;
            print(ctl.call(&m("Answer"), json!({ "id": id, "fail": msg.join(" ") })).await);
        }
        ["emit", obs] => print(ctl.call(&m("Emit"), json!({ "observation": serde_json::from_str::<Value>(obs)? })).await),
        _ => println!("usage: see the top of hals/agent-relay/src/main.rs"),
    }
    Ok(())
}
