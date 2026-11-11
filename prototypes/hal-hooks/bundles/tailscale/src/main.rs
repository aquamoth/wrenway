//! PROTOTYPE. `tailscale-hal-plugin`: the bundle's HAL half. Serves `Tailscale1` from the HAL
//! socket directory. It would drive the real `tailscale` CLI; here it only prints the command.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Value, json};
use tailscale_bundle::{IDL, TAILSCALE1, TailscaleState, TailscaleStatus, socket_name};
use wrenway_hal_varlink::{Dispatch, WireError, hal_dir, serve};

struct Plugin {
    state: Mutex<Option<TailscaleState>>,
}

#[async_trait]
impl Dispatch for Plugin {
    fn product(&self) -> String {
        "tailscale-hal-plugin".into()
    }
    fn interfaces(&self) -> Vec<String> {
        vec![TAILSCALE1.into()]
    }
    fn idl(&self, interface: &str) -> Option<String> {
        (interface == TAILSCALE1).then(|| IDL.to_string())
    }
    async fn call(&self, method: &str, p: Value) -> Result<Value, WireError> {
        match method.strip_prefix(TAILSCALE1).unwrap_or_default() {
            ".Apply" => {
                let d: TailscaleState = serde_json::from_value(p["desired"].clone())
                    .map_err(|e| WireError::failed(TAILSCALE1, e.to_string()))?;
                let cmd = if d.enabled {
                    format!(
                        "tailscale up --advertise-routes=<subnets of {}>{}",
                        d.advertise_groups.join(","),
                        if d.exit_node { " --advertise-exit-node" } else { "" }
                    )
                } else {
                    "tailscale down".into()
                };
                println!("[tailscale HAL plugin] would run: {cmd}");
                println!("[tailscale HAL plugin] would add its own nft table for tailscale0 (how it coexists with the HAL's rules is open)");
                *self.state.lock().unwrap() = Some(d);
                Ok(json!({ "summary": format!("tailscale converged ({cmd})") }))
            }
            ".Status" => {
                let on = self.state.lock().unwrap().as_ref().is_some_and(|s| s.enabled);
                let s = TailscaleStatus {
                    backend: if on { "Running" } else { "Stopped" }.into(),
                    address: on.then(|| "100.64.0.7".into()),
                };
                Ok(serde_json::to_value(s).unwrap())
            }
            _ => Err(WireError::named("org.varlink.service.MethodNotFound", json!({ "method": method }))),
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let p = Plugin { state: Mutex::new(None) };
    serve(Arc::new(p), &hal_dir().join(socket_name())).await
}
