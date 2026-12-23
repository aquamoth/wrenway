//! OpenWrt software bridges (#313). LuCI grants access to one firewall include and to nft's
//! JSON listing. Compare the live expressions as well as the persistent file and include.
//! Hardware switching can bypass this hook entirely.
use crate::{
    section, stage,
    ubus::{Error, Ubus},
};
use serde_json::{Value, json};
use std::net::Ipv4Addr;
use wrenway_adoption::{Failure, reading::Guard};

const PATH: &str = "/etc/firewall.user";
const NAME: &str = "wrenway";

const SETTINGS: &str = "wrenway_guard";
/// The kernel's bridge filtering its rules need, which OpenWrt's images leave out, installed with
/// the forwarding table's packages (#214), and its file that tells it is installed.
pub const MODULE: (&str, &str) = ("kmod-nft-bridge", "/etc/modules.d/nft-bridge");
const SCRIPT: &str = include_str!("guard.sh");

async fn file(ubus: &mut Ubus, at: Ipv4Addr) -> Result<String, Failure> {
    match ubus.call(at, "file", "read", json!({"path":PATH})).await {
        Ok(v) => v["data"].as_str().map(String::from).ok_or_else(|| Failure::new("invalid firewall file reply")),
        Err(Error::Status(4)) => Ok(String::new()),
        Err(e) => Err(e.failure("couldn't read its firewall file")),
    }
}

fn options() -> Value {
    json!({"type":"script","fw4_compatible":"1","path":PATH,"enabled":"1"})
}

async fn live(ubus: &mut Ubus, at: Ipv4Addr, device: &str) -> Option<bool> {
    let reply = ubus
        .call(at, "file", "exec", json!({"command":"/usr/sbin/nft","params":["--terse","--json","list","ruleset"]}))
        .await
        .ok()?;
    let listing: Value = serde_json::from_str(reply["stdout"].as_str()?).ok()?;
    let mut hooked = false;
    let mut expressions = vec![];
    for entry in listing["nftables"].as_array()? {
        let c = &entry["chain"];
        if c["family"] == "bridge"
            && c["table"] == NAME
            && c["name"] == "ingress"
            && c["hook"] == "prerouting"
            && c["prio"] == -300
        {
            hooked = true;
        }
        let r = &entry["rule"];
        if r["family"] == "bridge" && r["table"] == NAME && r["chain"] == "ingress" {
            expressions.push(&r["expr"]);
        }
    }
    // Captured on the switch image. Handles and the interface name vary.
    let expected: Value = serde_json::from_str(&include_str!("guard.json").replace("lan4", device)).ok()?;
    Some(hooked && expected == json!(expressions))
}

async fn socket(ubus: &mut Ubus, at: Ipv4Addr, port: u32) -> Result<String, Failure> {
    let Some((_, ports)) = crate::ap_ports(ubus, at).await? else { return Ok(crate::port_name(port)) };
    ports
        .iter()
        .find(|p| crate::number(&ports, p) == Some(port))
        .cloned()
        .ok_or_else(|| Failure::new("its uplink is missing"))
}

/// Whether its guard would run, a software bridge's (`x86/64`), but lacks [`MODULE`].
pub async fn wants_module(ubus: &mut Ubus, at: Ipv4Addr) -> bool {
    software_bridge(ubus, at).await
        && crate::table::missing(ubus, at, &[MODULE]).await.is_ok_and(|missing| !missing.is_empty())
}

async fn software_bridge(ubus: &mut Ubus, at: Ipv4Addr) -> bool {
    let Ok(board) = ubus.call(at, "system", "board", json!({})).await else { return false };
    board.pointer("/release/target").and_then(Value::as_str) == Some("x86/64")
}

/// Its guard as it is: none to set without [`MODULE`], until it is installed.
pub async fn read(ubus: &mut Ubus, at: Ipv4Addr) -> Guard {
    if !software_bridge(ubus, at).await
        || !crate::table::missing(ubus, at, &[MODULE]).await.is_ok_and(|missing| missing.is_empty())
    {
        return Guard::Unavailable;
    }
    let Ok(contents) = file(ubus, at).await else { return Guard::Unavailable };
    let Ok(include) = section(ubus, at, "firewall", NAME).await else { return Guard::Unavailable };
    let Ok(settings) = section(ubus, at, "firewall", SETTINGS).await else { return Guard::Unavailable };
    // Check ownership separately. Never replace an unrelated file or section.
    if (!contents.trim().is_empty() && !contents.starts_with("# Wrenway bridge guard."))
        || include.as_ref().is_some_and(|s| s[".type"] != "include" || s["path"] != PATH)
        || settings.as_ref().is_some_and(|s| s[".type"] != "wrenway")
    {
        return Guard::Unavailable;
    }
    if contents == SCRIPT
        && let Some(include) = include
        && options().as_object().unwrap().iter().all(|(k, v)| include[k] == *v)
        && let Some(settings) = settings
        && let Some(port) = settings["uplink"].as_str().and_then(|v| v.parse::<u32>().ok())
        && let Ok(device) = socket(ubus, at, port).await
        && settings["device"] == device
        && live(ubus, at, &device).await == Some(true)
    {
        return Guard::Trusted(port);
    }
    Guard::Drift
}

pub async fn prepare(ubus: &mut Ubus, at: Ipv4Addr, port: u32) -> Result<bool, Failure> {
    let guard = read(ubus, at).await;
    if guard == Guard::Unavailable || guard == Guard::Trusted(port) {
        return Ok(false);
    }
    let device = socket(ubus, at, port).await?;
    // Recreate our sections so fw4 reloads even after a live-only edit.
    for (name, kind, values) in
        [(NAME, "include", options()), (SETTINGS, "wrenway", json!({"uplink":port.to_string(),"device":device}))]
    {
        if section(ubus, at, "firewall", name).await?.is_some() {
            ubus.call(at, "uci", "delete", json!({"config":"firewall","section":name}))
                .await
                .map_err(|e| e.failure("couldn't reset the guard"))?;
        }
        ubus.call(at, "uci", "add", json!({"config":"firewall","name":name,"type":kind}))
            .await
            .map_err(|e| e.failure("couldn't add the guard"))?;
        stage(ubus, at, "firewall", name, values, "its DHCP and router advertisement guard").await?;
    }
    let current = file(ubus, at).await?;
    if current != SCRIPT {
        if !current.trim().is_empty() && !current.starts_with("# Wrenway bridge guard.") {
            return Err(Failure::new("its firewall file changed while setting the guard"));
        }
        ubus.call(at, "file", "write", json!({"path":PATH,"data":SCRIPT}))
            .await
            .map_err(|e| e.failure("couldn't write the guard"))?;
        if file(ubus, at).await? != SCRIPT {
            return Err(Failure::new("its firewall file didn't read back"));
        }
    }
    Ok(true)
}
