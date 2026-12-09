//! The OpenWrt adoption driver (#209): one driver for every switch and access point that runs
//! OpenWrt, through its documented interfaces alone, UCI over ubus ([`super::ubus`]), signed in as
//! `root` as LuCI is. No page is read.
//!
//! **How it maps onto the steps.** OpenWrt stages every UCI change in the session that made it, and
//! applies none until asked: the VLANs (DSA `bridge-vlan` sections on its bridge, `br-lan`) and its
//! ports by role are staged, each read back as staged; its new root password is set at once (it isn't
//! UCI), read back by signing in with it; its management is staged onto the Infrastructure VLAN by
//! DHCP, and then everything staged is applied together, **with rollback**: unless the router
//! confirms it within [`OpenWrt::rollback`], OpenWrt puts every change back by itself. The save is
//! that confirmation, made once the router reaches it on the Infrastructure VLAN.
//!
//! **The way back** ([`Session::undo`]). Staged changes never applied go with the session; applied
//! ones not confirmed OpenWrt rolls back by itself; the root password, the one change that holds at
//! once, is set back to none, as at its first boot.
//!
//! **What it can't do yet.** OpenWrt comes with no SNMP agent and no LLDP agent, and the LuCI root
//! session may not set one up, so [`Session::community`] sets nothing, and the router can't read or
//! check an adopted one over SNMP: that needs a ubus reader (#209's findings).
//!
//! Tested on OpenWrt 25.12.6 (x86-64, in a container, as a four-port switch).

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use serde_json::{Value, json};

use super::{
    Driver, Failure, Session, Survey, Timing, WebPorts,
    http::Web,
    ubus::{self, Ubus},
};
use crate::resources::PortRole;

/// The user every OpenWrt has, and LuCI signs in as.
pub const ROOT: &str = "root";
/// The VLAN the LAN is on: every port untagged, as the bridge carries it unfiltered at first boot.
const LAN: u16 = 1;
/// The bridge OpenWrt's first boot makes of a switch's ports, and the interface on it.
const BRIDGE: &str = "br-lan";
const INTERFACE: &str = "lan";
/// What the root session must be granted, by object, to adopt it: the UCI calls the driver makes,
/// and LuCI's password change.
const GRANTS: &[(&str, &[&str])] = &[
    ("uci", &["get", "set", "add", "delete", "changes", "apply", "confirm"]),
    ("luci", &["setPassword"]),
    ("system", &["board"]),
];
/// The UCI configs it writes.
const WRITTEN: &[&str] = &["network", "dhcp"];

/// The OpenWrt driver, its ubus reached on these ports.
pub struct OpenWrt {
    pub web: WebPorts,
    pub timing: Timing,
    /// How long OpenWrt waits for the save once the changes are applied, before it puts every one
    /// back by itself: the router's wait for it on the Infrastructure VLAN, and the save after.
    pub rollback: Duration,
}

impl OpenWrt {
    /// How long OpenWrt waits for the save: the 90 seconds the router waits to reach an adopted
    /// switch, with time to spare for the save.
    pub const ROLLBACK: Duration = Duration::from_secs(180);
}

#[async_trait::async_trait]
impl Driver for OpenWrt {
    async fn survey(&self, at: Ipv4Addr) -> Option<Survey> {
        let mut ubus = Ubus::new(Web::new(self.web, self.timing.answer));
        // At its first boot root has no password; one with a password set refuses the empty one.
        let fresh = match ubus.login(at, ROOT, "").await {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err("It isn't at its first-boot settings: root has a password.".to_string()),
            Err(_) => return None,
        };
        let board = ubus.call(at, "system", "board", json!({})).await.ok();
        let firmware = board.as_ref().and_then(firmware_of);
        let fresh = match fresh {
            Ok(()) => first_boot(&mut ubus, at)
                .await
                .map(|_| ())
                .map_err(|f| format!("It isn't at its first-boot settings: {f}.")),
            no => no,
        };
        Some(Survey { firmware, fresh })
    }

    async fn session(&self, at: Ipv4Addr) -> Box<dyn Session> {
        Box::new(OpenWrtSession {
            at,
            web: self.web,
            timing: self.timing,
            rollback: self.rollback,
            ubus: Ubus::new(Web::new(self.web, self.timing.answer)),
            bridge: None,
            password: None,
            applied: None,
        })
    }
}

/// Its firmware as `system board` tells it: `25.12.6 (r33311-981c978eff)`, its version first, as
/// [`crate::profiles::Adoption::tested`] reads it; `None` for one that isn't OpenWrt.
pub fn firmware_of(board: &Value) -> Option<String> {
    let release = board.get("release")?;
    if release.get("distribution").and_then(Value::as_str) != Some("OpenWrt") {
        return None;
    }
    let version = release.get("version").and_then(Value::as_str)?;
    Some(match release.get("revision").and_then(Value::as_str) {
        Some(revision) => format!("{version} ({revision})"),
        None => version.to_string(),
    })
}

/// Its bridge, as its first boot makes it: the `device` section of `br-lan`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bridge {
    /// Its UCI section: anonymous as the first boot makes it (`cfg030f15`).
    section: String,
    /// Its ports, by name: `lan1`, `lan2`, … on a switch.
    ports: Vec<String>,
}

/// One adoption of an OpenWrt device.
struct OpenWrtSession {
    /// Where it was when the adoption started.
    at: Ipv4Addr,
    web: WebPorts,
    timing: Timing,
    rollback: Duration,
    ubus: Ubus,
    /// Its bridge, once [`Session::inspect`] read it.
    bridge: Option<Bridge>,
    /// Its new root password, once it was set.
    password: Option<String>,
    /// The Infrastructure VLAN, once its changes were applied, waiting for the save.
    applied: Option<u16>,
}

/// Whether the root session was granted every call the driver makes (`acls` as `session login`
/// told them), and if not, the first it lacks.
fn granted(acls: &Value) -> Result<(), Failure> {
    for (object, methods) in GRANTS {
        let allowed = acls.pointer(&format!("/ubus/{object}")).and_then(Value::as_array);
        for method in *methods {
            if !allowed.is_some_and(|a| a.iter().any(|m| m.as_str() == Some(*method))) {
                return Err(Failure::new(format!("its root session may not call {object} {method}")));
            }
        }
    }
    for config in WRITTEN {
        let rights = acls.pointer(&format!("/uci/{config}")).and_then(Value::as_array);
        if !rights.is_some_and(|r| r.iter().any(|m| m.as_str() == Some("write"))) {
            return Err(Failure::new(format!("its root session may not change its {config} settings")));
        }
    }
    Ok(())
}

/// The sections of `config` of type `kind`, by name, as `uci get` gives them.
async fn sections(ubus: &mut Ubus, at: Ipv4Addr, config: &str, kind: &str) -> Result<BTreeMap<String, Value>, Failure> {
    match ubus.call(at, "uci", "get", json!({ "config": config, "type": kind })).await {
        Ok(data) => Ok(data
            .get("values")
            .and_then(Value::as_object)
            .map(|all| all.iter().map(|(name, s)| (name.clone(), s.clone())).collect())
            .unwrap_or_default()),
        // None of that type.
        Err(ubus::Error::Status(5)) => Ok(BTreeMap::new()),
        Err(e) => Err(e.failure(&format!("its {config} settings couldn't be read"))),
    }
}

/// The section `section` of `config`, as staged in the session: its options.
async fn section(ubus: &mut Ubus, at: Ipv4Addr, config: &str, section: &str) -> Result<Option<Value>, Failure> {
    match ubus.call(at, "uci", "get", json!({ "config": config, "section": section })).await {
        Ok(data) => Ok(data.get("values").cloned()),
        Err(ubus::Error::Status(4 | 5)) => Ok(None),
        Err(e) => Err(e.failure(&format!("{config}.{section} couldn't be read"))),
    }
}

fn text<'a>(section: &'a Value, option: &str) -> Option<&'a str> {
    section.get(option).and_then(Value::as_str)
}

fn list(section: &Value, option: &str) -> Vec<String> {
    match section.get(option) {
        Some(Value::Array(items)) => items.iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
        Some(Value::String(one)) => one.split_whitespace().map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// Whether it is at its first-boot settings, read in the signed-in session: its bridge `br-lan` of
/// its ports, the LAN on it with a fixed address, no bridge VLAN, nothing staged. Its bridge if so,
/// and if not, why not, in words.
async fn first_boot(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Bridge, Failure> {
    let devices = sections(ubus, at, "network", "device").await?;
    let bridge = devices
        .iter()
        .find(|(_, d)| text(d, "name") == Some(BRIDGE) && text(d, "type") == Some("bridge"))
        .map(|(section, d)| Bridge { section: section.clone(), ports: list(d, "ports") })
        .ok_or_else(|| Failure::new(format!("it has no bridge {BRIDGE}")))?;
    if bridge.ports.is_empty() {
        return Err(Failure::new(format!("its bridge {BRIDGE} has no ports")));
    }
    if !sections(ubus, at, "network", "bridge-vlan").await?.is_empty() {
        return Err(Failure::new("it has bridge VLANs"));
    }
    let lan = section(ubus, at, "network", INTERFACE)
        .await?
        .ok_or_else(|| Failure::new(format!("it has no interface {INTERFACE}")))?;
    if text(&lan, "device") != Some(BRIDGE) || text(&lan, "proto") != Some("static") {
        return Err(Failure::new(format!("its interface {INTERFACE} isn't on {BRIDGE} at a fixed address")));
    }
    let changes = ubus
        .call(at, "uci", "changes", json!({}))
        .await
        .map_err(|e| e.failure("its staged changes couldn't be read"))?;
    if changes.get("changes").and_then(Value::as_object).is_some_and(|c| !c.is_empty()) {
        return Err(Failure::new("it has changes staged"));
    }
    Ok(bridge)
}

/// The `bridge-vlan` section of VLAN `vlan`.
fn vlan_section(vlan: u16) -> String {
    format!("wrenway_vlan{vlan}")
}

/// The members of VLAN `vlan` on the bridge's `ports`, each as `bridge-vlan` lists it (`lan1:u*`
/// untagged and its PVID, `lan1:t` tagged), with each port of `roles`, port N being `lanN`, as its
/// role says: a trunk has the LAN untagged and every other VLAN tagged; an untagged port (or a MAB
/// one: it does no MAB) the LAN alone, untagged; a disabled one no VLAN at all. Every other port
/// stays on the LAN untagged, as it came.
pub fn members(ports: &[String], roles: &BTreeMap<u32, PortRole>, vlan: u16) -> Vec<String> {
    ports
        .iter()
        .filter_map(|port| {
            let role = roles.iter().find(|(n, _)| port_name(**n) == *port).map(|(_, role)| *role);
            match (role, vlan == LAN) {
                (Some(PortRole::Disabled), _) => None,
                (_, true) => Some(format!("{port}:u*")),
                (Some(PortRole::Trunk), false) => Some(format!("{port}:t")),
                (_, false) => None,
            }
        })
        .collect()
}

/// The name of port `port`, as OpenWrt's DSA names a switch's front ports: `lan1` for port 1.
pub fn port_name(port: u32) -> String {
    format!("lan{port}")
}

impl OpenWrtSession {
    /// Signs in as root with its password, none until the new one is set.
    async fn sign_in(&mut self, at: Ipv4Addr) -> Result<Value, Failure> {
        let password = self.password.clone().unwrap_or_default();
        match self.ubus.login(at, ROOT, &password).await {
            Ok(Some(acls)) => Ok(acls),
            Ok(None) if self.password.is_some() => Err(Failure::new("its ubus refused its new root password")),
            Ok(None) => {
                Err(Failure::new("its ubus refused root without a password: it isn't at its first-boot settings"))
            }
            Err(e) => Err(e.failure("its ubus couldn't be reached")),
        }
    }

    /// Its bridge, as [`Session::inspect`] read it.
    fn bridge(&self) -> Result<Bridge, Failure> {
        self.bridge.clone().ok_or_else(|| Failure::new("it wasn't inspected first"))
    }

    /// Stages `values` into `section` of `config`, and reads them back as staged.
    async fn stage(&mut self, config: &str, name: &str, values: Value, what: &str) -> Result<(), Failure> {
        let at = self.at;
        self.ubus
            .call(at, "uci", "set", json!({ "config": config, "section": name, "values": values }))
            .await
            .map_err(|e| e.failure(&format!("it refused {what}")))?;
        let staged = section(&mut self.ubus, at, config, name).await?.unwrap_or(Value::Null);
        let shows = values.as_object().is_some_and(|wanted| {
            wanted.iter().all(|(option, value)| match value {
                Value::Array(_) => list(&staged, option) == list(&json!({ "v": value }), "v"),
                _ => staged.get(option) == Some(value),
            })
        });
        if !shows {
            return Err(Failure::new(format!("{what} didn't show once staged")));
        }
        Ok(())
    }

    /// Whether `password` signs root in at `at`, in a session of its own.
    async fn takes(&self, at: Ipv4Addr, password: &str) -> Result<bool, Failure> {
        let mut other = Ubus::new(Web::new(self.web, self.timing.answer));
        other
            .login(at, ROOT, password)
            .await
            .map(|acls| acls.is_some())
            .map_err(|e| e.failure("its ubus couldn't be reached"))
    }
}

#[async_trait::async_trait]
impl Session for OpenWrtSession {
    async fn inspect(&mut self) -> Result<(), Failure> {
        let at = self.at;
        let acls = self.sign_in(at).await?;
        granted(&acls)?;
        let board = self
            .ubus
            .call(at, "system", "board", json!({}))
            .await
            .map_err(|e| e.failure("its board couldn't be read"))?;
        let firmware = firmware_of(&board).ok_or_else(|| Failure::new("it doesn't tell itself OpenWrt"))?;
        let bridge = first_boot(&mut self.ubus, at).await?;
        tracing::info!(
            "adoption: the OpenWrt {firmware} at {at} is at its first-boot settings, its bridge's ports {}",
            bridge.ports.join(", ")
        );
        self.bridge = Some(bridge);
        Ok(())
    }

    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure> {
        let bridge = self.bridge()?;
        let at = self.at;
        // The LAN's too: once the bridge filters VLANs, it carries only those it has.
        let all = std::iter::once(LAN).chain(vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN));
        for vlan in all {
            let name = vlan_section(vlan);
            if section(&mut self.ubus, at, "network", &name).await?.is_none() {
                self.ubus
                    .call(at, "uci", "add", json!({ "config": "network", "type": "bridge-vlan", "name": name }))
                    .await
                    .map_err(|e| e.failure(&format!("it refused VLAN {vlan}")))?;
            }
            self.stage(
                "network",
                &name,
                json!({ "device": BRIDGE, "vlan": vlan.to_string() }),
                &format!("VLAN {vlan}"),
            )
            .await?;
            tracing::info!("adoption: VLAN {vlan} staged on the OpenWrt at {at}");
        }
        self.stage("network", &bridge.section, json!({ "vlan_filtering": "1" }), "its bridge's VLAN filtering").await
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<(), Failure> {
        let bridge = self.bridge()?;
        if let Some(port) = roles.keys().find(|p| !bridge.ports.contains(&port_name(**p))) {
            return Err(Failure::new(format!("its bridge has no port {}", port_name(*port))));
        }
        for vlan in std::iter::once(LAN).chain(vlans.iter().copied().filter(|v| *v != LAN)) {
            let (members, name, what) =
                (members(&bridge.ports, roles, vlan), vlan_section(vlan), format!("VLAN {vlan}'s ports"));
            if members.is_empty() {
                // UCI takes no empty list: a VLAN no port carries has none.
                let at = self.at;
                self.ubus
                    .call(at, "uci", "delete", json!({ "config": "network", "section": name, "options": ["ports"] }))
                    .await
                    .or_else(|e| match e {
                        // It has none: not found.
                        ubus::Error::Status(4) => Ok(Value::Null),
                        e => Err(e.failure(&format!("it refused {what}"))),
                    })?;
                let staged = section(&mut self.ubus, at, "network", &name).await?.unwrap_or(Value::Null);
                if staged.get("ports").is_some() {
                    return Err(Failure::new(format!("{what} didn't show once staged")));
                }
            } else {
                self.stage("network", &name, json!({ "ports": members }), &what).await?;
            }
            tracing::info!("adoption: VLAN {vlan}'s ports staged on the OpenWrt at {}", self.at);
        }
        Ok(())
    }

    async fn admin_password(&mut self, password: &str) -> Result<(), Failure> {
        let at = self.at;
        if self.ubus.web.over_https() == Some(false) {
            tracing::warn!("adoption: the OpenWrt at {at} serves no HTTPS: its new root password goes over plain HTTP");
        }
        self.ubus
            .call(at, "luci", "setPassword", json!({ "username": ROOT, "password": password }))
            .await
            .map_err(|e| e.failure("it refused the new root password"))?;
        // Possibly set: the undo sets it back.
        self.password = Some(password.to_string());
        // Read back: the new one signs in, and none no more.
        if !self.takes(at, password).await? || self.takes(at, "").await? {
            return Err(Failure::new("it didn't take the new root password"));
        }
        tracing::info!("adoption: the root password of the OpenWrt at {at} was set");
        Ok(())
    }

    async fn community(&mut self, _own: &str) -> Result<(), Failure> {
        // OpenWrt comes with no SNMP agent, and root's LuCI session may not set one up.
        tracing::warn!(
            "adoption: the OpenWrt at {} has no SNMP agent the router may set up: it gets no community",
            self.at
        );
        Ok(())
    }

    async fn management(&mut self, vlan: u16) -> Result<(), Failure> {
        let at = self.at;
        let interface = format!("{BRIDGE}.{vlan}");
        self.stage("network", INTERFACE, json!({ "device": interface, "proto": "dhcp" }), "its management").await?;
        self.ubus
            .call(
                at,
                "uci",
                "delete",
                json!({ "config": "network", "section": INTERFACE, "options": ["ipaddr", "netmask", "ip6assign"] }),
            )
            .await
            .or_else(|e| match e {
                // It has none of them: not found.
                ubus::Error::Status(4) => Ok(Value::Null),
                e => Err(e.failure("it refused to drop its fixed address")),
            })?;
        // A switch serves no addresses: its DHCP and router advertisements off on the LAN interface.
        if section(&mut self.ubus, at, "dhcp", INTERFACE).await?.is_some() {
            self.stage(
                "dhcp",
                INTERFACE,
                json!({ "ignore": "1", "dhcpv6": "disabled", "ra": "disabled" }),
                "its DHCP server off",
            )
            .await?;
        }
        let seconds = self.rollback.as_secs().max(1);
        // Everything staged at once, put back by itself unless the save confirms it. It may move before
        // it answers.
        match self.ubus.call(at, "uci", "apply", json!({ "rollback": true, "timeout": seconds })).await {
            Ok(_) | Err(ubus::Error::NoAnswer(_)) => {}
            Err(e) => return Err(e.failure("it refused to apply its changes")),
        }
        self.applied = Some(vlan);
        tracing::info!(
            "adoption: the OpenWrt at {at} applied its changes, its management onto VLAN {vlan}: it puts them back \
             unless they are saved within {seconds} seconds"
        );
        Ok(())
    }

    async fn answers(&mut self, at: Ipv4Addr, _own: &str) -> bool {
        // In the session, which holds wherever it moved.
        self.ubus.call(at, "uci", "changes", json!({})).await.is_ok()
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<(), Failure> {
        let Some(vlan) = self.applied else { return Err(Failure::new("nothing was applied to save")) };
        match self.ubus.call(at, "uci", "confirm", json!({})).await {
            Ok(_) => {}
            Err(ubus::Error::Status(5)) => {
                return Err(Failure::new("it had put its changes back already: the save came too late"));
            }
            Err(e) => return Err(e.failure("it refused the save")),
        }
        // Read back: its management as applied, and nothing left staged.
        let lan = section(&mut self.ubus, at, "network", INTERFACE).await?.unwrap_or(Value::Null);
        if text(&lan, "device") != Some(&*format!("{BRIDGE}.{vlan}")) || text(&lan, "proto") != Some("dhcp") {
            return Err(Failure::new("its saved management isn't on the Infrastructure VLAN"));
        }
        self.applied = None;
        tracing::info!("adoption: the OpenWrt at {at} saved its changes");
        Ok(())
    }

    async fn undo(&mut self, at: Ipv4Addr) -> bool {
        if self.applied.is_some() {
            tracing::info!(
                "adoption: the OpenWrt at {} puts its applied changes back by itself within {} seconds",
                self.at,
                self.rollback.as_secs()
            );
        }
        if self.password.is_none() {
            return true;
        }
        for at in [at, self.at] {
            let reset = self.ubus.call(at, "luci", "setPassword", json!({ "username": ROOT, "password": "" })).await;
            if reset.is_ok() && self.takes(at, "").await.unwrap_or(false) {
                self.password = None;
                tracing::info!("adoption: the root password of the OpenWrt at {at} was set back to none");
                return true;
            }
        }
        tracing::warn!("adoption: the root password of the OpenWrt at {} couldn't be set back", self.at);
        false
    }
}

#[cfg(test)]
mod tests;
