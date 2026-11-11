//! PROTOTYPE. Just enough of the core to drive a HAL through its hooks:
//!
//! - the store of revisions, with a pending revision and its confirm window (the timer lives here);
//! - turning the running revision into each area's whole desired state, and pushing only the
//!   areas that changed;
//! - the base implementation of schedules (evaluated in a real time zone), which steps aside when
//!   the HAL takes the feature over;
//! - the handshake: refusing a HAL too old for a required interface;
//! - supervision: after a HAL crash, reconnect and re-apply every area, keeping the confirm window;
//! - a core-side plugin (Tailscale) that needs a namespaced interface from some HAL plugin.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use futures::StreamExt;
use jiff::{Timestamp, ToSpan, Zoned, civil::Weekday, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tailscale_bundle::{CORE_PLUGIN, TAILSCALE1, TailscaleState};
use wrenway_hal::*;
use wrenway_hal_varlink::Link;

// ---------------------------------------------------------------------------------------------
// What people set: the content of a revision.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub vlan: u16,
    pub subnet: String,
    pub may_reach: Vec<String>,
    pub management: bool,
    pub filtering: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesiredState {
    pub groups: Vec<Group>,
    pub schedules: Vec<Schedule>,
    /// "Internet off" set by a person, with an optional end.
    pub internet_off: Vec<InternetOff>,
    /// The Tailscale bundle's spec. `None` until someone first switches it on.
    pub tailscale: Option<TailscaleState>,
}

impl DesiredState {
    /// What Activate creates: revision 1.
    pub fn activated() -> Self {
        let g = |name: &str, vlan, subnet: &str, reach: &[&str], management| Group {
            name: name.into(),
            vlan,
            subnet: subnet.into(),
            may_reach: reach.iter().map(|s| s.to_string()).collect(),
            management,
            filtering: false,
        };
        DesiredState {
            groups: vec![
                g("trusted", 10, "192.0.2.0/26", &["tablets"], true),
                g("tablets", 20, "192.0.2.64/26", &[], false),
                g("visitors", 30, "192.0.2.128/26", &[], false),
                g("untrusted", 99, "192.0.2.192/26", &[], false),
            ],
            schedules: vec![],
            internet_off: vec![],
            tailscale: None,
        }
    }
    pub fn group_mut(&mut self, name: &str) -> Result<&mut Group, String> {
        self.groups.iter_mut().find(|g| g.name == name).ok_or(format!("no access group {name}"))
    }
}

// ---------------------------------------------------------------------------------------------
// Revisions.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RevStatus {
    Confirmed,
    /// Risky: reverts at `deadline` unless confirmed.
    Pending { deadline: Timestamp },
    Reverted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Revision {
    pub id: u64,
    pub at: Timestamp,
    pub who: String,
    pub summary: String,
    pub status: RevStatus,
    pub state: DesiredState,
}

/// The store. Kept in memory and written to a scratch file so a restarted core finds it.
#[derive(Debug, Serialize, Deserialize)]
pub struct Store {
    pub revisions: Vec<Revision>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Store {
    /// Load the store, or Activate a new one. A revision still pending means the core stopped
    /// during its confirm window: it is reverted, and the core boots from the last confirmed one.
    pub fn open(path: Option<PathBuf>, now: Timestamp) -> Self {
        let loaded = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Store>(&b).ok());
        let mut s = match loaded {
            Some(mut s) => {
                s.path = path;
                s
            }
            None => {
                let mut s = Store { revisions: vec![], path };
                s.revisions.push(Revision {
                    id: 1,
                    at: now,
                    who: "owner (setup)".into(),
                    summary: "Activate".into(),
                    status: RevStatus::Confirmed,
                    state: DesiredState::activated(),
                });
                println!("core: new store; revision #1 (Activate)");
                s
            }
        };
        if let Some(p) = s.pending().map(|r| r.id) {
            s.revert(p, now, "the core stopped during its confirm window");
            println!(
                "core: boot: revision #{p} was still pending when the core stopped, so it is reverted; booting from #{}",
                s.last_confirmed().id
            );
        }
        s.save();
        s
    }
    pub fn save(&self) {
        if let Some(p) = &self.path {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, serde_json::to_vec_pretty(self).unwrap());
        }
    }
    pub fn last_confirmed(&self) -> &Revision {
        self.revisions.iter().rev().find(|r| r.status == RevStatus::Confirmed).expect("revision 1")
    }
    pub fn pending(&self) -> Option<&Revision> {
        self.revisions.iter().find(|r| matches!(r.status, RevStatus::Pending { .. }))
    }
    /// The running state: the pending revision if there is one, else the last confirmed.
    pub fn running(&self) -> &Revision {
        self.pending().unwrap_or_else(|| self.last_confirmed())
    }
    fn next_id(&self) -> u64 {
        self.revisions.last().map_or(1, |r| r.id + 1)
    }
    /// Mark `id` reverted, and record the revert as a revision of its own.
    fn revert(&mut self, id: u64, now: Timestamp, why: &str) {
        if let Some(r) = self.revisions.iter_mut().find(|r| r.id == id) {
            r.status = RevStatus::Reverted;
        }
        let back = self.last_confirmed().clone();
        let next = self.next_id();
        self.revisions.push(Revision {
            id: next,
            at: now,
            who: "core".into(),
            summary: format!("revert #{id} to #{} ({why})", back.id),
            status: RevStatus::Confirmed,
            state: back.state,
        });
        self.save();
    }
}

// ---------------------------------------------------------------------------------------------
// From a revision to each area's desired state.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Areas {
    pub networks: NetworksState,
    pub firewall: FirewallState,
    pub internet_off: InternetOffState,
    pub counters: CountersState,
    pub dns: DnsState,
    pub dhcp: DhcpState,
    /// `Some` only when the HAL takes schedules over.
    pub schedules: Option<SchedulesState>,
    pub tailscale: Option<TailscaleState>,
}

/// What the core last pushed to each area. Cleared on (re)connect, so everything is re-applied.
#[derive(Debug, Default)]
struct Pushed {
    networks: Option<NetworksState>,
    firewall: Option<FirewallState>,
    internet_off: Option<InternetOffState>,
    counters: Option<CountersState>,
    dns: Option<DnsState>,
    dhcp: Option<DhcpState>,
    schedules: Option<SchedulesState>,
    tailscale: Option<TailscaleState>,
}

pub fn areas(d: &DesiredState, now: Timestamp, tz: &TimeZone, tz_name: &str, hal_schedules: bool) -> Areas {
    let names = d.groups.iter().map(|g| g.name.clone());
    let mut off: Vec<InternetOff> = d
        .internet_off
        .iter()
        .filter(|e| e.until.is_none_or(|u| u > now))
        .cloned()
        .collect();
    if !hal_schedules {
        // The base implementation: "internet off for group G until T" while a block runs.
        let zoned = now.to_zoned(tz.clone());
        for s in &d.schedules {
            if let Some(until) = running_until(s, &zoned) {
                for g in &s.groups {
                    off.push(InternetOff { group: g.clone(), until: Some(until), why: format!("schedule {}", s.name) });
                }
            }
        }
    }
    Areas {
        networks: NetworksState {
            networks: d.groups.iter().map(|g| Network { group: g.name.clone(), vlan: g.vlan, subnet: g.subnet.clone() }).collect(),
        },
        firewall: FirewallState {
            groups: d
                .groups
                .iter()
                .map(|g| GroupRules { group: g.name.clone(), may_reach: g.may_reach.clone(), management: g.management })
                .collect(),
        },
        internet_off: InternetOffState { entries: off },
        counters: CountersState { groups: names.collect() },
        dns: DnsState {
            groups: d
                .groups
                .iter()
                .map(|g| DnsPolicy { group: g.name.clone(), filtering: g.filtering, log_lookups: g.name == "untrusted" })
                .collect(),
        },
        dhcp: DhcpState {
            pools: d.groups.iter().map(|g| DhcpPool { group: g.name.clone(), subnet: g.subnet.clone() }).collect(),
        },
        schedules: hal_schedules
            .then(|| SchedulesState { time_zone: tz_name.into(), schedules: d.schedules.clone() }),
        tailscale: d.tailscale.clone(),
    }
}

pub fn day_name(w: Weekday) -> &'static str {
    match w {
        Weekday::Monday => "mon",
        Weekday::Tuesday => "tue",
        Weekday::Wednesday => "wed",
        Weekday::Thursday => "thu",
        Weekday::Friday => "fri",
        Weekday::Saturday => "sat",
        Weekday::Sunday => "sun",
    }
}
fn hm(s: &str) -> Option<(i8, i8)> {
    let (h, m) = s.split_once(':')?;
    Some((h.parse().ok()?, m.parse().ok()?))
}

/// If a block of `s` is running at `now` (in the schedule's time zone), when does it end?
/// A block starts on one of its days; an end before its start runs past midnight. Wall-clock
/// times go through the time zone, so a block across a DST change ends at the right instant.
pub fn running_until(s: &Schedule, now: &Zoned) -> Option<Timestamp> {
    if !s.active {
        return None;
    }
    let tz = now.time_zone().clone();
    for b in &s.blocks {
        let ((sh, sm), (eh, em)) = (hm(&b.start)?, hm(&b.end)?);
        for back in [0, 1] {
            let day = now.date().checked_sub(back.days()).ok()?;
            if !b.days.iter().any(|d| d == day_name(day.weekday())) {
                continue;
            }
            let end_day = if (eh, em) <= (sh, sm) { day.tomorrow().ok()? } else { day };
            let start = day.at(sh, sm, 0, 0).to_zoned(tz.clone()).ok()?.timestamp();
            let end = end_day.at(eh, em, 0, 0).to_zoned(tz.clone()).ok()?.timestamp();
            if start <= now.timestamp() && now.timestamp() < end {
                return Some(end);
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// The handshake.
// ---------------------------------------------------------------------------------------------

/// One interface the core needs, by base name, with the majors it can speak (best first).
#[derive(Debug, Clone)]
pub struct Requirement {
    pub base: String,
    pub majors: Vec<u32>,
}

/// This core needs every primitive at major 1. `WRENWAY_PRETEND_NEWER_CORE=org.wrenway.hal.Firewall2`
/// pretends it is a later release that needs `Firewall2` instead.
pub fn requirements() -> Vec<Requirement> {
    let pretend = std::env::var("WRENWAY_PRETEND_NEWER_CORE").ok();
    iface::PRIMITIVES
        .iter()
        .map(|i| {
            let (base, major) = split_major(i);
            let mut r = Requirement { base: base.into(), majors: vec![major] };
            if let Some(p) = &pretend {
                let (pb, pm) = split_major(p);
                if pb == base {
                    r.majors = vec![pm];
                }
            }
            r
        })
        .collect()
}
fn split_major(name: &str) -> (&str, u32) {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (base, name[base.len()..].parse().unwrap_or(0))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Refused {
    /// The HAL is too old (or too new) for this core.
    MissingInterface { hal: String, needed: String, offered: Vec<String> },
    /// A core plugin needs an interface no HAL plugin serves.
    NoPluginProvider { plugin: String, needed: String },
    /// Two sockets serve the same interface; there is exactly one HAL per appliance.
    DuplicateProvider { interface: String, sockets: Vec<PathBuf> },
}
impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::MissingInterface { hal, needed, offered } => write!(
                f,
                "HAL {hal} lacks required hook interface {needed} (it offers: {})",
                offered.join(", ")
            ),
            Refused::NoPluginProvider { plugin, needed } => {
                write!(f, "plugin {plugin} needs {needed}, and no HAL plugin in the HAL socket directory serves it")
            }
            Refused::DuplicateProvider { interface, sockets } => {
                write!(f, "{interface} is served by more than one socket: {sockets:?}")
            }
        }
    }
}

pub fn negotiate(info: &HalInfo, reqs: &[Requirement]) -> Result<(), Refused> {
    for r in reqs {
        let ok = r.majors.iter().any(|m| info.interfaces.contains(&format!("{}{m}", r.base)));
        if !ok {
            return Err(Refused::MissingInterface {
                hal: info.product.clone(),
                needed: format!("{}{}", r.base, r.majors.last().unwrap()),
                offered: info.interfaces.clone(),
            });
        }
    }
    Ok(())
}

/// Read `GetInfo` from every socket in the HAL directory except the HAL's own.
pub async fn discover_plugins(dir: &Path) -> Result<BTreeMap<String, PathBuf>, Refused> {
    let mut found: BTreeMap<String, PathBuf> = BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return Ok(found) };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "sock") || p.file_name().is_some_and(|n| n == "hal.sock") {
            continue;
        }
        let Ok(Ok(info)) = tokio::time::timeout(Duration::from_secs(1), Link::new(&p).get_info()).await else {
            continue;
        };
        for i in info.interfaces {
            if let Some(other) = found.insert(i.clone(), p.clone()) {
                return Err(Refused::DuplicateProvider { interface: i, sockets: vec![other, p] });
            }
        }
    }
    Ok(found)
}

// ---------------------------------------------------------------------------------------------
// The core.
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
pub enum CoreError {
    Refused(Refused),
    Hook(HookError),
    PendingExists(u64),
    NothingPending,
    NoSuchRevision(u64),
    Invalid(String),
}
impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CoreError::Refused(r) => write!(f, "REFUSED: {r}"),
            CoreError::Hook(e) => write!(f, "{e}"),
            CoreError::PendingExists(id) => {
                write!(f, "revision #{id} is waiting for confirm; confirm it or let it revert first")
            }
            CoreError::NothingPending => write!(f, "nothing is waiting for confirm"),
            CoreError::NoSuchRevision(id) => write!(f, "no revision #{id}"),
            CoreError::Invalid(m) => write!(f, "{m}"),
        }
    }
}
impl From<HookError> for CoreError {
    fn from(e: HookError) -> Self {
        CoreError::Hook(e)
    }
}
impl From<Refused> for CoreError {
    fn from(e: Refused) -> Self {
        CoreError::Refused(e)
    }
}

pub struct Config {
    pub tz_name: String,
    pub confirm_window: Duration,
    pub store_path: Option<PathBuf>,
    pub hal_dir: PathBuf,
    pub requirements: Vec<Requirement>,
}

struct St {
    store: Store,
    pushed: Pushed,
    hal: Option<HalInfo>,
    plugins: BTreeMap<String, Arc<Link>>,
}

pub struct Core {
    hal: Arc<dyn Hal>,
    cfg: Config,
    tz: TimeZone,
    st: tokio::sync::Mutex<St>,
}

impl Core {
    pub fn new(hal: Arc<dyn Hal>, cfg: Config) -> Self {
        let tz = TimeZone::get(&cfg.tz_name).expect("a time zone from the system database");
        let store = Store::open(cfg.store_path.clone(), Timestamp::now());
        let st = St { store, pushed: Pushed::default(), hal: None, plugins: BTreeMap::new() };
        Core { hal, cfg, tz, st: tokio::sync::Mutex::new(st) }
    }
    pub fn hal(&self) -> &Arc<dyn Hal> {
        &self.hal
    }

    /// Handshake, check versions, find HAL plugins, then push every area from the running
    /// revision. Used at boot and after every reconnect. A pending revision stays pending: its
    /// deadline is in the store, and the timer is the core's.
    pub async fn connect(&self) -> Result<HalInfo, CoreError> {
        let info = self.hal.handshake().await?;
        negotiate(&info, &self.cfg.requirements)?;
        let mut st = self.st.lock().await;
        st.hal = Some(info.clone());
        st.pushed = Pushed::default();
        st.plugins = discover_plugins(&self.cfg.hal_dir)
            .await?
            .into_iter()
            .map(|(i, p)| (i, Arc::new(Link::new(p))))
            .collect();
        self.converge(&mut st, Timestamp::now()).await?;
        Ok(info)
    }

    /// Push every area whose desired state differs from what was last pushed.
    async fn converge(&self, st: &mut St, now: Timestamp) -> Result<(), CoreError> {
        let takes = self.hal.schedules().is_some();
        let a = areas(&st.store.running().state, now, &self.tz, &self.cfg.tz_name, takes);
        macro_rules! push {
            ($field:ident, $name:literal, $hook:expr) => {
                if st.pushed.$field.as_ref() != Some(&a.$field) {
                    let r = $hook.apply(a.$field.clone()).await;
                    report($name, &r);
                    r?;
                    st.pushed.$field = Some(a.$field.clone());
                }
            };
        }
        push!(networks, "Networks1", self.hal.networks());
        push!(firewall, "Firewall1", self.hal.firewall());
        push!(internet_off, "InternetOff1", self.hal.internet_off());
        push!(counters, "Counters1", self.hal.counters());
        push!(dns, "Dns1", self.hal.dns());
        push!(dhcp, "Dhcp1", self.hal.dhcp());
        if let (Some(hook), Some(s)) = (self.hal.schedules(), &a.schedules) {
            if st.pushed.schedules.as_ref() != Some(s) {
                let r = hook.apply(s.clone()).await;
                report("Schedules1 (feature hook)", &r);
                r?;
                st.pushed.schedules = Some(s.clone());
            }
        }
        if let Some(t) = &a.tailscale {
            if st.pushed.tailscale.as_ref() != Some(t) {
                match st.plugins.get(TAILSCALE1) {
                    None => println!("core: tailscale is on in the revision, but no HAL plugin serves {TAILSCALE1}"),
                    Some(link) => {
                        let r = link
                            .call(&format!("{TAILSCALE1}.Apply"), json!({ "desired": t }))
                            .await
                            .map(|v| Applied { summary: v["summary"].as_str().unwrap_or_default().into() });
                        report("plugin Tailscale1", &r);
                        r?;
                        st.pushed.tailscale = Some(t.clone());
                    }
                }
            }
        }
        Ok(())
    }

    /// Apply a change. A risky one becomes the pending revision, with a confirm window.
    pub async fn apply(
        &self,
        who: &str,
        summary: &str,
        risky: bool,
        edit: impl FnOnce(&mut DesiredState) -> Result<(), String>,
    ) -> Result<u64, CoreError> {
        let now = Timestamp::now();
        let mut st = self.st.lock().await;
        if let Some(p) = st.store.pending() {
            return Err(CoreError::PendingExists(p.id));
        }
        let mut state = st.store.running().state.clone();
        edit(&mut state).map_err(CoreError::Invalid)?;
        if state.tailscale.as_ref().is_some_and(|t| t.enabled) {
            self.check_plugin(&mut st).await?;
        }
        let id = st.store.next_id();
        let status = if risky {
            RevStatus::Pending { deadline: now + self.cfg.confirm_window }
        } else {
            RevStatus::Confirmed
        };
        st.store.revisions.push(Revision { id, at: now, who: who.into(), summary: summary.into(), status, state });
        st.store.save();
        println!(
            "core: revision #{id} \"{summary}\" {}",
            if risky {
                format!("is PENDING: confirm within {} s or it reverts", self.cfg.confirm_window.as_secs())
            } else {
                "is confirmed".into()
            }
        );
        if let Err(e) = self.converge(&mut st, now).await {
            println!("core: could not converge now ({e}); will re-apply when the HAL is back");
        }
        Ok(id)
    }

    async fn check_plugin(&self, st: &mut St) -> Result<(), CoreError> {
        st.plugins = discover_plugins(&self.cfg.hal_dir)
            .await?
            .into_iter()
            .map(|(i, p)| (i, Arc::new(Link::new(p))))
            .collect();
        for need in CORE_PLUGIN.needs {
            if !st.plugins.contains_key(*need) {
                return Err(Refused::NoPluginProvider { plugin: CORE_PLUGIN.name.into(), needed: need.to_string() }.into());
            }
        }
        Ok(())
    }

    pub async fn confirm(&self) -> Result<u64, CoreError> {
        let mut st = self.st.lock().await;
        let id = st.store.pending().ok_or(CoreError::NothingPending)?.id;
        st.store.revisions.iter_mut().find(|r| r.id == id).unwrap().status = RevStatus::Confirmed;
        st.store.save();
        println!("core: revision #{id} confirmed");
        Ok(id)
    }

    pub async fn rollback(&self, who: &str, to: u64) -> Result<u64, CoreError> {
        let target = {
            let st = self.st.lock().await;
            st.store.revisions.iter().find(|r| r.id == to).ok_or(CoreError::NoSuchRevision(to))?.state.clone()
        };
        self.apply(who, &format!("roll back to #{to}"), true, |s| {
            *s = target;
            Ok(())
        })
        .await
    }

    /// Called every second: run out the confirm window, and re-evaluate schedules.
    pub async fn tick_at(&self, now: Timestamp) {
        let mut st = self.st.lock().await;
        if let Some((id, RevStatus::Pending { deadline })) = st.store.pending().map(|r| (r.id, r.status.clone())) {
            if now >= deadline {
                st.store.revert(id, now, "nobody confirmed in time");
                println!("⇢ event to web UI: confirm window ran out; revision #{id} reverted");
            }
        }
        if st.hal.is_some() {
            let _ = self.converge(&mut st, now).await;
        }
    }

    pub async fn status(&self) -> String {
        let st = self.st.lock().await;
        let now = Timestamp::now();
        let run = st.store.running();
        let mut o = String::new();
        let pending = match &run.status {
            RevStatus::Pending { deadline } => {
                format!("PENDING, {} s left to confirm", (deadline.as_second() - now.as_second()).max(0))
            }
            _ => "confirmed".into(),
        };
        o += &format!("running revision : #{} \"{}\" ({pending})\n", run.id, run.summary);
        o += &format!("last confirmed   : #{}\n", st.store.last_confirmed().id);
        match &st.hal {
            Some(h) => {
                o += &format!("HAL              : {} — {}\n", h.product, h.interfaces.join(", "));
                o += &format!(
                    "schedules        : enforced by {}\n",
                    if self.hal.schedules().is_some() { "the HAL (feature hook Schedules1)" } else { "the core (base implementation)" }
                );
            }
            None => o += "HAL              : not connected\n",
        }
        o += &format!("HAL plugins      : {}\n", st.plugins.keys().cloned().collect::<Vec<_>>().join(", "));
        for g in &run.state.groups {
            o += &format!(
                "  group {:<9} vlan {:<3} {:<15} reaches [{}]{}\n",
                g.name,
                g.vlan,
                g.subnet,
                g.may_reach.join(","),
                if g.management { ", management access" } else { "" }
            );
        }
        let zoned = now.to_zoned(self.tz.clone());
        for s in &run.state.schedules {
            let r = running_until(s, &zoned)
                .map(|t| format!("block running until {}", t.to_zoned(self.tz.clone()).strftime("%H:%M %Z")))
                .unwrap_or("no block running".into());
            o += &format!("  schedule {:?} on [{}]: {r}\n", s.name, s.groups.join(","));
        }
        for e in &run.state.internet_off {
            o += &format!("  internet off for {} until {:?} ({})\n", e.group, e.until, e.why);
        }
        if let Some(t) = &run.state.tailscale {
            o += &format!("  tailscale: {}\n", if t.enabled { "on" } else { "off" });
        }
        o
    }

    pub async fn history(&self) -> String {
        let st = self.st.lock().await;
        st.store
            .revisions
            .iter()
            .map(|r| format!("#{:<3} {:<10} {:<14} {}\n", r.id, status_word(&r.status), r.who, r.summary))
            .collect()
    }

    pub async fn plugin_status(&self) -> Result<serde_json::Value, CoreError> {
        let link = {
            let mut st = self.st.lock().await;
            self.check_plugin(&mut st).await?;
            st.plugins[TAILSCALE1].clone()
        };
        Ok(link.call(&format!("{TAILSCALE1}.Status"), json!({})).await?)
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.tz
    }

    /// Supervision: relay the observation stream; when it ends the HAL has gone away, so
    /// reconnect and re-apply every area. Never returns.
    pub async fn supervise(self: Arc<Self>) {
        loop {
            let mut obs = self.hal.observe().observe();
            while let Some(o) = obs.next().await {
                relay_observation(&o);
            }
            println!("core: lost the HAL (observation stream ended); reconnecting. The confirm window keeps running.");
            let mut said = String::new();
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                match self.connect().await {
                    Ok(info) => {
                        println!("core: reconnected to {}; every area re-applied from the running revision", info.product);
                        break;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if msg != said {
                            println!("core: still no usable HAL: {msg}");
                            said = msg;
                        }
                    }
                }
            }
        }
    }
}

fn status_word(s: &RevStatus) -> &'static str {
    match s {
        RevStatus::Confirmed => "confirmed",
        RevStatus::Pending { .. } => "PENDING",
        RevStatus::Reverted => "reverted",
    }
}

fn report(name: &str, r: &HookResult<Applied>) {
    match r {
        Ok(a) => println!("core → HAL {name}.Apply: {}", a.summary),
        Err(e) => println!("core → HAL {name}.Apply FAILED: {e}"),
    }
}

/// What the web server would forward on the WebSocket.
pub fn relay_observation(o: &Observation) {
    let mut s = format!("⇢ event to web UI: {:?}", o.kind);
    if let Some(p) = &o.port {
        s += &format!(" port={p}");
    }
    if let Some(m) = &o.mac {
        s += &format!(" mac={m}");
    }
    if let Some(d) = &o.detail {
        s += &format!(" ({d})");
    }
    if o.kind == ObservationKind::NewMac {
        s += " → a new device in Untrusted";
    }
    println!("{s}");
}
