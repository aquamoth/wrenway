//! An OpenWrt switch at its first-boot settings, as OpenWrt 25.12 behaves in the virtual lab (#209):
//! its ubus over HTTP or HTTPS at `/ubus`, as rpcd serves it through uhttpd.
//!
//! - **Sign-in** (`session login`): root with no password, which then takes any; once a password is
//!   set (`luci setPassword`), that one alone. An unknown user is refused with status 6.
//! - **UCI**: `get` (a section, or a config's sections of a type), `set` (no empty list, as
//!   OpenWrt), `add`, `delete`, `changes`, `apply` and `confirm`, each change staged in the session
//!   that made it. `apply` with rollback
//!   applies them, and puts them all back unless `confirm` comes within its timeout, as OpenWrt does.
//! - **The board** (`system board`): OpenWrt 25.12.6.
//!
//! Its first boot is a four-port switch's, as OpenWrt's switch build (the `realtek` target) makes it:
//! the VLAN-aware bridge `switch`, `lan1` to `lan4` untagged on its one bridge VLAN, VLAN 1
//! (`lan_vlan`), the LAN on that VLAN (`switch.1`) at 192.168.1.1/24, and no DHCP server. It
//! records what was done to it ([`OpenWrt::log`]) and can be told to fail at a step ([`Fault`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
};

/// The release its board tells.
pub const VERSION: &str = "25.12.6";
pub const REVISION: &str = "r33311-981c978eff";

/// A step it can be told to fail at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    /// Its root session may not call `uci apply`, as a LuCI without it.
    NoApply,
    /// It refuses every new `bridge-vlan` section (status 6).
    Vlans,
    /// It takes a VLAN's ports but stages nothing.
    Ports,
    /// It takes the new root password but keeps the old one.
    Password,
    /// It takes the new root password, but the answer is lost: the connection closes without one.
    PasswordUnanswered,
    /// Once it applied its changes it answers nothing until it has put them back, as a switch whose
    /// management moved where the router doesn't reach it.
    Unreached,
    /// Its `confirm` finds nothing to confirm (status 5).
    Save,
}

/// A UCI section: its type, whether it is anonymous, its options.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    kind: String,
    anonymous: bool,
    options: Map<String, Value>,
}

/// Its UCI configs: each config's sections, by name, in order.
type Configs = BTreeMap<String, Vec<(String, Section)>>;

struct Inner {
    /// What it runs.
    running: Configs,
    /// Its root password; `None` as at its first boot.
    password: Option<String>,
    /// Each session's staged configs and changes, by its token.
    sessions: BTreeMap<String, (Configs, Vec<Value>)>,
    /// What it runs before the apply waiting for its confirm, and which apply that is.
    pending: Option<(Configs, u64)>,
    applies: u64,
    faults: BTreeSet<Fault>,
    log: Vec<String>,
    tokens: u64,
}

/// A fake OpenWrt. A clone is the same device.
#[derive(Clone)]
pub struct OpenWrt {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for OpenWrt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenWrt").finish_non_exhaustive()
    }
}

fn section(kind: &str, options: Value) -> Section {
    Section { kind: kind.into(), anonymous: false, options: options.as_object().cloned().unwrap_or_default() }
}

impl OpenWrt {
    /// One at its first boot.
    pub fn first_boot() -> OpenWrt {
        // As `config_generate` writes it from a board that names its bridge, as the switch build's do.
        let network = vec![
            (
                "loopback".to_string(),
                section("interface", json!({ "device": "lo", "proto": "static", "ipaddr": "127.0.0.1/8" })),
            ),
            ("globals".to_string(), section("globals", json!({ "dhcp_default_duid": "auto", "ula_prefix": "auto" }))),
            (
                "switch".to_string(),
                section("device", json!({ "name": "switch", "type": "bridge", "macaddr": "02:00:00:00:00:31" })),
            ),
            (
                "lan_vlan".to_string(),
                section("bridge-vlan", json!({ "device": "switch", "vlan": "1", "ports": "lan1 lan2 lan3 lan4" })),
            ),
            (
                "cfg050f15".to_string(),
                Section {
                    anonymous: true,
                    ..section("device", json!({ "name": "switch.1", "macaddr": "02:00:00:00:00:31" }))
                },
            ),
            (
                "lan".to_string(),
                section(
                    "interface",
                    json!({ "device": "switch.1", "proto": "static", "ipaddr": "192.168.1.1/24", "ip6assign": "60" }),
                ),
            ),
        ];
        OpenWrt {
            inner: Arc::new(Mutex::new(Inner {
                running: Configs::from([("network".into(), network)]),
                password: None,
                sessions: BTreeMap::new(),
                pending: None,
                applies: 0,
                faults: BTreeSet::new(),
                log: Vec::new(),
                tokens: 0,
            })),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn fail_at(&self, fault: Fault) {
        self.inner().faults.insert(fault);
    }

    /// What was done to it, in order: each call that changes something, and each sign-in.
    pub fn log(&self) -> Vec<String> {
        self.inner().log.clone()
    }

    /// Its root password: `None` as at its first boot.
    pub fn password(&self) -> Option<String> {
        self.inner().password.clone()
    }

    /// Option `option` of section `name` of `config`, as it runs.
    pub fn running(&self, config: &str, name: &str, option: &str) -> Option<Value> {
        let inner = self.inner();
        let sections = inner.running.get(config)?;
        sections.iter().find(|(n, _)| n == name).and_then(|(_, s)| s.options.get(option).cloned())
    }

    /// Whether it runs a section `name` in `config`.
    pub fn runs(&self, config: &str, name: &str) -> bool {
        self.inner().running.get(config).is_some_and(|s| s.iter().any(|(n, _)| n == name))
    }

    /// Sets `option` of `section` in `config` as it runs, as a hand would have since its first boot.
    pub fn set_running(&self, config: &str, section: &str, option: &str, value: Value) {
        let mut inner = self.inner();
        if let Some((_, found)) =
            inner.running.get_mut(config).and_then(|s| s.iter_mut().find(|(name, _)| name == section))
        {
            found.options.insert(option.into(), value);
        }
    }

    /// Lays its network out as OpenWrt's router builds' first boot does, not its switch build's: the
    /// ports in a bridge `br-lan` with no bridge VLAN, the LAN on it. What a switch's adoption refuses.
    pub fn lay_out_as_a_router(&self) {
        let bridge = Section {
            anonymous: true,
            ..section(
                "device",
                json!({ "name": "br-lan", "type": "bridge", "ports": ["lan1", "lan2", "lan3", "lan4"] }),
            )
        };
        let lan = section("interface", json!({ "device": "br-lan", "proto": "static", "ipaddr": "192.168.1.1/24" }));
        let network = vec![("cfg030f15".to_string(), bridge), ("lan".to_string(), lan)];
        self.inner().running.insert("network".into(), network);
    }

    /// Whether an apply waits for its confirm.
    pub fn pending(&self) -> bool {
        self.inner().pending.is_some()
    }

    /// Serves its ubus over HTTP on `listener`.
    pub async fn serve_http(self, listener: TcpListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let me = self.clone();
            tokio::spawn(async move { me.connection(stream).await });
        }
    }

    /// Serves its ubus over HTTPS on `listener`, with a certificate self-signed at its first start,
    /// as its switch build's uhttpd does (`luci-ssl`).
    pub async fn serve_https(self, listener: TcpListener) {
        let acceptor = tokio_rustls::TlsAcceptor::from(crate::gs1900::web::self_signed("OpenWrt"));
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let (me, acceptor) = (self.clone(), acceptor.clone());
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    me.connection(stream).await;
                }
            });
        }
    }

    async fn connection(&self, mut stream: impl AsyncRead + AsyncWrite + Unpin) {
        let Some(body) = read_body(&mut stream).await else { return };
        let unreached = {
            let inner = self.inner();
            inner.faults.contains(&Fault::Unreached) && inner.pending.is_some()
        };
        if unreached {
            return;
        }
        let answer = match serde_json::from_str::<Value>(&body) {
            Ok(request) => self.answer(&request),
            Err(_) => json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } }),
        };
        if answer.get("lost").is_some() {
            return;
        }
        let body = answer.to_string();
        let head = format!(
            "HTTP/1.0 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(body.as_bytes()).await;
        let _ = stream.shutdown().await;
    }

    fn answer(&self, request: &Value) -> Value {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let params = request.get("params").and_then(Value::as_array).cloned().unwrap_or_default();
        let [session, object, method, args] = params.as_slice() else {
            return json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "Invalid params" } });
        };
        let (session, object, method) = (
            session.as_str().unwrap_or_default(),
            object.as_str().unwrap_or_default(),
            method.as_str().unwrap_or_default(),
        );
        let result = self.call(session, object, method, args);
        match result {
            Called::Result(status, data) => {
                let mut result = vec![json!(status)];
                result.extend(data);
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            Called::Denied => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32002, "message": "Access denied" } })
            }
            // Not sent: the connection closes without an answer.
            Called::Lost => json!({ "lost": true }),
        }
    }

    fn call(&self, session: &str, object: &str, method: &str, args: &Value) -> Called {
        let mut inner = self.inner();
        let arg = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        if (object, method) == ("session", "login") {
            let (user, password) = (arg("username"), arg("password"));
            let takes = user == "root" && inner.password.as_ref().is_none_or(|p| *p == password);
            inner.log.push(format!("login {}", if takes { "taken" } else { "refused" }));
            if !takes {
                return Called::Result(6, None);
            }
            inner.tokens += 1;
            let token = format!("{:032x}", inner.tokens);
            let mut uci = vec!["get", "set", "add", "delete", "changes", "confirm"];
            if !inner.faults.contains(&Fault::NoApply) {
                uci.push("apply");
            }
            let acls = json!({
                "ubus": {
                    "uci": uci,
                    "luci": ["setPassword"],
                    "system": ["board", "reboot"],
                    "session": ["access", "login"],
                },
                "uci": { "network": ["read", "write"] },
            });
            let running = inner.running.clone();
            inner.sessions.insert(token.clone(), (running, Vec::new()));
            return Called::Result(0, Some(json!({ "ubus_rpc_session": token, "timeout": 300, "acls": acls })));
        }
        if !inner.sessions.contains_key(session) {
            return Called::Denied;
        }
        match (object, method) {
            ("system", "board") => Called::Result(
                0,
                Some(json!({
                    "hostname": "OpenWrt",
                    "model": "Example 4-port switch",
                    "board_name": "example,switch-4",
                    "release": {
                        "distribution": "OpenWrt",
                        "version": VERSION,
                        "revision": REVISION,
                        "target": "realtek/rtl838x",
                        "description": format!("OpenWrt {VERSION} {REVISION}"),
                    },
                })),
            ),
            ("luci", "setPassword") => {
                inner.log.push("setPassword".into());
                if arg("username") != "root" {
                    return Called::Result(4, None);
                }
                if !inner.faults.contains(&Fault::Password) {
                    inner.password = Some(arg("password"));
                }
                if inner.faults.contains(&Fault::PasswordUnanswered) && !arg("password").is_empty() {
                    return Called::Lost;
                }
                Called::Result(0, Some(json!({ "result": true })))
            }
            ("uci", method) => inner.uci(session, method, args),
            _ => Called::Denied,
        }
    }

    /// Done with its changes: puts back what apply `which` changed, unless it was confirmed.
    fn roll_back(&self, which: u64) {
        let mut inner = self.inner();
        if let Some((before, apply)) = inner.pending.take() {
            if apply == which {
                inner.running = before;
                // Each session read what was applied; now it reads what runs again.
                let running = inner.running.clone();
                for (staged, changes) in inner.sessions.values_mut() {
                    *staged = running.clone();
                    changes.clear();
                }
                inner.log.push("rolled back".into());
            } else {
                inner.pending = Some((before, apply));
            }
        }
    }
}

enum Called {
    Result(u64, Option<Value>),
    Denied,
    /// It did what was asked, but its answer is lost.
    Lost,
}

impl Inner {
    fn uci(&mut self, session: &str, method: &str, args: &Value) -> Called {
        let arg = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        let (config, name) = (arg("config"), arg("section"));
        let faults = self.faults.clone();
        let Some((staged, changes)) = self.sessions.get_mut(session) else { return Called::Denied };
        let found = |staged: &Configs, name: &str| -> Option<(String, Section)> {
            let sections = staged.get(&config)?;
            match name.strip_prefix('@').and_then(|r| r.split_once('[')) {
                Some((kind, index)) => {
                    let index: usize = index.trim_end_matches(']').parse().ok()?;
                    sections.iter().filter(|(_, s)| s.kind == kind).nth(index).cloned()
                }
                None => sections.iter().find(|(n, _)| n == name).cloned(),
            }
        };
        let shown = |name: &str, s: &Section| {
            let mut values = s.options.clone();
            values.insert(".anonymous".into(), json!(s.anonymous));
            values.insert(".type".into(), json!(s.kind));
            values.insert(".name".into(), json!(name));
            Value::Object(values)
        };
        match method {
            "get" => {
                if !name.is_empty() {
                    return match found(staged, &name) {
                        Some((n, s)) => Called::Result(0, Some(json!({ "values": shown(&n, &s) }))),
                        None => Called::Result(4, None),
                    };
                }
                let kind = arg("type");
                let all: Map<String, Value> = staged
                    .get(&config)
                    .into_iter()
                    .flatten()
                    .filter(|(_, s)| kind.is_empty() || s.kind == kind)
                    .map(|(n, s)| (n.clone(), shown(n, s)))
                    .collect();
                if all.is_empty() && !staged.contains_key(&config) {
                    return Called::Result(4, None);
                }
                if all.is_empty() {
                    return Called::Result(5, None);
                }
                Called::Result(0, Some(json!({ "values": all })))
            }
            "add" => {
                let kind = arg("type");
                if kind == "bridge-vlan" && faults.contains(&Fault::Vlans) {
                    return Called::Result(6, None);
                }
                let mut new = section(&kind, args.get("values").cloned().unwrap_or(json!({})));
                let name = match arg("name") {
                    n if n.is_empty() => {
                        new.anonymous = true;
                        format!("cfg{:06x}", changes.len() + 1)
                    }
                    n => n,
                };
                if found(staged, &name).is_some() {
                    return Called::Result(2, None);
                }
                staged.entry(config.clone()).or_default().push((name.clone(), new));
                changes.push(json!(["add", config, name, kind]));
                self.log.push(format!("uci add {config} {kind} {name}"));
                Called::Result(0, Some(json!({ "section": name })))
            }
            "set" => {
                let Some((real, _)) = found(staged, &name) else { return Called::Result(4, None) };
                let values = args.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
                // As OpenWrt's: an empty list is an invalid argument.
                if values.values().any(|v| v.as_array().is_some_and(Vec::is_empty)) {
                    return Called::Result(2, None);
                }
                if faults.contains(&Fault::Ports) && values.contains_key("ports") {
                    return Called::Result(0, None);
                }
                if let Some((_, s)) = staged.get_mut(&config).and_then(|all| all.iter_mut().find(|(n, _)| *n == real)) {
                    for (option, value) in &values {
                        s.options.insert(option.clone(), value.clone());
                        changes.push(json!(["set", config, real, option, value]));
                    }
                }
                let options: Vec<&String> = values.keys().collect();
                self.log.push(format!("uci set {config} {real} {options:?}"));
                Called::Result(0, None)
            }
            "delete" => {
                let Some((real, _)) = found(staged, &name) else { return Called::Result(4, None) };
                let options: Vec<String> = args
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|o| o.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let all = staged.entry(config.clone()).or_default();
                if options.is_empty() {
                    all.retain(|(n, _)| *n != real);
                } else if let Some((_, s)) = all.iter_mut().find(|(n, _)| *n == real) {
                    // As OpenWrt's: none of them there is not found.
                    if !options.iter().any(|o| s.options.contains_key(o)) {
                        return Called::Result(4, None);
                    }
                    for option in &options {
                        s.options.remove(option);
                    }
                }
                changes.push(json!(["remove", config, real]));
                self.log.push(format!("uci delete {config} {real} {options:?}"));
                Called::Result(0, None)
            }
            "changes" => {
                let mut by_config: Map<String, Value> = Map::new();
                for change in changes.iter() {
                    let config = change.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
                    let entry = by_config.entry(config).or_insert_with(|| json!([]));
                    if let Some(list) = entry.as_array_mut() {
                        list.push(change.clone());
                    }
                }
                Called::Result(0, Some(json!({ "changes": by_config })))
            }
            "apply" => {
                if faults.contains(&Fault::NoApply) {
                    return Called::Denied;
                }
                if changes.is_empty() {
                    return Called::Result(5, None);
                }
                if self.pending.is_some() {
                    return Called::Result(6, None);
                }
                let before = std::mem::replace(&mut self.running, staged.clone());
                changes.clear();
                self.applies += 1;
                let timeout = args.get("timeout").and_then(Value::as_u64).unwrap_or(30);
                let rollback = args.get("rollback").and_then(Value::as_bool).unwrap_or(false);
                self.log.push(format!("uci apply rollback {rollback}"));
                if rollback {
                    self.pending = Some((before, self.applies));
                    return Called::Result(0, Some(json!({ "rollback_in": timeout, "apply": self.applies })));
                }
                Called::Result(0, None)
            }
            "confirm" => {
                self.log.push("uci confirm".into());
                if faults.contains(&Fault::Save) || self.pending.take().is_none() {
                    return Called::Result(5, None);
                }
                Called::Result(0, None)
            }
            _ => Called::Denied,
        }
    }
}

impl OpenWrt {
    /// Arms the rollback of the apply waiting for its confirm, if any: it puts its changes back once
    /// `after` has passed unless it was confirmed by then. The fake doesn't keep time on its own: a
    /// test arms it as its apply was made, or rolls back at once with [`OpenWrt::time_out`].
    pub fn arm_rollback(&self, after: Duration) {
        let Some(which) = self.inner().pending.as_ref().map(|(_, apply)| *apply) else { return };
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            me.roll_back(which);
        });
    }

    /// Its rollback's time ran out: the apply waiting for its confirm is put back.
    pub fn time_out(&self) {
        let which = self.inner().pending.as_ref().map(|(_, apply)| *apply);
        if let Some(which) = which {
            self.roll_back(which);
        }
    }
}

/// The body of the one HTTP request on `stream`.
async fn read_body(stream: &mut (impl AsyncRead + Unpin)) -> Option<String> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if bytes.len() > 65_536 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).to_ascii_lowercase();
    let length: usize =
        head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    while bytes.len() < head_end + length {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    Some(String::from_utf8_lossy(&bytes[head_end..]).into_owned())
}
