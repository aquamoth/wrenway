//! The OpenWrt adoption driver (#209): a switch that runs OpenWrt's switch build (the `realtek`
//! target), or a router build with disabled factory radios adopted as an access point (#215), at
//! its first boot, through its documented interfaces alone, UCI over ubus ([`ubus`]), over HTTPS
//! alone, signed in as `root` as LuCI is. No page is read.
//!
//! **Try again** (#258): its changes are staged, applied with a rollback and saved last, so a failed
//! adoption mostly leaves it at its first-boot settings again, and starts over. One whose root
//! password couldn't be set back is signed in to with that password, and each change is read back
//! from what it runs: what wasn't saved is staged again; one set up as the router set it is taken
//! as done, and one changed since is left as it is.

mod firmware;
mod guard;
pub mod hearing;
mod ports;
pub mod read;
pub mod speed;
pub mod table;
pub mod ubus;
pub mod wifi;

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddrV4},
    path::Path,
    time::Duration,
};

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wrenway_adoption::{
    AdoptionPlan, Counters, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverCheckReason, DriverManifest,
    DriverRead, FactoryProbe, Failure, FeatureSupport, FirmwareFile, FirmwareNews, FirmwareTrouble, Hearing,
    HouseholdWifi, Internet, Learned, MacAuthSupport, ModelPattern, ModelSpec, PortRole, PortsApplied, PortsPlan,
    PortsReading, PortsSupport, Reach, ReadAuth, Recognised, Resumed, Session, StepOutcome, StepSpec, Survey, Timing,
    Unread, Watch, WebPorts, WifiApplied, WifiCapabilities, http::Web,
};

use crate::ubus::Ubus;

/// OpenWrt discovery assigns the model from the first-boot layout.
pub const MODEL_SWITCH: &str = "OpenWrt";
pub const MODEL_ROUTER: &str = "OpenWrt router";
pub const MODEL_AP: &str = "OpenWrt access point";
/// Releases proven on real units in the lab.
pub const CONFIRMED_FIRMWARE: &[&str] = &["25.12.6"];
/// OpenWrt's first-boot address on the LAN untagged.
pub const FACTORY_ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 1);

/// The user every OpenWrt has, and LuCI signs in as.
pub const ROOT: &str = "root";
/// OpenWrt's first-boot root password is empty. Owned by this driver, never assumed by the core.
const FACTORY_PASSWORD: &str = "";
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
/// How long its package manager may take to answer (#214): rpcd answers a `file exec` within 30
/// seconds, done or not.
const MANAGER_WAIT: Duration = Duration::from_secs(45);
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

fn steps() -> Vec<StepSpec> {
    vec![
        StepSpec::inspect("inspect", "Check settings").reads_back(),
        StepSpec::configure("vlans", "Configure networks").reads_back().repeats(),
        StepSpec::configure("ports", "Configure ports").reads_back().repeats(),
        StepSpec::configure("password", "Set admin password").reads_back().sets_password(),
        StepSpec::configure("management", "Move to management network").reads_back(),
        StepSpec::commit("save", "Save settings").reads_back(),
    ]
}

impl OpenWrt {
    /// How long OpenWrt waits for the save: the 90 seconds the router waits to reach an adopted
    /// switch, with time to spare for the save.
    pub const ROLLBACK: Duration = Duration::from_secs(180);

    /// A client of the ubus `reach` reaches: over HTTPS alone, through its connector, to the
    /// identity key pinned for it, if one is.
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
            Err(ubus::Error::OtherPin) => Err(Unread::OtherPin),
            Err(e) => Err(Unread::NoAnswer(e.failure("its ubus couldn't be reached").0)),
        }
    }

    /// A session signed in with the password the router keeps for it.
    async fn keeping(&self, reach: &Reach, creds: &Credentials) -> Result<Ubus, Failure> {
        let password = creds.admin_password.as_deref().filter(|_| reach.pin.is_some());
        let password = password.ok_or_else(|| Failure::new("no root password is kept for it"))?;
        self.signed_in(reach, password).await.map_err(|unread| match unread {
            Unread::NoAnswer(why) => Failure::new(why),
            Unread::Password => Failure::refused("it refuses the password the router gave it"),
            Unread::OtherPin => Failure::new(wrenway_adoption::http::OTHER_PIN),
        })
    }

    /// What it is, and its packages: read once those being installed are in, as its package manager
    /// lists none meanwhile, and an image would leave them out.
    async fn board(&self, reach: &Reach, creds: &Credentials) -> Result<firmware::Board, Failure> {
        let changing = table::changing(self.key(reach.at));
        let _changing = changing.lock().await;
        let mut ubus = self.keeping(reach, creds).await?;
        firmware::board(&mut ubus, reach.at).await
    }

    /// What tells one OpenWrt from another to [`table::changing`]: its address, and the port its
    /// ubus answers on.
    fn key(&self, at: Ipv4Addr) -> SocketAddrV4 {
        SocketAddrV4::new(at, self.web.https)
    }

    /// Its forwarding table, read in `ubus`'s session at `reach` (#214), and whether its packages
    /// are missing.
    async fn table(&self, ubus: &mut Ubus, reach: &Reach, password: &str) -> (Option<Vec<Learned>>, bool) {
        match table::read(ubus, reach.at, self.key(reach.at), password).await {
            Ok(Some(learned)) => (Some(learned), false),
            Ok(None) => (None, true),
            Err(failure) => {
                tracing::info!("the OpenWrt at {}: its forwarding table couldn't be read: {failure}", reach.at);
                (None, false)
            }
        }
    }

    /// Installs `packages` at `reach` in the background ([`table::install`]), in a session of its
    /// own: the install outlasts any answer a read waits for.
    fn install(
        &self,
        reach: &Reach,
        password: &str,
        packages: Vec<(&'static str, &'static str)>,
    ) -> Option<JoinHandle<()>> {
        if packages.is_empty() {
            return None;
        }
        table::install(self.manager(reach), reach.at, self.key(reach.at), password.to_string(), packages)
    }

    /// A client of the ubus `reach` reaches that waits for its package manager.
    fn manager(&self, reach: &Reach) -> Ubus {
        let web = Web::https_only(self.web, MANAGER_WAIT).through(reach.connector.clone()).pinned_to(reach.pin.clone());
        Ubus::new(web)
    }

    /// Surveys an already-signed-in factory session for its firmware and first-boot layout.
    async fn survey_in(&self, ubus: &mut Ubus, at: Ipv4Addr) -> Survey {
        let board = ubus.call(at, "system", "board", json!({})).await.ok();
        let firmware = board.as_ref().and_then(firmware_of);
        let fresh =
            first_boot(ubus, at).await.map(|_| ()).map_err(|f| format!("It isn't at its first-boot settings: {f}."));
        Survey { firmware, deferred: false, fresh }
    }
}

#[async_trait::async_trait]
impl Driver for OpenWrt {
    fn manifest(&self) -> DriverManifest {
        // Access point entry comes first so exact `"OpenWrt access point"` wins over prefix `"OpenWrt"`.
        let mut ap = ModelSpec::confirmed(ModelPattern::exact(MODEL_AP), DeviceKind::AccessPoint, CONFIRMED_FIRMWARE);
        ap.mac_authentication = MacAuthSupport::Unknown;
        ap.steps = steps();
        ap.wifi = Some(WifiCapabilities {
            group_vlans: FeatureSupport::Supported,
            fast_handover: FeatureSupport::DependsOnDevice,
            restores_hand_edits: true,
            reads_clients: true,
            measures_coverage: true,
        });
        // Not the switch below: its chip forwards at the cable's speed, which its processor doesn't come near.
        ap.speed_test = true;

        let mut router = ap.clone();
        router.pattern = ModelPattern::exact(MODEL_ROUTER);
        router.ports = PortsSupport::Follows;
        router.mac_authentication = MacAuthSupport::Unsupported;

        let mut switch =
            ModelSpec::confirmed(ModelPattern::prefix(MODEL_SWITCH), DeviceKind::Switch, CONFIRMED_FIRMWARE);
        switch.mac_authentication = MacAuthSupport::Unsupported;
        switch.steps = steps();
        switch.ports = PortsSupport::Follows;

        DriverManifest {
            admin_user: Some(ROOT.into()),
            factory_probes: vec![FactoryProbe { address: FACTORY_ADDRESS, port: self.web.https }],
            requires_pin: true,
            ..DriverManifest::new("openwrt", vec![ap, router, switch])
        }
    }

    async fn read(&self, reach: &Reach, creds: &Credentials) -> DriverRead {
        if !creds.trusted {
            return DriverRead::no_answer("not trusted yet");
        }
        let (password, own) = match (creds.at_factory, creds.admin_password.as_deref()) {
            (false, Some(password)) => (password, true),
            _ => (FACTORY_PASSWORD, false),
        };
        let mut ubus = match self.signed_in(reach, password).await {
            Ok(ubus) => ubus,
            Err(Unread::Password) => {
                let why = if own {
                    "It refuses the password the router gave it.".into()
                } else {
                    "It isn't at its first-boot settings: root has a password.".into()
                };
                return DriverRead { reading: None, survey: None, auth: ReadAuth::Refused(why) };
            }
            Err(Unread::OtherPin) => return DriverRead { reading: None, survey: None, auth: ReadAuth::OtherPin },
            Err(Unread::NoAnswer(why)) => return DriverRead::no_answer(why),
        };
        let (table, reader_missing) = if own { self.table(&mut ubus, reach, password).await } else { (None, false) };
        let reading = match read::read(&mut ubus, reach.at, table).await {
            Ok(mut reading) => {
                if own && reading.ports.len() > 1 {
                    reading.guard = guard::read(&mut ubus, reach.at).await;
                }
                Some(reading)
            }
            Err(failure) => {
                tracing::debug!("OpenWrt at {} signed in, but wiring read failed: {failure}", reach.at);
                None
            }
        };
        if own {
            // What it lacks, installed in the background (#214).
            let mut packages = if reader_missing { table::READER.to_vec() } else { Vec::new() };
            // Where its guard would run (more than one port) but reads as unavailable.
            let unguarded = reading
                .as_ref()
                .is_some_and(|r| r.ports.len() > 1 && r.guard == wrenway_adoption::reading::Guard::Unavailable);
            if unguarded && guard::wants_module(&mut ubus, reach.at).await {
                packages.push(guard::MODULE);
            }
            let _in_the_background = self.install(reach, password, packages);
        }
        let survey = if !own { Some(self.survey_in(&mut ubus, reach.at).await) } else { None };
        DriverRead { reading, survey, auth: if own { ReadAuth::Own } else { ReadAuth::Factory } }
    }

    async fn check(&self, reach: &Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        let fail = |reason, why: String| Err(DriverCheckFailure { reason, why });
        let Some(password) = creds.admin_password.as_deref() else {
            return fail(DriverCheckReason::NoAnswer, "The router can't sign in to it: adopt it first.".into());
        };
        if reach.pin.is_none() {
            return fail(
                DriverCheckReason::Pin,
                "No identity key is kept for it: factory reset it, and adopt it again.".into(),
            );
        }
        match self.signed_in(reach, password).await {
            Ok(_) => Ok(()),
            Err(Unread::OtherPin) => fail(
                DriverCheckReason::Pin,
                "It shows a different identity key than the device that was adopted: replaced or reset?".into(),
            ),
            Err(Unread::Password) => fail(
                DriverCheckReason::Password,
                "It refuses the password the router gave it: factory reset it, and adopt it again.".into(),
            ),
            Err(Unread::NoAnswer(_)) => fail(DriverCheckReason::NoAnswer, format!("Nothing answers at {}.", reach.at)),
        }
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
            adopted: false,
        })
    }

    async fn recognise(&self, reach: &Reach) -> Result<Recognised, String> {
        let at = reach.at;
        let mut ubus = self.ubus(reach);
        match ubus.call(at, "session", "access", json!({})).await {
            Ok(_) | Err(ubus::Error::AccessDenied | ubus::Error::Refused(..) | ubus::Error::Status(_)) => {}
            Err(ubus::Error::NoAnswer(_) | ubus::Error::OtherPin) => {
                return Err("no ubus answers there".into());
            }
        }
        match ubus.login(at, ROOT, FACTORY_PASSWORD).await {
            Ok(Some(_)) => {}
            Ok(None) => return Err("it is OpenWrt, but root has a password".into()),
            Err(e) => return Err(e.failure("it is OpenWrt, but root couldn't sign in").0),
        }
        let board = ubus.call(at, "system", "board", json!({})).await.ok();
        if board.as_ref().and_then(firmware_of).is_none() {
            return Err("it doesn't tell OpenWrt's release".into());
        }
        let (kind, model) = match laid_out_as_a_switch(&mut ubus, at).await {
            Ok(()) => (DeviceKind::Switch, MODEL_SWITCH),
            Err(f) => {
                let bridge = first_boot(&mut ubus, at).await.map_err(|_| format!("it is OpenWrt, but {f}"))?;
                if !bridge.is_ap() {
                    return Err(format!("it is OpenWrt, but {f}"));
                }
                (DeviceKind::AccessPoint, if bridge.extend_section.is_some() { MODEL_ROUTER } else { MODEL_AP })
            }
        };
        let pin = ubus.web.pinned().ok_or_else(|| "it showed no identity key".to_string())?;
        Ok(Recognised {
            model: model.into(),
            kind,
            pin: Some(pin),
            name_prefix: (model == MODEL_ROUTER).then(|| "Router".into()),
        })
    }

    async fn configure_wifi(
        &self,
        reach: &Reach,
        password: &str,
        house: &HouseholdWifi,
    ) -> Result<Option<WifiApplied>, Failure> {
        if reach.pin.is_none() || password.is_empty() {
            return Err(Failure::new("no pinned access point"));
        }
        let mut ubus = match self.signed_in(reach, password).await {
            Ok(client) => client,
            Err(Unread::NoAnswer(_)) => return Ok(None),
            Err(Unread::Password) => return Err(Failure::refused("it refuses the password the router gave it")),
            Err(Unread::OtherPin) => return Err(Failure::new("couldn't verify the access point")),
        };
        wifi::reconcile(&mut ubus, reach.at, house).await.map(Some)
    }

    async fn configure_ports(
        &self,
        reach: &Reach,
        creds: &Credentials,
        plan: &PortsPlan,
    ) -> Result<Option<PortsApplied>, Failure> {
        ports::configure(self, reach, creds, plan).await
    }

    async fn firmware_news(
        &self,
        reach: &Reach,
        creds: &Credentials,
        _model: &str,
        running: Option<&str>,
        internet: &dyn Internet,
    ) -> Result<FirmwareNews, FirmwareTrouble> {
        let Some(running) = running else { return Ok(FirmwareNews::default()) };
        let board = self.board(reach, creds).await.map_err(FirmwareTrouble::Device)?;
        let mut newer = firmware::newer(running, &board, internet).await?;
        // One that can't list its packages gets what does, once there is something to have.
        if board.packages.is_none()
            && newer.as_ref().is_some_and(|newer| !newer.is_empty())
            && let Some(password) = creds.admin_password.as_deref()
            && let Some(installing) = self.install(reach, password, vec![firmware::LISTER])
        {
            let _ = installing.await;
            // The package has rpcd start afresh.
            for _ in 0..10 {
                tokio::time::sleep(self.timing.poll).await;
                if let Ok(lists) = self.board(reach, creds).await
                    && lists.packages.is_some()
                {
                    newer = firmware::newer(running, &lists, internet).await?;
                    break;
                }
            }
        }
        Ok(FirmwareNews { running: Some(running.into()), newer })
    }

    async fn firmware_file(
        &self,
        reach: &Reach,
        creds: &Credentials,
        _model: &str,
        version: &str,
        internet: &dyn Internet,
    ) -> Result<FirmwareFile, FirmwareTrouble> {
        let board = self.board(reach, creds).await.map_err(FirmwareTrouble::Device)?;
        firmware::file(version, &board, self.timing.poll * 20, internet).await
    }

    /// Held off while its settings are applied or its packages installed, and holding them off.
    async fn install_firmware(&self, reach: &Reach, creds: &Credentials, file: &Path) -> Result<(), Failure> {
        let changing = table::changing(self.key(reach.at));
        let _changing = changing.lock().await;
        let mut ubus = self.keeping(reach, creds).await?;
        firmware::install(&mut ubus, reach.at, file).await
    }

    fn reads_ports(&self) -> bool {
        true
    }

    /// Signed in with the password the router gave it alone: none before it is adopted.
    async fn read_ports(&self, reach: &Reach, creds: &Credentials) -> Option<PortsReading> {
        let password = creds.admin_password.as_deref().filter(|_| creds.trusted && !creds.at_factory)?;
        let mut ubus = self.signed_in(reach, password).await.ok()?;
        read::read_ports(&mut ubus, reach.at).await.ok()
    }

    async fn serve_speed_test(&self, reach: &Reach, password: &str) -> Result<u16, Failure> {
        speed::serve(self, reach, password).await
    }

    async fn hearing(&self, reach: &Reach, password: &str) -> Result<Box<dyn Hearing>, Failure> {
        Ok(Box::new(hearing::Asking::start(self, reach, password).await?))
    }

    async fn watch(&self, reach: &Reach, creds: &Credentials) -> Result<Option<Box<dyn Watch>>, Unread> {
        let password = match (creds.at_factory, creds.admin_password.as_deref()) {
            (false, Some(password)) => password,
            _ => FACTORY_PASSWORD,
        };
        Ok(Some(Box::new(Watching { ubus: self.signed_in(reach, password).await?, at: reach.at })))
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
impl Watch for Watching {
    async fn counters(&mut self) -> Result<Counters, Failure> {
        read::read_counters(&mut self.ubus, self.at).await
    }
}

/// Its firmware as `system board` tells it: `25.12.6 (r33311-981c978eff)`, its version first;
/// `None` for one that isn't OpenWrt.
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
    /// Bridge section to extend when retiring a separate factory WAN.
    extend_section: Option<String>,
}

impl Bridge {
    fn is_ap(&self) -> bool {
        self.name == "br-lan" && self.lan == "wrenway_native"
    }
}

/// Keep printed LAN numbers. A separate socket follows the last LAN number.
fn number(ports: &[String], name: &str) -> Option<u32> {
    match name {
        "eth0" => Some(1),
        "wan" | "eth1" => ports.iter().filter_map(|p| read::port_number(p)).max().unwrap_or(1).checked_add(1),
        _ => read::port_number(name),
    }
}

async fn ap_ports(ubus: &mut Ubus, at: Ipv4Addr) -> Result<Option<(String, Vec<String>)>, Failure> {
    let devices = sections(ubus, at, "network", "device").await?;
    Ok(devices
        .iter()
        .find(|(_, d)| text(d, "name") == Some("br-lan") && text(d, "type") == Some("bridge"))
        .map(|(id, d)| (id.clone(), list(d, "ports"))))
}

async fn factory_socket(ubus: &mut Ubus, at: Ipv4Addr, ports: &[String]) -> Result<Option<String>, Failure> {
    let mut socket = None;
    for interface in ["wan", "wan6"] {
        let Some(section) = section(ubus, at, "network", interface).await? else { continue };
        let device = text(&section, "device").unwrap_or_default();
        if device == "@wan" && socket.is_some() {
            continue;
        }
        let unknown = || Failure::new("its separate network port couldn't be identified");
        let port = number(ports, device).filter(|n| *n > 0).ok_or_else(unknown)?;
        if device == "eth0"
            || ports.iter().any(|p| number(ports, p) == Some(port))
            || socket.as_deref().is_some_and(|s| s != device)
        {
            return Err(unknown());
        }
        socket = Some(device.to_owned());
    }
    Ok(socket)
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
    /// Its bridge, once `inspect` read it.
    bridge: Option<Bridge>,
    factory: Option<Vec<Value>>,
    /// Its new root password, from the moment it was sent: it may have taken it even when no
    /// answer came back.
    password: Option<String>,
    /// Once its changes were applied, waiting for the save: the Infrastructure VLAN, and when
    /// OpenWrt puts them back unless they are saved.
    applied: Option<(u16, tokio::time::Instant)>,
    /// Try again found it set up as the router set it, saved: nothing is left to apply.
    adopted: bool,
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

/// Stages `values` in the section `name` of `config`, and reads it back staged: refused in words
/// (`what`) where it doesn't show.
async fn stage(
    ubus: &mut Ubus,
    at: Ipv4Addr,
    config: &str,
    name: &str,
    values: Value,
    what: &str,
) -> Result<(), Failure> {
    ubus.call(at, "uci", "set", json!({ "config": config, "section": name, "values": values }))
        .await
        .map_err(|e| e.failure(&format!("it refused {what}")))?;
    let staged = section(ubus, at, config, name).await?.unwrap_or(Value::Null);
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

/// Whether it is at its first-boot settings, read in the signed-in session.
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
        let (id, mut ports) = ap_ports(ubus, at).await?.ok_or_else(not_a_switch)?;
        if ports.is_empty()
            || (ports != ["eth0"] && ports.iter().any(|p| read::port_number(p).is_none()))
            || !sections(ubus, at, "network", "bridge-vlan").await?.is_empty()
        {
            return Err(not_a_switch());
        }
        let extend_section = factory_socket(ubus, at, &ports).await?.map(|socket| {
            ports.push(socket);
            id
        });
        return Ok(Bridge { name: device.into(), lan: "wrenway_native".into(), ports, extend_section });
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
    let ports = list(lan_vlan, "ports");
    if ports.is_empty() {
        return Err(Failure::new(format!("its bridge {name} has no ports")));
    }
    if let Some(set) = ports.iter().find(|p| p.contains(':')) {
        return Err(Failure::new(format!("its port {set} on VLAN {LAN} was set since its first boot")));
    }
    Ok(Bridge { extend_section: None, name: name.to_string(), lan: section.clone(), ports })
}

/// Whether it is laid out as OpenWrt's switch build, at its first boot or close to it.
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

/// Its bridge, once it is set up as `plan` sets it, saved: its management by DHCP on the
/// Infrastructure VLAN of a bridge. Its ports are those its bridge VLANs list, and those `plan`
/// turns off.
async fn adopted(ubus: &mut Ubus, at: Ipv4Addr, plan: &AdoptionPlan) -> Result<Bridge, Failure> {
    let other = || Failure::new("it is neither at its first-boot settings nor set up as the router set it");
    let lan = section(ubus, at, "network", INTERFACE).await?.ok_or_else(other)?;
    let (name, vlan) = text(&lan, "device").and_then(|d| d.rsplit_once('.')).ok_or_else(other)?;
    if vlan != plan.infrastructure_vlan.to_string() || text(&lan, "proto") != Some("dhcp") {
        return Err(other());
    }
    let devices = sections(ubus, at, "network", "device").await?;
    let device = devices
        .values()
        .find(|d| text(d, "name") == Some(name) && text(d, "type") == Some("bridge"))
        .ok_or_else(other)?;
    if name == "br-lan" {
        return Ok(Bridge {
            extend_section: None,
            name: name.into(),
            lan: "wrenway_native".into(),
            ports: list(device, "ports"),
        });
    }
    let vlans = sections(ubus, at, "network", "bridge-vlan").await?;
    let on = |v: &Value| text(v, "device") == Some(name);
    let (lan, _) = vlans.iter().find(|(_, v)| on(v) && text(v, "vlan") == Some("1")).ok_or_else(other)?;
    let mut ports: Vec<String> = vlans
        .values()
        .filter(|v| on(v))
        .flat_map(|v| list(v, "ports"))
        .map(|p| p.split(':').next().unwrap_or_default().to_string())
        .chain(plan.port_roles.iter().filter(|(_, r)| **r == PortRole::Disabled).map(|(p, _)| port_name(*p)))
        .collect();
    ports.sort_by_key(|p| read::port_number(p));
    ports.dedup();
    Ok(Bridge { extend_section: None, name: name.into(), lan: lan.clone(), ports })
}

/// The `bridge-vlan` section of VLAN `vlan` on `bridge`.
fn vlan_section(bridge: &Bridge, vlan: u16) -> String {
    if vlan == LAN { bridge.lan.clone() } else { format!("wrenway_vlan{vlan}") }
}

/// The members of VLAN `vlan` on the bridge's `ports`, each as `bridge-vlan` lists it.
pub fn members(ports: &[String], roles: &BTreeMap<u32, PortRole>, vlan: u16) -> Vec<String> {
    ports
        .iter()
        .filter_map(|port| {
            let role = number(ports, port).and_then(|n| roles.get(&n)).copied();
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
    async fn sign_in(&mut self, at: Ipv4Addr) -> Result<Value, Failure> {
        let password = self.password.clone().unwrap_or_else(|| FACTORY_PASSWORD.into());
        match self.ubus.login(at, ROOT, &password).await {
            Ok(Some(acls)) => Ok(acls),
            Ok(None) if self.password.is_some() => Err(Failure::new("its ubus refused its new root password")),
            Ok(None) => {
                Err(Failure::new("its ubus refused root without a password: it isn't at its first-boot settings"))
            }
            Err(e) => Err(e.failure("its ubus couldn't be reached")),
        }
    }

    fn bridge(&self) -> Result<Bridge, Failure> {
        self.bridge.clone().ok_or_else(|| Failure::new("it wasn't inspected first"))
    }

    async fn stage(&mut self, config: &str, name: &str, values: Value, what: &str) -> Result<(), Failure> {
        stage(&mut self.ubus, self.at, config, name, values, what).await
    }

    async fn takes(&self, at: Ipv4Addr, password: &str) -> Result<bool, Failure> {
        let mut other = Ubus::new(self.ubus.web.alongside());
        other
            .login(at, ROOT, password)
            .await
            .map(|acls| acls.is_some())
            .map_err(|e| e.failure("its ubus couldn't be reached"))
    }

    async fn reset_password(&mut self, at: Ipv4Addr) -> bool {
        let reset =
            self.ubus.call(at, "luci", "setPassword", json!({ "username": ROOT, "password": FACTORY_PASSWORD })).await;
        if reset.is_ok() && self.takes(at, FACTORY_PASSWORD).await.unwrap_or(false) {
            self.password = None;
            tracing::info!("adoption: the root password of the OpenWrt at {at} was set back to its first-boot setting");
            return true;
        }
        false
    }

    async fn inspect(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        if plan.port_roles.is_empty() {
            return Err(Failure::new("its ports' roles aren't known yet: its way up to the router isn't known"));
        }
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
        Ok(StepOutcome::default())
    }

    /// Try again: at its first-boot root password it was set back, and starts over; else signed in
    /// to with the root password the failed adoption set.
    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        let at = self.at;
        // Without a root password it takes any: the first-boot one is asked first.
        if self.takes(at, FACTORY_PASSWORD).await? {
            return Ok(Resumed::Reset);
        }
        if !self.takes(at, &plan.admin_password).await? {
            return Err(Failure::new("its ubus refused both the root password the router set and its first-boot one"));
        }
        self.password = Some(plan.admin_password.clone());
        Ok(Resumed::AsLeft { password: true })
    }

    /// Whether step `step` reads back as done, from what it runs, as Try again asks.
    async fn done(&mut self, step: &str, plan: &AdoptionPlan) -> Result<bool, Failure> {
        let at = self.at;
        let changed = || Failure::new("its networks were changed since the router set them up");
        match step {
            "inspect" => {
                self.sign_in(at).await?;
                if first_boot(&mut self.ubus, at).await.is_ok() {
                    return Ok(false);
                }
                self.bridge = Some(adopted(&mut self.ubus, at, plan).await?);
                self.adopted = true;
                Ok(true)
            }
            "vlans" | "ports" => {
                let bridge = self.bridge()?;
                // As each step sets them: `vlans` the LAN on an access point alone, `ports` the LAN's too.
                let lan = (step == "ports" || bridge.is_ap()).then_some(LAN);
                let others = plan.vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN);
                for vlan in lan.into_iter().chain(others) {
                    let held = section(&mut self.ubus, at, "network", &vlan_section(&bridge, vlan)).await?;
                    let shows = held.as_ref().is_some_and(|held| {
                        let mut wanted = members(&bridge.ports, &plan.port_roles, vlan);
                        let mut ports = list(held, "ports");
                        wanted.sort();
                        ports.sort();
                        text(held, "device") == Some(&*bridge.name)
                            && text(held, "vlan") == Some(&*vlan.to_string())
                            && (step == "vlans" || ports == wanted)
                    });
                    match (shows, self.adopted) {
                        (true, _) => {}
                        (false, true) => return Err(changed()),
                        (false, false) => return Ok(false),
                    }
                }
                Ok(true)
            }
            "password" => Ok(self.password.is_some()),
            "management" => Ok(self.adopted),
            "save" => Ok(self.adopted && self.applied.is_none()),
            other => Err(Failure::new(format!("its step {other} can't be read back"))),
        }
    }

    async fn vlans(&mut self, vlans: &[(u16, String)]) -> Result<StepOutcome, Failure> {
        let bridge = self.bridge()?;
        let at = self.at;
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
        Ok(StepOutcome::default())
    }

    async fn ports(&mut self, roles: &BTreeMap<u32, PortRole>, vlans: &[u16]) -> Result<StepOutcome, Failure> {
        let bridge = self.bridge()?;
        if let Some(port) =
            roles.keys().find(|p| !bridge.ports.iter().any(|name| number(&bridge.ports, name) == Some(**p)))
        {
            return Err(Failure::new(format!("its bridge has no port {}", port_name(*port))));
        }
        for vlan in std::iter::once(LAN).chain(vlans.iter().copied().filter(|v| *v != LAN)) {
            let (members, name, what) =
                (members(&bridge.ports, roles, vlan), vlan_section(&bridge, vlan), format!("VLAN {vlan}'s ports"));
            if members.is_empty() {
                let at = self.at;
                self.ubus
                    .call(at, "uci", "delete", json!({ "config": "network", "section": name, "options": ["ports"] }))
                    .await
                    .or_else(|e| match e {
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
        Ok(StepOutcome::default())
    }

    async fn admin_password(&mut self, password: &str) -> Result<StepOutcome, Failure> {
        let at = self.at;
        self.password = Some(password.to_string());
        self.ubus
            .call(at, "luci", "setPassword", json!({ "username": ROOT, "password": password }))
            .await
            .map_err(|e| e.failure("it refused the new root password"))?;
        if !self.takes(at, password).await? || self.takes(at, FACTORY_PASSWORD).await? {
            return Err(Failure::new("it didn't take the new root password"));
        }
        tracing::info!("adoption: the root password of the OpenWrt at {at} was set");
        Ok(StepOutcome { reading: None, password_set: true, password_persists: false })
    }

    async fn management(&mut self, vlan: u16) -> Result<StepOutcome, Failure> {
        let at = self.at;
        let bridge = self.bridge()?;
        if bridge.is_ap() {
            self.retire_router().await?;
            if let Some(id) = bridge.extend_section {
                self.stage("network", &id, json!({"ports":bridge.ports}), "its bridge ports").await?;
            }
        }
        let interface = format!("{}.{vlan}", bridge.name);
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
                ubus::Error::Status(4) => Ok(Value::Null),
                e => Err(e.failure("it refused to drop its fixed address")),
            })?;
        let seconds = self.rollback.as_secs().max(1);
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
        Ok(StepOutcome::default())
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        let Some((vlan, _)) = self.applied else { return Err(Failure::new("nothing was applied to save")) };
        let bridge = self.bridge()?.name;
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
        Ok(StepOutcome::default())
    }
}

#[async_trait::async_trait]
impl Session for OpenWrtSession {
    async fn run_step(&mut self, step_id: &str, plan: &AdoptionPlan, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        let vlan_ids: Vec<u16> = plan.vlans.iter().map(|(v, _)| *v).collect();
        match step_id {
            "inspect" => self.inspect(plan).await,
            "vlans" => self.vlans(&plan.vlans).await,
            "ports" => self.ports(&plan.port_roles, &vlan_ids).await,
            "password" => self.admin_password(&plan.admin_password).await,
            "management" => self.management(plan.infrastructure_vlan).await,
            "save" => self.save(at).await,
            other => Err(Failure::new(format!("unknown adoption step {other:?}"))),
        }
    }

    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        OpenWrtSession::resume(self, plan).await
    }

    async fn done(&mut self, step_id: &str, plan: &AdoptionPlan, _at: Ipv4Addr) -> Result<bool, Failure> {
        OpenWrtSession::done(self, step_id, plan).await
    }

    async fn answers(&mut self, at: Ipv4Addr, _plan: &AdoptionPlan) -> bool {
        self.ubus.call(at, "uci", "changes", json!({})).await.is_ok()
    }

    async fn undo(&mut self, at: Ipv4Addr) -> bool {
        let put_back = self.applied.map(|(_, by)| by);
        if self.adopted && put_back.is_none() {
            // Saved as the router set it: there is nothing to put back.
            return false;
        }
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

    fn way_back(&self, undone: bool) -> &'static str {
        if undone {
            "it goes back to its first-boot settings."
        } else {
            "try again, or factory reset it to start over."
        }
    }
}

#[cfg(test)]
mod tests;
