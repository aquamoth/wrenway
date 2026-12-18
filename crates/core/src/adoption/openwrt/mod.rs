//! The OpenWrt adoption driver (#209): a switch that runs OpenWrt's switch build (the `realtek`
//! target), at its first boot, through its documented interfaces alone, UCI over ubus
//! ([`super::ubus`]), over HTTPS alone, signed in as `root` as LuCI is. No page is read. The switch
//! build's first boot puts the switch's ports in one VLAN-aware bridge (`switch`), the LAN on VLAN 1
//! at a fixed address, and serves no addresses: no DHCP server and no router advertisements.
//!
//! **How it maps onto the steps.** OpenWrt stages every UCI change in the session that made it, and
//! applies none until asked: the VLANs (a DSA `bridge-vlan` section each on its bridge, beside the
//! LAN's VLAN 1 its first boot made) and its ports by role are staged, each read back as staged; its
//! new root password is set at once (it isn't UCI), read back by signing in with it; its management
//! is staged onto the Infrastructure VLAN by DHCP, and then everything staged is applied together,
//! **with rollback**: unless the router confirms it within [`OpenWrt::rollback`], OpenWrt puts every
//! change back by itself. The save is that confirmation, made once the router reaches it on the
//! Infrastructure VLAN and has read back what it applied, so nothing can fail after it.
//!
//! **The way back** ([`Session::undo`]). Staged changes never applied go with the session; applied
//! ones not confirmed OpenWrt rolls back by itself; the root password, the one change that holds at
//! once and through a restart, is set back to the empty one. Once its changes were applied, it may
//! be reached at neither address until OpenWrt has put them back, so the undo waits for that and
//! sets the password back at its first-boot address. Afterwards only the empty password signs it
//! in, where at its first boot any did: OpenWrt keeps a hash of the empty one, and no call LuCI's
//! root may make clears it.
//!
//! **Found, read and checked over ubus too.** OpenWrt comes with no SNMP agent and no LLDP agent,
//! and the LuCI root session may not set one up, so [`Session::community`] sets nothing. The router
//! recognises one at its factory address by its ubus ([`Driver::recognise`], #213), and reads and
//! checks it over ubus ([`read`], #214), signed in as root: with the empty password of its first
//! boot before its adoption, with the one the router kept after it.
//!
//! Router builds with disabled factory radios can be adopted as access points (#215).
//! The same management move retires their server roles. Live rollback cannot guarantee
//! recovery across a power loss on 25.12.6. Verify the original configuration before
//! returning the password to its factory state. See [`wifi`] for ongoing radio management.

pub mod read;
pub mod wifi;

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use serde_json::{Value, json};

use super::{
    Driver, Failure, Reach, Session, Survey, Timing, Unread, WebPorts,
    http::Web,
    ubus::{self, Ubus},
};
use crate::{resources::PortRole, state::InfrastructureKind};

/// The user every OpenWrt has, and LuCI signs in as.
pub const ROOT: &str = "root";
/// The VLAN the LAN is on: every port untagged on it at its first boot.
const LAN: u16 = 1;
/// The interface OpenWrt's first boot puts on the bridge of the switch's ports.
const INTERFACE: &str = "lan";
/// What the root session must be granted, by object, to adopt it: the UCI calls the driver makes,
/// and LuCI's password change.
const GRANTS: &[(&str, &[&str])] = &[
    ("uci", &["get", "set", "add", "delete", "changes", "apply", "confirm"]),
    ("luci", &["setPassword"]),
    ("system", &["board"]),
];
/// The UCI configs it writes.
const WRITTEN: &[&str] = &["network"];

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

    /// A client of the ubus `reach` reaches: over HTTPS alone, through its connector, to the
    /// certificate pinned for it, if one is.
    fn ubus(&self, reach: &Reach) -> Ubus {
        Ubus::new(
            Web::https_only(self.web, self.timing.answer).through(reach.connector.clone()).pinned_to(reach.pin.clone()),
        )
    }

    /// A session signed in as root with `password` at `reach`, or why not.
    async fn signed_in(&self, reach: &Reach, password: &str) -> Result<Ubus, Unread> {
        let mut ubus = self.ubus(reach);
        match ubus.login(reach.at, ROOT, password).await {
            Ok(Some(_)) => Ok(ubus),
            Ok(None) => Err(Unread::Password),
            Err(ubus::Error::OtherCertificate) => Err(Unread::OtherCertificate),
            Err(e) => Err(Unread::NoAnswer(e.failure("its ubus couldn't be reached").0)),
        }
    }
}

#[async_trait::async_trait]
impl Driver for OpenWrt {
    async fn survey(&self, reach: &Reach) -> Option<Survey> {
        let at = reach.at;
        let mut ubus = self.ubus(reach);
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

    async fn session(&self, reach: &Reach) -> Box<dyn Session> {
        Box::new(OpenWrtSession {
            at: reach.at,
            timing: self.timing,
            rollback: self.rollback,
            ubus: self.ubus(reach),
            bridge: None,
            factory: None,
            password: None,
            applied: None,
        })
    }

    /// OpenWrt's switch build at its first boot, or close to it: OpenWrt by its ubus (anything that
    /// answers a JSON-RPC call at `/ubus` without a session, `session access`, which OpenWrt answers
    /// to anyone and denies everything else to), root signing in with the empty password, its board
    /// telling OpenWrt's release, and either a switch layout or a router bridge with disabled
    /// factory radios. The latter is offered only for explicit AP adoption. Pin the certificate.
    async fn recognise(&self, reach: &Reach) -> Result<(Option<String>, InfrastructureKind), String> {
        let at = reach.at;
        let mut ubus = self.ubus(reach);
        match ubus.call(at, "session", "access", json!({})).await {
            Ok(_) | Err(ubus::Error::AccessDenied | ubus::Error::Refused(..) | ubus::Error::Status(_)) => {}
            Err(ubus::Error::NoAnswer(_) | ubus::Error::OtherCertificate) => {
                return Err("no ubus answers there".into());
            }
        }
        match ubus.login(at, ROOT, "").await {
            Ok(Some(_)) => {}
            Ok(None) => return Err("it is OpenWrt, but root has a password".into()),
            Err(e) => return Err(e.failure("it is OpenWrt, but root couldn't sign in").0),
        }
        let board = ubus.call(at, "system", "board", json!({})).await.ok();
        if board.as_ref().and_then(firmware_of).is_none() {
            return Err("it doesn't tell OpenWrt's release".into());
        }
        let kind = match laid_out_as_a_switch(&mut ubus, at).await {
            Ok(()) => InfrastructureKind::Switch,
            Err(_) if first_boot(&mut ubus, at).await.is_ok_and(|b| b.is_ap()) => InfrastructureKind::AccessPoint,
            Err(f) => return Err(format!("it is OpenWrt, but {f}")),
        };
        ubus.web.pinned().map(|pin| (Some(pin), kind)).ok_or_else(|| "it showed no certificate".into())
    }

    fn reads(&self) -> bool {
        true
    }

    async fn configure_wifi(
        &self,
        reach: &Reach,
        password: &str,
        house: &wifi::Household,
    ) -> Result<Option<wifi::Applied>, Failure> {
        if reach.pin.is_none() || password.is_empty() {
            return Err(Failure::new("no pinned access point"));
        }
        let mut ubus = match self.signed_in(reach, password).await {
            Ok(client) => client,
            Err(Unread::NoAnswer(_)) => return Ok(None),
            Err(_) => return Err(Failure::new("couldn't verify the access point")),
        };
        wifi::reconcile(&mut ubus, reach.at, house).await.map(Some)
    }

    async fn signs_in(&self, reach: &Reach, password: &str) -> Result<(), Unread> {
        self.signed_in(reach, password).await.map(|_| ())
    }

    async fn read(&self, reach: &Reach, password: &str) -> Result<crate::readings::ItemReading, Unread> {
        let mut ubus = self.signed_in(reach, password).await?;
        read::read(&mut ubus, reach.at).await.map_err(|f| Unread::NoAnswer(f.0))
    }

    async fn watch(&self, reach: &Reach, password: &str) -> Result<Box<dyn super::Watch>, Unread> {
        Ok(Box::new(Watching { ubus: self.signed_in(reach, password).await?, at: reach.at }))
    }

    /// As the uplink's burst: [`read::BURST`] calls anyone may make, each a connection of its own.
    async fn burst(&self, reach: &Reach) {
        let mut ubus = self.ubus(reach);
        for _ in 0..read::BURST {
            // The answer doesn't matter: each call reached it, answered or not.
            let _ = ubus.call(reach.at, "session", "access", json!({})).await;
        }
    }
}

/// An OpenWrt's ports' counters, read in one signed-in session.
struct Watching {
    ubus: Ubus,
    at: Ipv4Addr,
}

#[async_trait::async_trait]
impl super::Watch for Watching {
    async fn counters(&mut self) -> Result<crate::locating::Counters, Failure> {
        read::read_counters(&mut self.ubus, self.at).await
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

/// Its bridge, as its first boot makes it: the `device` section of the bridge the LAN is on.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bridge {
    /// Its name: `switch` on the switch build.
    name: String,
    /// The `bridge-vlan` section of the LAN's VLAN, as its first boot made it (`lan_vlan`).
    lan: String,
    /// Its ports, by name, as the LAN's VLAN has them: `lan1`, `lan2`, … on a switch.
    ports: Vec<String>,
}

impl Bridge {
    fn is_ap(&self) -> bool {
        self.name == "br-lan" && self.lan == "wrenway_native"
    }
    fn port(&self, number: u32) -> String {
        if self.ports == ["eth0"] && number == 1 { "eth0".into() } else { port_name(number) }
    }
}

async fn router_settings(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Vec<Value>, Failure> {
    let mut snapshot = Vec::new();
    for config in ["network", "wireless", "dhcp", "firewall"] {
        let reply = ubus
            .call(at, "uci", "get", json!({"config":config}))
            .await
            .map_err(|e| e.failure("couldn't inspect router settings"))?;
        snapshot.push(
            reply
                .get("values")
                .filter(|v| v.is_object())
                .cloned()
                .ok_or_else(|| Failure::new("missing router settings"))?,
        );
    }
    Ok(snapshot)
}

/// One adoption of an OpenWrt device.
struct OpenWrtSession {
    /// Where it was when the adoption started.
    at: Ipv4Addr,
    timing: Timing,
    rollback: Duration,
    ubus: Ubus,
    /// Its bridge, once [`Session::inspect`] read it.
    bridge: Option<Bridge>,
    factory: Option<Vec<Value>>,
    /// Its new root password, from the moment it was sent: it may have taken it even when no
    /// answer came back.
    password: Option<String>,
    /// Once its changes were applied, waiting for the save: the Infrastructure VLAN, and when
    /// OpenWrt puts them back unless they are saved.
    applied: Option<(u16, tokio::time::Instant)>,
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

/// Whether it is at its first-boot settings, read in the signed-in session, as OpenWrt's switch build
/// makes them (`config_generate`, from a board that names its bridge): its ports in a VLAN-aware
/// bridge (`switch`), the one bridge VLAN the LAN's, VLAN 1, every port on it listed bare, untagged
/// (`lan_vlan`), the LAN at a fixed address on that VLAN (`switch.1`). Its bridge if so, and if not,
/// why not, in words.
async fn first_boot(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Bridge, Failure> {
    let lan = section(ubus, at, "network", INTERFACE)
        .await?
        .ok_or_else(|| Failure::new(format!("it has no interface {INTERFACE}")))?;
    if text(&lan, "proto") != Some("static") {
        return Err(Failure::new(format!("its interface {INTERFACE} isn't at a fixed address")));
    }
    let device = text(&lan, "device").unwrap_or_default();
    let not_a_switch = || {
        Failure::new(format!(
            "its interface {INTERFACE} isn't on VLAN {LAN} of a VLAN-aware bridge, as OpenWrt's switch build puts it"
        ))
    };
    if device == "br-lan" {
        let radios = sections(ubus, at, "wireless", "wifi-device").await.unwrap_or_default();
        if radios.is_empty() {
            return Err(not_a_switch());
        }
        let interfaces = sections(ubus, at, "wireless", "wifi-iface").await?;
        if interfaces.len() != radios.len()
            || !radios.iter().all(|(id, radio)| {
                text(radio, "type") == Some("mac80211")
                    && interfaces.get(&format!("default_{id}")).is_some_and(|ap| {
                        text(ap, "mode") == Some("ap")
                            && text(ap, "device") == Some(id)
                            && text(ap, "ssid") == Some("OpenWrt")
                            && text(ap, "key").is_none()
                            && (text(ap, "disabled") == Some("1") || text(radio, "disabled") == Some("1"))
                    })
            })
        {
            return Err(Failure::new("its radios aren't at their first-boot settings"));
        }
        let devices = sections(ubus, at, "network", "device").await?;
        let bridge = devices
            .values()
            .find(|d| text(d, "name") == Some(device) && text(d, "type") == Some("bridge"))
            .ok_or_else(not_a_switch)?;
        let ports = list(bridge, "ports");
        if ports.is_empty()
            || (ports != ["eth0"] && ports.iter().any(|p| read::port_number(p).is_none()))
            || !sections(ubus, at, "network", "bridge-vlan").await?.is_empty()
        {
            return Err(not_a_switch());
        }
        return Ok(Bridge { name: device.into(), lan: "wrenway_native".into(), ports });
    }
    let (name, vlan) = device.rsplit_once('.').ok_or_else(not_a_switch)?;
    if vlan != LAN.to_string() {
        return Err(not_a_switch());
    }
    let devices = sections(ubus, at, "network", "device").await?;
    if !devices.values().any(|d| text(d, "name") == Some(name) && text(d, "type") == Some("bridge")) {
        return Err(not_a_switch());
    }
    let vlans = sections(ubus, at, "network", "bridge-vlan").await?;
    let [(section, lan_vlan)] = vlans.iter().collect::<Vec<_>>()[..] else {
        return Err(if vlans.is_empty() {
            not_a_switch()
        } else {
            Failure::new(format!("it has bridge VLANs besides VLAN {LAN}"))
        });
    };
    if text(lan_vlan, "device") != Some(name) || text(lan_vlan, "vlan") != Some(vlan) {
        return Err(not_a_switch());
    }
    // Every port listed bare, untagged, as its first boot lists them: one tagged, or another's PVID,
    // was set since.
    let ports = list(lan_vlan, "ports");
    if ports.is_empty() {
        return Err(Failure::new(format!("its bridge {name} has no ports")));
    }
    if let Some(set) = ports.iter().find(|p| p.contains(':')) {
        return Err(Failure::new(format!("its port {set} on VLAN {LAN} was set since its first boot")));
    }
    Ok(Bridge { name: name.to_string(), lan: section.clone(), ports })
}

/// Whether it is laid out as OpenWrt's switch build, at its first boot or close to it, read in the
/// signed-in session: its interface `lan` on a VLAN of a VLAN-aware bridge (a bridge device with
/// `bridge-vlan` sections on it), and every port those list a front port, `lanN`. A router build's
/// plain bridge `br-lan` with no bridge VLAN isn't; [`first_boot`] tells whether it is fresh.
async fn laid_out_as_a_switch(ubus: &mut Ubus, at: Ipv4Addr) -> Result<(), Failure> {
    let not = || Failure::new("it isn't laid out as its switch build: no VLAN-aware bridge of lanN ports");
    let lan = section(ubus, at, "network", INTERFACE).await?.ok_or_else(not)?;
    let (name, vlan) = text(&lan, "device").and_then(|d| d.rsplit_once('.')).ok_or_else(not)?;
    if vlan.parse::<u16>().is_err() {
        return Err(not());
    }
    let devices = sections(ubus, at, "network", "device").await?;
    if !devices.values().any(|d| text(d, "name") == Some(name) && text(d, "type") == Some("bridge")) {
        return Err(not());
    }
    let vlans = sections(ubus, at, "network", "bridge-vlan").await?;
    let ports: Vec<String> =
        vlans.values().filter(|v| text(v, "device") == Some(name)).flat_map(|v| list(v, "ports")).collect();
    let front = |port: &String| read::port_number(port.split(':').next().unwrap_or_default()).is_some();
    match !ports.is_empty() && ports.iter().all(front) {
        true => Ok(()),
        false => Err(not()),
    }
}

/// The `bridge-vlan` section of VLAN `vlan` on `bridge`: the LAN's as its first boot made it, each
/// other one the driver's own.
fn vlan_section(bridge: &Bridge, vlan: u16) -> String {
    if vlan == LAN { bridge.lan.clone() } else { format!("wrenway_vlan{vlan}") }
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
            let role = roles
                .iter()
                .find(|(n, _)| port_name(**n) == *port || (ports == ["eth0"] && **n == 1))
                .map(|(_, role)| *role);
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
        // Over HTTPS to the certificate pinned at the start of the adoption, as every call is.
        let mut other = Ubus::new(self.ubus.web.alongside());
        other
            .login(at, ROOT, password)
            .await
            .map(|acls| acls.is_some())
            .map_err(|e| e.failure("its ubus couldn't be reached"))
    }

    /// Sets root's password back to the empty one at `at`, in the adoption's session, and reads it
    /// back: whether it took.
    async fn reset_password(&mut self, at: Ipv4Addr) -> bool {
        let reset = self.ubus.call(at, "luci", "setPassword", json!({ "username": ROOT, "password": "" })).await;
        if reset.is_ok() && self.takes(at, "").await.unwrap_or(false) {
            self.password = None;
            tracing::info!("adoption: the root password of the OpenWrt at {at} was set back to the empty one");
            return true;
        }
        false
    }
}

#[async_trait::async_trait]
impl Session for OpenWrtSession {
    async fn inspect(
        &mut self,
        _context: &crate::adoption::Inspection,
    ) -> Result<Option<crate::readings::ItemReading>, Failure> {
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
        if bridge.is_ap() {
            self.factory = Some(router_settings(&mut self.ubus, at).await?);
        }
        self.bridge = Some(bridge);
        Ok(None)
    }

    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<(), Failure> {
        let bridge = self.bridge()?;
        let at = self.at;
        // The bridge filters VLANs from its first boot, and has the LAN's already.
        for vlan in bridge.is_ap().then_some(LAN).into_iter().chain(vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN))
        {
            let name = vlan_section(&bridge, vlan);
            if section(&mut self.ubus, at, "network", &name).await?.is_none() {
                self.ubus
                    .call(at, "uci", "add", json!({ "config": "network", "type": "bridge-vlan", "name": name }))
                    .await
                    .map_err(|e| e.failure(&format!("it refused VLAN {vlan}")))?;
            }
            self.stage(
                "network",
                &name,
                json!({ "device": bridge.name, "vlan": vlan.to_string() }),
                &format!("VLAN {vlan}"),
            )
            .await?;
            tracing::info!("adoption: VLAN {vlan} staged on the OpenWrt at {at}");
        }
        Ok(())
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<(), Failure> {
        let bridge = self.bridge()?;
        if let Some(port) = roles.keys().find(|p| !bridge.ports.contains(&bridge.port(**p))) {
            return Err(Failure::new(format!("its bridge has no port {}", port_name(*port))));
        }
        for vlan in std::iter::once(LAN).chain(vlans.iter().copied().filter(|v| *v != LAN)) {
            let (members, name, what) =
                (members(&bridge.ports, roles, vlan), vlan_section(&bridge, vlan), format!("VLAN {vlan}'s ports"));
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
        // Possibly set from the moment it is sent, answered or not: the undo sets it back.
        self.password = Some(password.to_string());
        self.ubus
            .call(at, "luci", "setPassword", json!({ "username": ROOT, "password": password }))
            .await
            .map_err(|e| e.failure("it refused the new root password"))?;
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
        if self.bridge()?.is_ap() {
            self.retire_router().await?;
        }
        let interface = format!("{}.{vlan}", self.bridge()?.name);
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
        let seconds = self.rollback.as_secs().max(1);
        // Everything staged at once, put back by itself unless the save confirms it. It may move before
        // it answers, so no answer counts as applied; an answer that refuses it doesn't.
        let sent = tokio::time::Instant::now();
        match self.ubus.call(at, "uci", "apply", json!({ "rollback": true, "timeout": seconds })).await {
            Ok(_) | Err(ubus::Error::NoAnswer(_)) => {}
            Err(e) => return Err(e.failure("it refused to apply its changes")),
        }
        self.applied = Some((vlan, sent + Duration::from_secs(seconds)));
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
        let Some((vlan, _)) = self.applied else { return Err(Failure::new("nothing was applied to save")) };
        let bridge = self.bridge()?.name;
        // Read back first, what it applied: once confirmed, nothing puts it back, so nothing may fail
        // after the confirm.
        let lan = section(&mut self.ubus, at, "network", INTERFACE).await?.unwrap_or(Value::Null);
        let too_late = || Failure::new("it had put its changes back already: the save came too late");
        if text(&lan, "device") == Some(&*format!("{bridge}.{LAN}")) {
            return Err(too_late());
        }
        if text(&lan, "device") != Some(&*format!("{bridge}.{vlan}")) || text(&lan, "proto") != Some("dhcp") {
            return Err(Failure::new("its applied management isn't on the Infrastructure VLAN"));
        }
        match self.ubus.call(at, "uci", "confirm", json!({})).await {
            Ok(_) => {}
            Err(ubus::Error::Status(5)) => return Err(too_late()),
            Err(e) => return Err(e.failure("it refused the save")),
        }
        self.applied = None;
        tracing::info!("adoption: the OpenWrt at {at} saved its changes");
        Ok(())
    }

    async fn undo(&mut self, at: Ipv4Addr) -> bool {
        let put_back = self.applied.map(|(_, by)| by);
        if put_back.is_some() {
            tracing::info!(
                "adoption: the OpenWrt at {} puts its applied changes back by itself within {} seconds",
                self.at,
                self.rollback.as_secs()
            );
        }
        if self.password.is_none() {
            return true;
        }
        // An empty password is not proof of rollback. On a router build
        // verify every affected config back at the original address before
        // removing the new password. Never leave a managed AP passwordless.
        if let Some(factory) = &self.factory {
            let until = put_back.unwrap_or_else(tokio::time::Instant::now) + self.timing.read_back * 3;
            while tokio::time::Instant::now() < until {
                let mut check = Ubus::new(self.ubus.web.alongside());
                if matches!(check.login(self.at, ROOT, self.password.as_deref().unwrap_or_default()).await, Ok(Some(_)))
                    && router_settings(&mut check, self.at).await.as_ref().ok() == Some(factory)
                {
                    self.ubus = check;
                    return self.reset_password(self.at).await;
                }
                tokio::time::sleep(self.timing.poll).await;
            }
            return false;
        }
        for at in [at, self.at] {
            if self.reset_password(at).await {
                return true;
            }
        }
        // Applied, it may answer at neither address until OpenWrt has put its changes back: then at
        // its first-boot address, once its network is up again there.
        if let Some(by) = put_back {
            let until = by + self.timing.read_back * 3;
            tracing::info!(
                "adoption: the root password of the OpenWrt is set back at {} once it has put its changes back",
                self.at
            );
            while tokio::time::Instant::now() < until {
                if tokio::time::Instant::now() >= by && self.reset_password(self.at).await {
                    return true;
                }
                tokio::time::sleep(self.timing.poll).await;
            }
        }
        tracing::warn!("adoption: the root password of the OpenWrt at {} couldn't be set back", self.at);
        false
    }

    fn pinned(&self) -> Option<String> {
        self.ubus.web.pinned()
    }

    /// It isn't restarted: what was applied it puts back by itself, and the root password was set
    /// back. One whose password couldn't be set back keeps it through a power cycle: only a factory
    /// reset brings back its first boot.
    fn way_back(&self, undone: bool) -> &'static str {
        if undone {
            "it goes back to its first-boot settings."
        } else {
            "factory reset it to bring back its first-boot settings."
        }
    }
}

#[cfg(test)]
mod tests;
