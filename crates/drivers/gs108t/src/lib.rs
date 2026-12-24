//! Netgear GS108T v1. The login page is public, everything else (including the software
//! version and forwarding table) waits for Adopt. There is no separate save or rollback.
//!
//! **Managed on the LAN** (#257): its management stays untagged, as it comes. Firmware 3.0.4.7
//! sends and answers on the LAN untagged and on every VLAN of its ports, whatever its management
//! VLAN (0, 1 or the Infrastructure VLAN, before a restart and after), so moving it there changes
//! nothing on the wire. Its admin sign-in is kept by the password the router sets. One found at
//! its fallback address has no lease and asks for none again by itself: its own Device Reboot form
//! restarts it, every change kept, and it asks for one as it starts.
//!
//! **Try again** (#258) signs in with the password the failed adoption set, or the factory one where
//! it was never set, and starts over only on a switch back at its factory settings. Every change reads
//! back from the same pages it was made on: its VLANs, their members, its password (it signs in with
//! it), its SNMP station and its address (off its fallback). Its VLANs half made stop the retry:
//! changing the VLAN mode again would replace them, VLAN 1 with them.

mod pages;

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use wrenway_adoption::{
    AdoptionPlan, BURST, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverManifest, DriverRead, FactoryProbe,
    Failure, FirmwareNews, FirmwareTrouble, Internet, MacAuthSupport, ManagedOn, ModelPattern, ModelSpec, PortRole,
    PortsApplied, PortsPlan, PortsReading, PortsSupport, Reach, ReadAuth, Recognised, Resumed, Session, StepOutcome,
    StepSpec, Survey, Timing, WebPorts, firmware_token,
    http::{self, Web},
    snmp,
};
use wrenway_snmp::PUBLIC;

/// Only the first generation speaks this web protocol. Later revisions are different switches.
pub const MODEL: &str = "GS108T v1";
/// Firmware versions proven on a real GS108T v1 unit.
pub const CONFIRMED_FIRMWARE: &[&str] = &["3.0.4.7"];
/// The DHCP fallback address a factory GS108T v1 falls back to without a lease.
pub const FALLBACK_ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 168, 0, 239);

// The published factory setting. Only used after an explicit Adopt.
const DEFAULT: &str = "password";
const VLANS: &str = "/vlanConfiguration.html";
const STATIONS: &str = "/communityConfigurationBasic.html";
const REBOOT: &str = "/deviceReboot.html";
const PASSWORD_FIELDS: &[&str] = &["inputBox_oldPassword", "inputBox_newPassword", "inputBox_retypeNewPassword"];
const SNMP_WAIT: Duration = Duration::from_secs(1);

pub struct Gs108t {
    pub web: WebPorts,
    pub timing: Timing,
    pub snmp_port: u16,
}

impl Gs108t {
    fn web(&self, reach: &Reach) -> Web {
        Web::plain(self.web, self.timing.answer).through(reach.connector.clone())
    }
}

fn steps() -> Vec<StepSpec> {
    vec![
        // Read back on Try again as its pages' forms, which every later step sends.
        StepSpec::inspect("inspect", "Check settings").reads_back(),
        StepSpec::configure("vlans", "Configure networks").reads_back(),
        StepSpec::configure("ports", "Configure ports").reads_back().repeats(),
        StepSpec::configure("password", "Set admin password").reads_back().sets_password(),
        StepSpec::configure("snmp", "Enable monitoring").reads_back().repeats(),
        StepSpec::configure("address", "Get an address").reads_back().repeats(),
        StepSpec::commit("save", "Verify settings").repeats(),
    ]
}

#[async_trait::async_trait]
impl Driver for Gs108t {
    fn manifest(&self) -> DriverManifest {
        let mut model = ModelSpec::confirmed(ModelPattern::exact(MODEL), DeviceKind::Switch, CONFIRMED_FIRMWARE);
        model.mac_authentication = MacAuthSupport::Unsupported;
        model.steps = steps();
        model.ports = PortsSupport::Follows;
        // It answers on every VLAN whatever its management VLAN: moving that changes nothing (#257).
        model.managed_on = ManagedOn::Lan;
        DriverManifest {
            // The v1 web password form takes at most 15 printable characters (manual §5).
            password_max_length: Some(15),
            factory_probes: vec![FactoryProbe { address: FALLBACK_ADDRESS, port: self.web.http }],
            probes_lan: true,
            ..DriverManifest::new("gs108t", vec![model])
        }
    }

    async fn read(&self, reach: &Reach, creds: &Credentials) -> DriverRead {
        if !creds.at_factory
            && creds.trusted
            && let Some(own) = creds.snmp_community.as_deref()
            && let Some(reading) = snmp::read_own(reach.at, self.snmp_port, SNMP_WAIT, own).await
        {
            return DriverRead { reading: Some(reading), survey: None, auth: ReadAuth::Own };
        }
        if creds.trusted && self.recognise(reach).await.is_ok() {
            return DriverRead { reading: None, survey: Some(Survey::deferred()), auth: ReadAuth::Factory };
        }
        DriverRead::no_answer(format!("nothing answers on GS108T at {}", reach.at))
    }

    fn reads_ports(&self) -> bool {
        true
    }

    async fn read_ports(&self, reach: &Reach, creds: &Credentials) -> Option<PortsReading> {
        snmp::read_ports_own(reach.at, self.snmp_port, SNMP_WAIT, creds).await
    }

    async fn check(&self, reach: &Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        snmp::check(reach.at, self.snmp_port, SNMP_WAIT, creds).await
    }

    async fn recognise(&self, reach: &Reach) -> Result<Recognised, String> {
        let answer = self.web(reach).request(reach.at, "GET", "/", None).await.map_err(|e| e.0)?;
        if answer.as_deref().is_some_and(pages::login) {
            Ok(Recognised { model: MODEL.into(), kind: DeviceKind::Switch, pin: None, name_prefix: Some(MODEL.into()) })
        } else {
            Err("no GS108T v1 login form".into())
        }
    }

    /// Through the pages its adoption fills (#259): signed in with the password the router kept, each
    /// VLAN of the plan made where it is missing, then each VLAN's members set twice, first with
    /// every port a trunk gains added, then exactly as the plan says. VLAN 1 stays untagged on every
    /// port, and a VLAN no group has any more is left as it is. Nothing to save: each change is kept
    /// at once. A port to turn off is refused before anything is sent: this model has no page for it
    /// that adoption fills.
    async fn configure_ports(
        &self,
        reach: &Reach,
        creds: &Credentials,
        plan: &PortsPlan,
    ) -> Result<Option<PortsApplied>, Failure> {
        plan.keeps_its_way()?;
        let password =
            creds.admin_password.as_deref().ok_or_else(|| Failure::new("the router kept no admin password for it"))?;
        if let Some(port) = plan.port_roles.iter().find(|(_, role)| **role == PortRole::Disabled).map(|(p, _)| p) {
            return Err(Failure::new(format!("this model can't turn port {port} off")));
        }
        if let Some(port) = plan.port_roles.keys().find(|p| !(1..=8).contains(*p)) {
            return Err(Failure::new(format!("it has no port {port}")));
        }
        let mut setup = self.setup(reach);
        // A login page it doesn't answer is one it can't be reached at right now.
        if !matches!(setup.web.request(reach.at, "GET", "/", None).await, Ok(Some(_))) {
            return Ok(None);
        }
        setup.sign_in(password).await?;
        let applied = setup.follow(plan).await;
        setup.close().await;
        applied.map(Some)
    }

    async fn session(&self, reach: &Reach) -> Box<dyn Session> {
        Box::new(self.setup(reach))
    }

    /// Its version is on its system page alone, behind its one web session, so no reading tells it.
    /// Nothing newer is looked for: this driver has nothing to install it with.
    async fn firmware_news(
        &self,
        reach: &Reach,
        creds: &Credentials,
        _model: &str,
        running: Option<&str>,
        _internet: &dyn Internet,
    ) -> Result<FirmwareNews, FirmwareTrouble> {
        if let Some(running) = running {
            return Ok(FirmwareNews { running: Some(running.into()), newer: None });
        }
        let password = creds.admin_password.as_deref();
        let password =
            password.ok_or_else(|| FirmwareTrouble::Device(Failure::new("no admin password is kept for it")))?;
        let mut setup = self.setup(reach);
        let read = async {
            setup.sign_in(password).await?;
            let page = setup.get("/sysInfo.html").await?;
            pages::identity(&page)
        };
        let read = read.await;
        setup.close().await;
        let (_, version) = read.map_err(FirmwareTrouble::Device)?;
        Ok(FirmwareNews { running: Some(version), newer: None })
    }

    async fn burst(&self, reach: &Reach) {
        let mut web = self.web(reach);
        for _ in 0..BURST {
            if !matches!(web.request(reach.at, "GET", "/", None).await, Ok(Some(_))) {
                break;
            }
        }
    }
}

impl Gs108t {
    fn setup(&self, reach: &Reach) -> Setup {
        Setup {
            web: self.web(reach),
            at: reach.at,
            snmp_port: self.snmp_port,
            timing: self.timing,
            signed_in: false,
            mac: String::new(),
            table: BTreeMap::new(),
            changed: false,
            millis: 0,
            community: String::new(),
            own_password: false,
        }
    }
}

struct Setup {
    web: Web,
    at: Ipv4Addr,
    snmp_port: u16,
    timing: Timing,
    signed_in: bool,
    mac: String,
    table: pages::Vlans,
    changed: bool,
    millis: i64,
    community: String,
    /// Signed in with the password the adoption sets: its password step is done.
    own_password: bool,
}

impl Setup {
    async fn get(&mut self, path: &str) -> Result<String, Failure> {
        self.web
            .request(self.at, "GET", path, None)
            .await?
            .ok_or_else(|| Failure::new(format!("it didn't answer {path}")))
    }

    async fn post(&mut self, action: &str, fields: &[(&str, &str)]) -> Result<String, Failure> {
        self.web
            .request(self.at, "POST", &format!("/{action}"), Some(&http::form(fields)))
            .await?
            .ok_or_else(|| Failure::new(format!("it didn't answer {action}")))
    }

    async fn sign_in(&mut self, password: &str) -> Result<(), Failure> {
        match self.try_sign_in(password).await? {
            true => Ok(()),
            false => Err(Failure::new("the GS108T refused the password. Factory reset it first")),
        }
    }

    /// Signs in with `password`: `Ok(false)` when it refuses it.
    async fn try_sign_in(&mut self, password: &str) -> Result<bool, Failure> {
        if !pages::login(&self.get("/").await?) {
            return Err(Failure::new("the GS108T v1 login form couldn't be recognised"));
        }
        // The form sends the browser clock in half-seconds. Use the HAL clock, with a
        // distinct timestamp for the second login even on a stopped simulator clock.
        let millis = self.millis;
        self.millis += 1;
        let time = format!("{}.{:03}", millis / 500, millis % 500 * 2);
        let reply = self.post("login.cgi", &[("password", password), ("rtime", &time)]).await?;
        if reply.contains("id=\"loginwrong\"") || reply.to_ascii_lowercase().contains("wrong password") {
            return Ok(false);
        }
        if reply.contains("Maximal number of logined user reached") {
            return Err(Failure::new("the GS108T has another web session. Sign out or wait for it to expire"));
        }
        let page = self.get("/sysInfo.html").await?;
        self.signed_in = page.contains("Software Version");
        let (mac, version) = pages::identity(&page)?;
        if !CONFIRMED_FIRMWARE.contains(&firmware_token(&version)) {
            tracing::warn!(
                "adoption: GS108T v1 runs untested firmware {version}; continuing only if every page matches"
            );
        }
        if !self.mac.is_empty() && self.mac != mac {
            return Err(Failure::new("another switch answered"));
        }
        self.mac = mac;
        Ok(true)
    }

    /// Try again: signed in with the password the failed adoption set, or else its factory one,
    /// which finds it as that adoption left it, or back at its factory settings.
    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        self.millis = plan.started.as_millisecond();
        if self.try_sign_in(&plan.admin_password).await? {
            self.own_password = true;
        } else if !self.try_sign_in(DEFAULT).await? {
            return Err(Failure::new("it refused both the password the router set and its factory one"));
        }
        if !self.mac.eq_ignore_ascii_case(&plan.hardware_address) {
            return Err(Failure::new("another device answers there"));
        }
        let factory = pages::vlans(&self.get(VLANS).await?, pages::Mode::Factory).is_ok_and(|t| t.len() == 1)
            && pages::stations(&self.get(STATIONS).await?)?.is_empty()
            && pages::management(&self.get("/managementIp.html").await?).is_ok();
        if factory && !self.own_password {
            // Inspected afresh, from its first step.
            self.close().await;
            return Ok(Resumed::Reset);
        }
        self.changed = true;
        Ok(Resumed::AsLeft { password: self.own_password })
    }

    /// Whether step `step` reads back as done, as Try again asks.
    async fn done(&mut self, step: &str, plan: &AdoptionPlan) -> Result<bool, Failure> {
        match step {
            // Every form the later steps send, as inspect checks them before the first change.
            "inspect" => {
                let vlans = self.get(VLANS).await?;
                pages::form(&vlans, "switchpage.cgi", &["vlanmode"])?;
                pages::form(&vlans, "vlanconfig.cgi", &["action", "config"])?;
                pages::form(&self.get("/membership.html").await?, "membership.cgi", &["config"])?;
                pages::form(&self.get("/changePassword.html").await?, "password.cgi", PASSWORD_FIELDS)?;
                pages::form(&self.get(STATIONS).await?, "snmpset.cgi", &["input1", "input2"])?;
                pages::form(&self.get(REBOOT).await?, "restart.cgi", &["confirm"])?;
                Ok(true)
            }
            "vlans" => {
                let page = self.get(VLANS).await?;
                if pages::vlans(&page, pages::Mode::Factory).is_ok_and(|t| t.len() == 1) {
                    return Ok(false);
                }
                let table = pages::vlans(&page, pages::Mode::Dot1q)
                    .map_err(|_| Failure::new("its VLANs are neither as it came nor as the router set them"))?;
                if plan.vlans.iter().any(|(id, _)| table.get(id).is_none_or(|(name, _)| *name != vlan_name(*id))) {
                    return Err(Failure::new("its networks are half made"));
                }
                self.table = table;
                Ok(true)
            }
            "ports" => {
                let mask = trunk_mask(plan);
                let table = self.table().await?;
                let done = table.len() == plan.vlans.len() + 1
                    && plan.vlans.iter().all(|(id, _)| table.get(id).is_some_and(|(_, members)| *members == mask));
                self.table = table;
                Ok(done)
            }
            "password" => Ok(self.own_password),
            "snmp" => {
                let own = plan.snmp_community.as_deref().unwrap_or_default();
                let rows = pages::stations(&self.get(STATIONS).await?)?;
                let done = rows == [station(plan.station, own)];
                if done {
                    self.community = own.into();
                }
                Ok(done)
            }
            // Reached at a lease, not at its fallback address.
            "address" => Ok(self.at != FALLBACK_ADDRESS),
            other => Err(Failure::new(format!("its step {other} can't be read back"))),
        }
    }

    async fn table(&mut self) -> Result<pages::Vlans, Failure> {
        pages::vlans(&self.get(VLANS).await?, pages::Mode::Dot1q)
    }

    async fn verify(&mut self, id: u16, name: &str, mask: Option<&str>) -> Result<(), Failure> {
        let until = tokio::time::Instant::now() + self.timing.read_back;
        loop {
            let table = self.table().await?;
            if table.get(&id).is_some_and(|(n, m)| n == name && mask.is_none_or(|wanted| wanted == m)) {
                self.table = table;
                return Ok(());
            }
            if tokio::time::Instant::now() >= until {
                return Err(Failure::new(format!("VLAN {id} didn't read back as set")));
            }
            tokio::time::sleep(self.timing.poll).await;
        }
    }

    async fn inspect(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        self.millis = plan.started.as_millisecond();
        tracing::warn!("the GS108T v1 only serves HTTP, so its settings travel in the clear");
        if plan.snmp_community.is_none() {
            return Err(Failure::new("the router has no SNMP community yet"));
        }
        self.sign_in(DEFAULT).await?;
        let vlans = self.get(VLANS).await?;
        self.table = pages::vlans(&vlans, pages::Mode::Factory)?;
        pages::form(&vlans, "switchpage.cgi", &["vlanmode"])?;
        if self.table.len() != 1 {
            return Err(Failure::new("it has extra VLANs. Factory reset it first"));
        }
        pages::form(&vlans, "vlanconfig.cgi", &["action", "config"])?;
        pages::form(&self.get("/membership.html").await?, "membership.cgi", &["config"])?;
        pages::form(&self.get("/changePassword.html").await?, "password.cgi", PASSWORD_FIELDS)?;
        let page = self.get(STATIONS).await?;
        pages::form(&page, "snmpset.cgi", &["input1", "input2"])?;
        if !pages::stations(&page)?.is_empty() {
            return Err(Failure::new("it has an SNMP management station. Factory reset it first"));
        }
        pages::management(&self.get("/managementIp.html").await?)?;
        pages::form(&self.get(REBOOT).await?, "restart.cgi", &["confirm"])?;
        if !self.mac.eq_ignore_ascii_case(&plan.hardware_address) {
            return Err(Failure::new("another device holds its address"));
        }
        let reading = pages::wiring(&self.get("/dynamic_addr.html").await?, &self.mac)?;
        Ok(StepOutcome { reading: Some(reading), ..StepOutcome::default() })
    }

    async fn vlans(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        if plan.port_roles.len() != 8
            || !plan.port_roles.values().any(|r| *r == PortRole::Trunk)
            || plan.port_roles.values().any(|r| *r == PortRole::Disabled)
        {
            return Err(Failure::new("its uplink is unknown or a port must be disabled. Check the wiring first"));
        }
        if plan.vlans.len() > 255 {
            return Err(Failure::new("a GS108T has room for only 256 VLANs including the LAN"));
        }
        // The v1 factory mode is port-based. Switching modes replaces the VLAN table.
        // Only do this after inspecting the entire factory configuration and the wiring.
        self.changed = true;
        self.post("switchpage.cgi", &[("vlanmode", "0")]).await?;
        self.table = self.table().await?;
        if self.table.len() != 1 {
            return Err(Failure::new("the switch didn't return to VLAN 1 alone in 802.1Q mode"));
        }
        for (id, _) in &plan.vlans {
            let name = vlan_name(*id);
            self.post("vlanconfig.cgi", &[("action", "1"), ("config", &format!("{id},{name},"))]).await?;
            self.verify(*id, &name, None).await?;
        }
        Ok(StepOutcome::default())
    }

    async fn ports(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        let mask = trunk_mask(plan);
        if !mask.contains('2') || plan.port_roles.len() != 8 {
            return Err(Failure::new("its eight port roles weren't known"));
        }
        for (id, _) in &plan.vlans {
            let name = self.table.get(id).ok_or_else(|| Failure::new("a VLAN disappeared"))?.0.clone();
            self.post("membership.cgi", &[("config", &format!("{id},{name},{mask}"))]).await?;
            self.verify(*id, &name, Some(&mask)).await?;
        }
        // Each read returns the whole table. A later write must not have displaced an
        // earlier membership.
        if self.table.len() != plan.vlans.len() + 1
            || plan.vlans.iter().any(|(id, _)| self.table.get(id).is_none_or(|(_, members)| *members != mask))
        {
            return Err(Failure::new("the VLAN memberships changed while its ports were being set"));
        }
        Ok(StepOutcome::default())
    }

    /// Each VLAN of `plan` made, then its members set: every port a trunk gains added first, then
    /// each exactly as the plan says, so the uplink, a trunk, never leaves one.
    async fn follow(&mut self, plan: &PortsPlan) -> Result<PortsApplied, Failure> {
        let mut changed = false;
        self.table = self.table().await?;
        for (id, _) in plan.vlans.iter().filter(|(id, _)| *id != 1) {
            if self.table.contains_key(id) {
                continue;
            }
            // The name field takes at most eight characters.
            let name = format!("ww{id}");
            self.post("vlanconfig.cgi", &[("action", "1"), ("config", &format!("{id},{name},"))]).await?;
            self.verify(*id, &name, None).await?;
            changed = true;
        }
        let exact: String = (1..=8)
            .map(|p| match plan.port_roles.get(&p) {
                Some(PortRole::Trunk) => '2',
                _ => '0',
            })
            .collect();
        for adding in [true, false] {
            for (id, _) in plan.vlans.iter().filter(|(id, _)| *id != 1) {
                let (name, now) = self.table.get(id).cloned().ok_or_else(|| Failure::new("a VLAN disappeared"))?;
                let mask: String = match adding {
                    true => now
                        .chars()
                        .zip(exact.chars())
                        .map(|(n, e)| if e == '2' || n == '2' { '2' } else { '0' })
                        .collect(),
                    false => exact.clone(),
                };
                if mask == now {
                    continue;
                }
                self.post("membership.cgi", &[("config", &format!("{id},{name},{mask}"))]).await?;
                self.verify(*id, &name, Some(&mask)).await?;
                changed = true;
            }
        }
        if changed {
            tracing::info!("the GS108T at {} has its ports as the plan says", self.at);
        }
        Ok(PortsApplied { changed })
    }

    async fn admin_password(&mut self, password: &str) -> Result<StepOutcome, Failure> {
        self.post(
            "password.cgi",
            &[(PASSWORD_FIELDS[0], DEFAULT), (PASSWORD_FIELDS[1], password), (PASSWORD_FIELDS[2], password)],
        )
        .await?;
        self.close().await;
        self.web = self.web.alongside();
        self.sign_in(password).await?;
        Ok(StepOutcome { reading: None, password_set: true, password_persists: true })
    }

    async fn community(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        let own = plan.snmp_community.as_deref().ok_or_else(|| Failure::new("the router has no SNMP community yet"))?;
        let station = plan.station;
        self.community = own.into();
        // A single row: station, community, write access, two traps, enabled.
        let table = format!("\\{station}\\{own}\\0\\0\\0\\1");
        self.post("snmpset.cgi", &[("input1", &table), ("input2", "0")]).await?;
        let rows = pages::stations(&self.get(STATIONS).await?)?;
        if rows != [self::station(station, own)] {
            return Err(Failure::new("it didn't keep the router as its only read-only SNMP station"));
        }
        Ok(StepOutcome::default())
    }

    /// At a lease, nothing. At its fallback address, its Device Reboot form: it keeps every change and
    /// asks for a lease as it starts, which the router then waits for on the LAN.
    async fn address(&mut self) -> Result<StepOutcome, Failure> {
        if self.at != FALLBACK_ADDRESS {
            return Ok(StepOutcome::default());
        }
        pages::form(&self.get(REBOOT).await?, "restart.cgi", &["confirm"])?;
        // It may restart before it answers: no answer is no failure. The router's wait tells.
        let _ = self.web.request(self.at, "POST", "/restart.cgi", Some(&http::form(&[("confirm", "yes")]))).await;
        self.signed_in = false;
        Ok(StepOutcome::default())
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        self.at = at;
        // Apply is persistent. Require the SNMP access check at its address before success.
        if snmp::writes(at, self.snmp_port, SNMP_WAIT, &self.community).await != Some(false)
            || snmp::answers(at, self.snmp_port, SNMP_WAIT, PUBLIC).await
        {
            return Err(Failure::new("the switch didn't confirm read-only SNMP access for the router alone"));
        }
        Ok(StepOutcome::default())
    }
}

/// The name a VLAN gets: its name field takes at most eight characters.
fn vlan_name(id: u16) -> String {
    format!("ww{id}")
}

/// The members every plan VLAN gets: its trunks, tagged.
fn trunk_mask(plan: &AdoptionPlan) -> String {
    (1..=8).map(|p| if plan.port_roles.get(&p) == Some(&PortRole::Trunk) { '2' } else { '0' }).collect()
}

/// The router's row in its SNMP stations, as its page reads it back. The CGI accepts 1 for enabled; its
/// page uses the opposite convention for the two trap flags and admin status (ValueToEnable in
/// UseCookies.js).
fn station(station: Ipv4Addr, own: &str) -> [String; 6] {
    [station.to_string(), own.to_string(), "0".into(), "1".into(), "1".into(), "0".into()]
}

#[async_trait::async_trait]
impl Session for Setup {
    async fn run_step(&mut self, step_id: &str, plan: &AdoptionPlan, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        match step_id {
            "inspect" => self.inspect(plan).await,
            "vlans" => self.vlans(plan).await,
            "ports" => self.ports(plan).await,
            "password" => self.admin_password(&plan.admin_password).await,
            "snmp" => self.community(plan).await,
            "address" => self.address().await,
            "save" => self.save(at).await,
            other => Err(Failure::new(format!("unknown adoption step {other:?}"))),
        }
    }

    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        Setup::resume(self, plan).await
    }

    async fn done(&mut self, step_id: &str, plan: &AdoptionPlan, _at: Ipv4Addr) -> Result<bool, Failure> {
        Setup::done(self, step_id, plan).await
    }

    async fn answers(&mut self, at: Ipv4Addr, plan: &AdoptionPlan) -> bool {
        let Some(own) = plan.snmp_community.as_deref() else { return false };
        snmp::answers(at, self.snmp_port, SNMP_WAIT, own).await
    }

    async fn undo(&mut self, _at: Ipv4Addr) -> bool {
        false
    }

    fn recovery(&self, _undone: bool) -> String {
        if self.changed {
            "Try again, or press the switch’s Factory Defaults button to start over.".into()
        } else {
            "Nothing was changed on it.".into()
        }
    }

    async fn close(&mut self) {
        if self.signed_in {
            let _ = self.get("/logout.cgi").await;
            self.signed_in = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wrenway_adoption::ModelSupport;

    #[test]
    fn manifest_declares_gs108t_v1_exact_match_steps_and_capabilities() {
        let driver = Gs108t { web: WebPorts::STANDARD, timing: Timing::REAL, snmp_port: 161 };
        let manifest = driver.manifest();
        assert_eq!(manifest.models.len(), 1);
        let spec = &manifest.models[0];
        assert!(spec.matches("GS108T v1"));
        assert!(!spec.matches("GS108T v2"));
        assert_eq!(spec.support(Some("3.0.4.7"), false), ModelSupport::Confirmed);
        assert_eq!(spec.support(Some("3.0.5.0"), false), ModelSupport::UntestedFirmware);
        assert_eq!(spec.support(None, true), ModelSupport::Confirmed);
        assert_eq!(spec.mac_authentication, MacAuthSupport::Unsupported);
        assert_eq!(manifest.password_max_length, Some(15));
        assert!(manifest.probes_lan);
        assert_eq!(manifest.factory_probes, vec![FactoryProbe { address: FALLBACK_ADDRESS, port: 80 }]);
        assert_eq!(spec.steps.len(), 7);
        // Managed on the LAN, where it answers whatever its management VLAN (#257): nothing moves it.
        assert_eq!(spec.managed_on, ManagedOn::Lan);
        assert!(spec.steps.iter().all(|s| s.id != "management"));
    }
}
