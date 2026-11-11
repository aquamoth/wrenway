//! PROTOTYPE. `hal-cli [--schedules]`: a HAL where a person plays the hardware.
//!
//! Each hook call the core makes is printed. Press Enter to accept the suggested reply, type a
//! JSON reply, or type `fail <message>`. When no call is waiting, type an observation for the core:
//! `link-down wan0`, `link-up wan0`, `new-mac 02:00:00:00:00:01 lan0`, `drift firewall`.
//!
//! It is one generic program for every interface: it speaks raw Varlink JSON and never uses the
//! typed traits. The core still checks every reply against the hook's type.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_stream::wrappers::BroadcastStream;
use wrenway_hal::iface;
use wrenway_hal_varlink::{Dispatch, ReplyStream, WireError, hal_socket, serve};

struct Cli {
    with_schedules: bool,
    waiting: Arc<Mutex<Option<oneshot::Sender<String>>>>,
    obs: broadcast::Sender<Value>,
}

fn suggested(method: &str) -> Value {
    if method.ends_with(".Apply") {
        json!({ "summary": "accepted by a person at the CLI HAL" })
    } else if method == format!("{}.Read", iface::COUNTERS1) {
        json!({ "groups": [{ "group": "trusted", "rx_bytes": 123456, "tx_bytes": 7890 }] })
    } else {
        json!({})
    }
}

impl Cli {
    fn ask(&self) -> oneshot::Receiver<String> {
        let (tx, rx) = oneshot::channel();
        *self.waiting.lock().unwrap() = Some(tx);
        rx
    }
}

#[async_trait]
impl Dispatch for Cli {
    fn product(&self) -> String {
        "hal-cli".into()
    }
    fn interfaces(&self) -> Vec<String> {
        let mut v: Vec<String> = iface::PRIMITIVES.iter().map(|s| s.to_string()).collect();
        if self.with_schedules {
            v.push(iface::SCHEDULES1.into());
        }
        v
    }
    async fn call(&self, method: &str, params: Value) -> Result<Value, WireError> {
        let s = suggested(method);
        println!("\n→ {method}\n{}", serde_json::to_string_pretty(&params).unwrap());
        loop {
            println!("  [Enter] reply {s}   or type a JSON reply, or `fail <message>`");
            let line = self.ask().await.unwrap_or_default();
            let line = line.trim();
            if line.is_empty() {
                return Ok(s);
            }
            if let Some(m) = line.strip_prefix("fail") {
                let i = method.rsplit_once('.').map_or(method, |x| x.0);
                return Err(WireError::failed(i, m.trim()));
            }
            match serde_json::from_str(line) {
                Ok(v) => return Ok(v),
                Err(e) => println!("  not JSON ({e})"),
            }
        }
    }
    fn stream(&self, method: &str, _params: Value) -> Option<ReplyStream> {
        if method == format!("{}.Observe", iface::OBSERVE1) {
            println!("\n→ {method} (the core subscribed to observations; type `link-down wan0` and the like)");
            return Some(
                BroadcastStream::new(self.obs.subscribe()).filter_map(|r| async move { r.ok().map(|v| Ok((v, true))) }).boxed(),
            );
        }
        if method != format!("{}.SpeedTest", iface::WAN1) {
            return None;
        }
        println!("\n→ {method} (streams)\n  [Enter] stream canned progress 25/50/75/100 %, or `fail <message>`");
        let rx = self.ask();
        Some(
            futures::stream::once(rx)
                .flat_map(|line| {
                    let line = line.unwrap_or_default();
                    if let Some(m) = line.trim().strip_prefix("fail") {
                        return futures::stream::iter(vec![Err(WireError::failed(iface::WAN1, m.trim()))]).boxed();
                    }
                    futures::stream::iter([25, 50, 75, 100])
                        .then(|p| async move {
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                            Ok((json!({ "percent": p, "down_mbps": 300.0, "up_mbps": null, "done": p == 100 }), p != 100))
                        })
                        .boxed()
                })
                .boxed(),
        )
    }
}

fn observation(line: &str) -> Option<Value> {
    let w: Vec<&str> = line.split_whitespace().collect();
    Some(match w.as_slice() {
        ["link-down", port] => json!({ "kind": "link_down", "port": port }),
        ["link-up", port] => json!({ "kind": "link_up", "port": port }),
        ["new-mac", mac, rest @ ..] => json!({ "kind": "new_mac", "mac": mac, "port": rest.first() }),
        ["drift", area] => json!({ "kind": "drift", "detail": format!("{area} changed behind the HAL's back") }),
        _ => return None,
    })
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Arc::new(Cli {
        with_schedules: std::env::args().any(|a| a == "--schedules"),
        waiting: Arc::default(),
        obs: broadcast::channel(16).0,
    });

    // Lines from the person go to the waiting call, or else become observations.
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let (waiting, obs) = (cli.waiting.clone(), cli.obs.clone());
    tokio::spawn(async move {
        while let Some(l) = rx.recv().await {
            if let Some(w) = waiting.lock().unwrap().take() {
                let _ = w.send(l);
                continue;
            }
            match observation(&l) {
                Some(o) => {
                    let n = obs.send(o).unwrap_or(0);
                    println!("  sent to {n} observer(s)");
                }
                None => println!("  no call is waiting. Observations: link-down <port>, link-up <port>, new-mac <mac> [port], drift <area>"),
            }
        }
    });
    serve(cli, &hal_socket()).await
}
