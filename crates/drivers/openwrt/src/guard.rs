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

fn rules(port: u32) -> String {
    include_str!("guard.nft").replace("{uplink}", &port.to_string())
}

async fn file(ubus: &mut Ubus, at: Ipv4Addr) -> Result<String, Failure> {
    match ubus.call(at, "file", "read", json!({"path":PATH})).await {
        Ok(v) => v["data"].as_str().map(String::from).ok_or_else(|| Failure::new("invalid firewall file reply")),
        Err(Error::Status(4)) => Ok(String::new()),
        Err(e) => Err(e.failure("couldn't read its firewall file")),
    }
}

fn options() -> Value {
    json!({"type":"nftables","position":"ruleset-append","path":PATH,"enabled":"1"})
}

async fn live(ubus: &mut Ubus, at: Ipv4Addr) -> Option<u32> {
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
    let port = crate::read::port_number(expressions.first()?[0]["match"]["right"].as_str()?)?;
    // Captured on the switch image. Handles and the interface name vary.
    let expected: Value =
        serde_json::from_str(&include_str!("guard.json").replace("lan4", &crate::port_name(port))).ok()?;
    (hooked && expected == json!(expressions)).then_some(port)
}

pub async fn read(ubus: &mut Ubus, at: Ipv4Addr) -> Guard {
    let Ok(board) = ubus.call(at, "system", "board", json!({})).await else { return Guard::Unavailable };
    if board.pointer("/release/target").and_then(Value::as_str) != Some("x86/64") {
        return Guard::Unavailable;
    }
    let Ok(contents) = file(ubus, at).await else { return Guard::Unavailable };
    let Ok(include) = section(ubus, at, "firewall", NAME).await else { return Guard::Unavailable };
    // A name collision alone never gives us ownership of a user's firewall file.
    let ours =
        include.as_ref().is_some_and(|s| s[".type"] == "include" && s["path"] == PATH && s["type"] == "nftables");
    if !ours
        && !contents.starts_with("add table bridge wrenway\n")
        && (include.is_some() || !contents.trim().is_empty())
    {
        return Guard::Unavailable;
    }
    if let Some(include) = include
        && include[".type"] == "include"
        && options().as_object().unwrap().iter().all(|(k, v)| include[k] == *v)
        && let Some(port) = live(ubus, at).await
        && contents == rules(port)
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
    // Recreate just this include so fw4 reloads even after a live-only edit.
    if section(ubus, at, "firewall", NAME).await?.is_some() {
        ubus.call(at, "uci", "delete", json!({"config":"firewall","section":NAME}))
            .await
            .map_err(|e| e.failure("couldn't reset the guard"))?;
    }
    ubus.call(at, "uci", "add", json!({"config":"firewall","name":NAME,"type":"include"}))
        .await
        .map_err(|e| e.failure("couldn't add the guard"))?;
    stage(ubus, at, "firewall", NAME, options(), "its DHCP and router advertisement guard").await?;
    if file(ubus, at).await? != rules(port) {
        ubus.call(at, "file", "write", json!({"path":PATH,"data":rules(port)}))
            .await
            .map_err(|e| e.failure("couldn't write the guard"))?;
    }
    Ok(true)
}
