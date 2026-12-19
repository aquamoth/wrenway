//! The Zyxel NWA adoption driver (#251): an NWA50AX PRO on its standalone firmware, through its
//! CLI over SSH alone ([`ssh`]), its host key pinned at first contact.
//!
//! Recognised by the hostname it asks DHCP for, with nothing sent to it before Adopt. Adopt signs in
//! with the password on its label and answers the forced first password change with the router's
//! (which it saves at once), checks it is standalone and at its factory settings, then changes the
//! rest without saving: cloud management off, the factory Wi-Fi off, its management onto the
//! Infrastructure VLAN, tagged. Only once the router reaches it there is it saved (`write`); a
//! failure before restarts it (`reboot`), which drops everything unsaved. The household Wi-Fi is
//! reconciled afterwards ([`wifi`]), onto the uplink's untagged LAN: the model has no RADIUS, so no
//! group VLANs.

pub mod cli;
pub mod ssh;
pub mod wifi;

#[cfg(test)]
mod tests;

use std::{
    collections::BTreeSet,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
};

use wrenway_adoption::{
    AdoptionPlan, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverCheckReason, DriverManifest, DriverRead,
    Failure, FeatureSupport, HouseholdWifi, ItemReading, MacAuthSupport, ModelPattern, ModelSpec, Reach, ReadAuth,
    Recognised, Session, Station, StepOutcome, StepSpec, Survey, Timing, WifiApplied, WifiCapabilities,
    http::Connector,
};

use crate::{
    cli::{Config, Mode},
    ssh::{Shell, Start},
};

/// The confirmed model, as `show version` names it.
pub const MODEL: &str = "NWA50AX PRO";
/// Its firmware tested on a real unit.
pub const CONFIRMED_FIRMWARE: &[&str] = &["V7.10(ACGE.4)"];
/// Models on the same standalone firmware line (V7.1x), untested: Zyxel's release notes list them
/// together.
pub const SIBLINGS: &[&str] = &[
    "NWA50AX",
    "NWA55AXE",
    "NWA90AX",
    "NWA55AX PRO",
    "NWA90AX PRO",
    "NWA55AX PTP",
    "NWA110AX",
    "NWA210AX",
    "NWA220AX-6E",
    "WAX300H",
    "WAX510D",
    "WAX610D",
    "WAX620D-6E",
    "WAX630S",
    "WAX640S-6E",
    "WAX650S",
    "WAX655E",
];
/// Where its SSH server listens on a real unit.
pub const SSH_PORT: u16 = 22;
/// The address its login page answers at for Wi-Fi clients (`manager ap login-ip`), moved to one
/// that is never on the internet (RFC 5737). At the factory it is a public DNS resolver's address,
/// so it catches a client's traffic to that resolver (DNS over TLS among it) and answers with its
/// login page; it can't be removed (`no manager ap login-ip` is a parse error), only moved. The
/// unit took this one and kept it after `write`.
pub const LOGIN_ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

/// The adoption steps, in the order they run; the router's wait on the Infrastructure network
/// comes between the configuring steps and `save`.
fn steps() -> Vec<StepSpec> {
    vec![
        StepSpec::inspect("sign_in", "Sign in with the label password"),
        StepSpec::configure("password", "Set admin password"),
        StepSpec::inspect("inspect", "Check settings"),
        StepSpec::configure("cloud", "Turn off cloud management"),
        StepSpec::configure("radios", "Turn off the factory Wi-Fi"),
        StepSpec::configure("login", "Move its login page off the internet"),
        StepSpec::configure("management", "Move to management network"),
        StepSpec::commit("wizard", "Finish its first-setup wizard"),
        StepSpec::commit("save", "Save settings"),
    ]
}

/// What the model can do of the household Wi-Fi: no RADIUS, so no group VLANs; 802.11r where the
/// unit takes it.
fn capabilities() -> WifiCapabilities {
    WifiCapabilities {
        group_vlans: FeatureSupport::Unsupported,
        fast_handover: FeatureSupport::DependsOnDevice,
        restores_hand_edits: true,
        reads_clients: true,
    }
}

/// The Zyxel NWA driver, its SSH reached on `ssh_port`.
pub struct ZyxelNwa {
    pub ssh_port: u16,
    pub timing: Timing,
    /// Units (by host key) that didn't take 802.11r: not asked again until the router restarts.
    no_fast_handover: Arc<Mutex<BTreeSet<String>>>,
}

impl ZyxelNwa {
    pub fn new(ssh_port: u16, timing: Timing) -> ZyxelNwa {
        ZyxelNwa { ssh_port, timing, no_fast_handover: Arc::default() }
    }

    /// A shell signed in at `reach` with the router's `password`, over the pinned host key, in
    /// configuration mode.
    async fn configuring(&self, reach: &Reach, password: &str) -> Result<Shell, ssh::Error> {
        let pin = reach.pin.as_deref().ok_or(ssh::Error::OtherPin)?;
        let (mut shell, start) =
            Shell::open(&reach.connector, reach.at, self.ssh_port, Some(pin), password, self.timing.answer).await?;
        if start != Start::Prompt(Mode::User) {
            shell.close().await;
            return Err(ssh::Error::NoAnswer("it didn't show its prompt after signing in".into()));
        }
        to_config(&mut shell).await.map_err(|f| ssh::Error::NoAnswer(f.0))?;
        Ok(shell)
    }
}

/// The model a DHCP hostname names, if it names one of `models`: compared as letters and digits
/// alone, uppercase, the longest name first, so `NWA50AX-PRO` is an `NWA50AX PRO` and not an
/// `NWA50AX`, and a suffix (such as part of its hardware address) is allowed.
pub fn model_of_hostname<'a>(hostname: &str, models: &[&'a str]) -> Option<&'a str> {
    let squeeze =
        |s: &str| s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect::<String>();
    let hostname = squeeze(hostname);
    let mut by_length: Vec<&str> = models.to_vec();
    by_length.sort_by_key(|m| std::cmp::Reverse(squeeze(m).len()));
    by_length.into_iter().find(|model| !squeeze(model).is_empty() && hostname.starts_with(&squeeze(model)))
}

fn all_models() -> Vec<&'static str> {
    std::iter::once(MODEL).chain(SIBLINGS.iter().copied()).collect()
}

/// From the prompt after signing in to configuration mode: `enable`, then `configure terminal`.
async fn to_config(shell: &mut Shell) -> Result<(), Failure> {
    if shell.mode == Some(Mode::User) {
        shell.run("enable").await?;
    }
    if shell.mode == Some(Mode::Privileged) {
        shell.run("configure terminal").await?;
    }
    match &shell.mode {
        Some(Mode::Config(inner)) if inner == "config" => Ok(()),
        other => Err(Failure::new(format!("it didn't go into configuration mode: {other:?}"))),
    }
}

/// Its running configuration, read in configuration mode.
async fn running(shell: &mut Shell) -> Result<Config, Failure> {
    let answer = shell.run("show running-config").await?;
    let config = Config::parse(&answer);
    if config.slots().is_empty() {
        return Err(Failure::new("its running configuration shows no radio"));
    }
    Ok(config)
}

#[async_trait::async_trait]
impl Driver for ZyxelNwa {
    fn manifest(&self) -> DriverManifest {
        let model = |spec: ModelSpec| ModelSpec {
            steps: steps(),
            mac_authentication: MacAuthSupport::Unsupported,
            wifi: Some(capabilities()),
            ..spec
        };
        let mut models =
            vec![model(ModelSpec::confirmed(ModelPattern::exact(MODEL), DeviceKind::AccessPoint, CONFIRMED_FIRMWARE))];
        models.extend(
            SIBLINGS
                .iter()
                .map(|name| model(ModelSpec::untested_sibling(ModelPattern::exact(*name), DeviceKind::AccessPoint))),
        );
        DriverManifest {
            admin_user: Some(ssh::USER.into()),
            requires_pin: true,
            asks_label_password: true,
            ..DriverManifest::new("zyxel-nwa", models)
        }
    }

    fn recognise_hostname(&self, hostname: &str) -> Option<Recognised> {
        let model = model_of_hostname(hostname, &all_models())?;
        Some(Recognised {
            model: model.into(),
            kind: DeviceKind::AccessPoint,
            pin: None,
            name_prefix: Some(model.into()),
        })
    }

    /// Before its adoption nothing is sent to it: whether it is at its factory settings is told at
    /// Adopt, once signed in with the label password. Once adopted, signed in with the kept
    /// password over the kept host key: its Wi-Fi clients.
    async fn read(&self, reach: &Reach, creds: &Credentials) -> DriverRead {
        if !creds.trusted {
            return DriverRead::no_answer("not trusted yet");
        }
        let Some(password) = creds.admin_password.as_deref() else {
            return DriverRead { reading: None, survey: Some(Survey::deferred()), auth: ReadAuth::Factory };
        };
        let mut shell = match self.configuring(reach, password).await {
            Ok(shell) => shell,
            Err(ssh::Error::OtherPin) => return DriverRead { reading: None, survey: None, auth: ReadAuth::OtherPin },
            Err(ssh::Error::Password) => {
                let why = "It refuses the password the router gave it.".to_string();
                return DriverRead { reading: None, survey: None, auth: ReadAuth::Refused(why) };
            }
            Err(ssh::Error::NoAnswer(why)) => return DriverRead::no_answer(why),
        };
        let stations = shell.run("show wireless-hal station info").await;
        shell.close().await;
        let reading = stations.ok().map(|answer| ItemReading {
            stations: cli::stations(&answer)
                .into_iter()
                .map(|(hardware_address, signal_dbm)| Station { hardware_address, signal_dbm })
                .collect(),
            ..ItemReading::default()
        });
        DriverRead { reading, survey: None, auth: ReadAuth::Own }
    }

    async fn check(&self, reach: &Reach, creds: &Credentials) -> Result<(), DriverCheckFailure> {
        let fail = |reason, why: &str| Err(DriverCheckFailure { reason, why: why.into() });
        let Some(password) = creds.admin_password.as_deref() else {
            return fail(DriverCheckReason::NoAnswer, "The router can't sign in to it: adopt it first.");
        };
        if reach.pin.is_none() {
            return fail(DriverCheckReason::Pin, "No host key is kept for it: factory reset it, and adopt it again.");
        }
        match self.configuring(reach, password).await {
            Ok(mut shell) => {
                let read = async {
                    let finished = wizard_finished(&mut shell).await?;
                    Ok::<_, Failure>((finished, running(&mut shell).await?))
                }
                .await;
                shell.close().await;
                let (finished, config) = read.map_err(|f| DriverCheckFailure {
                    reason: DriverCheckReason::NoAnswer,
                    why: format!("Its settings couldn't be read: {f}."),
                })?;
                if !finished {
                    return fail(DriverCheckReason::SomethingElse, "Its first-setup wizard isn't finished.");
                }
                settled(&config).map_err(|why| DriverCheckFailure { reason: DriverCheckReason::SomethingElse, why })
            }
            Err(ssh::Error::OtherPin) => fail(
                DriverCheckReason::Pin,
                "It shows another host key than the access point that was adopted: replaced or reset?",
            ),
            Err(ssh::Error::Password) => fail(
                DriverCheckReason::Password,
                "It refuses the password the router gave it: factory reset it, and adopt it again.",
            ),
            Err(ssh::Error::NoAnswer(_)) => Err(DriverCheckFailure {
                reason: DriverCheckReason::NoAnswer,
                why: format!("Nothing answers at {}.", reach.at),
            }),
        }
    }

    async fn session(&self, reach: &Reach) -> Box<dyn Session> {
        Box::new(Adopting {
            connector: reach.connector.clone(),
            at: reach.at,
            port: self.ssh_port,
            timing: self.timing,
            shell: None,
            pin: reach.pin.clone(),
            password: None,
        })
    }

    async fn configure_wifi(
        &self,
        reach: &Reach,
        password: &str,
        house: &HouseholdWifi,
    ) -> Result<Option<WifiApplied>, Failure> {
        let Some(pin) = reach.pin.clone() else { return Err(Failure::new("no host key is kept for it")) };
        if password.is_empty() {
            return Err(Failure::new("no admin password is kept for it"));
        }
        let mut shell = match self.configuring(reach, password).await {
            Ok(shell) => shell,
            Err(ssh::Error::NoAnswer(_)) => return Ok(None),
            Err(e) => return Err(e.failure("couldn't sign in to it")),
        };
        let fast_handover = !self.no_fast_handover.lock().unwrap_or_else(|p| p.into_inner()).contains(&pin);
        let applied = async {
            if house.active && !wizard_finished(&mut shell).await? {
                return Err(Failure::new("its first-setup wizard isn't finished"));
            }
            wifi::reconcile(&mut shell, house, fast_handover).await
        }
        .await;
        shell.close().await;
        let (applied, took_fast_handover) = applied?;
        if fast_handover && !took_fast_handover && house.active {
            tracing::warn!("access point at {} didn't take 802.11r: its household network goes without", reach.at);
            self.no_fast_handover.lock().unwrap_or_else(|p| p.into_inner()).insert(pin);
        }
        Ok(Some(applied))
    }
}

/// One adoption of a unit.
struct Adopting {
    connector: Connector,
    /// Where it was when the adoption started: its lease on the LAN.
    at: Ipv4Addr,
    port: u16,
    timing: Timing,
    shell: Option<Shell>,
    /// Its host key, pinned at the first sign-in.
    pin: Option<String>,
    /// The router's password, from the moment it was sent: it may have taken it even when no answer
    /// came back.
    password: Option<String>,
}

impl Adopting {
    fn shell(&mut self) -> Result<&mut Shell, Failure> {
        self.shell.as_mut().ok_or_else(|| Failure::new("it isn't signed in"))
    }

    async fn drop_shell(&mut self) {
        if let Some(shell) = self.shell.take() {
            shell.close().await;
        }
    }

    /// Signs in at `at` with the router's password over the pinned host key, into configuration
    /// mode.
    async fn sign_in_again(&mut self, at: Ipv4Addr) -> Result<(), Failure> {
        self.drop_shell().await;
        let password = self.password.clone().ok_or_else(|| Failure::new("no password was set"))?;
        let connector = if at == self.at { self.connector.clone() } else { Connector::direct() };
        let (mut shell, start) =
            Shell::open(&connector, at, self.port, self.pin.as_deref(), &password, self.timing.answer)
                .await
                .map_err(|e| e.failure("it couldn't be signed in to with its new password"))?;
        if start != Start::Prompt(Mode::User) {
            shell.close().await;
            return Err(Failure::new("it asked for a new password again"));
        }
        to_config(&mut shell).await?;
        self.shell = Some(shell);
        Ok(())
    }

    async fn sign_in_with_label(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        let label = plan
            .label_password
            .clone()
            .filter(|p| !p.is_empty())
            .ok_or_else(|| Failure::new("the password on its label is needed"))?;
        let opened =
            Shell::open(&self.connector, self.at, self.port, self.pin.as_deref(), &label, self.timing.answer).await;
        let (shell, start) = match opened {
            Ok(opened) => opened,
            Err(ssh::Error::Password) => {
                return Err(Failure::new(
                    "it refused the password on its label: check it, or factory reset it if its password was changed",
                ));
            }
            Err(e) => return Err(e.failure("it couldn't be signed in to")),
        };
        self.pin = Some(shell.pin().to_string());
        if start != Start::MustChange {
            shell.close().await;
            return Err(Failure::new(
                "it didn't ask for a new password, so it isn't at its factory settings: factory reset it first",
            ));
        }
        self.shell = Some(shell);
        Ok(StepOutcome::default())
    }

    async fn set_password(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        self.password = Some(plan.admin_password.clone());
        let changed = self.shell()?.change_password(&plan.admin_password).await;
        if let Err(why) = changed {
            self.drop_shell().await;
            return Err(why);
        }
        // It may end the session once the change is taken: sign in again with the new one. Either
        // way that proves it took it.
        self.sign_in_again(self.at).await?;
        Ok(StepOutcome { reading: None, password_set: true, password_persists: true })
    }

    async fn inspect(&mut self) -> Result<StepOutcome, Failure> {
        let shell = self.shell()?;
        let version = cli::version(&shell.run("show version").await?)
            .ok_or_else(|| Failure::new("`show version` didn't name its model and firmware"))?;
        if model_of_hostname(&version.model, &all_models()) != Some(version.model.trim()) {
            return Err(Failure::new(format!("it says it is a {}, a model this driver doesn't know", version.model)));
        }
        tracing::info!("adopting a {} on firmware {}", version.model, version.firmware);
        let nebula = || Failure::new("it is managed from Nebula: remove it from Nebula, then factory reset it");
        let mode = cli::fields(&shell.run("show hybrid-mode").await?);
        if mode.get("mode").map(String::as_str) != Some("standalone") {
            return Err(nebula());
        }
        let claim = cli::fields(&shell.run("show nebula claim status").await?);
        if !claim.get("nebula claim reason").is_some_and(|r| r.starts_with("Not registered yet")) {
            return Err(nebula());
        }
        let netconf = cli::fields(&shell.run("show netconf status").await?);
        if !netconf.contains_key("active") {
            return Err(Failure::new("`show netconf status` didn't say whether it is on"));
        }
        let wizard = cli::fields(&shell.run("show wizard status").await?);
        let config = running(shell).await?;
        let management = cli::management(&shell.run("show manager vlan").await?)
            .ok_or_else(|| Failure::new("`show manager vlan` didn't tell its management VLAN"))?;
        factory(&config, wizard.get("wizard").map(String::as_str), &management)
            .map_err(|why| Failure::new(format!("it isn't at its factory settings ({why}): factory reset it first")))?;
        Ok(StepOutcome::default())
    }

    async fn cloud_off(&mut self) -> Result<StepOutcome, Failure> {
        let shell = self.shell()?;
        shell.run("netconf inactivate").await?;
        shell.run("manager ap ac-discovery disable").await?;
        let netconf = cli::fields(&shell.run("show netconf status").await?);
        if netconf.get("active").map(String::as_str) != Some("no") {
            return Err(Failure::new("cloud management is still on"));
        }
        Ok(StepOutcome::default())
    }

    async fn radios_off(&mut self) -> Result<StepOutcome, Failure> {
        let shell = self.shell()?;
        let config = running(shell).await?;
        for (slot, _) in config.slots() {
            wifi::slot_off(shell, &slot).await?;
        }
        let config = running(shell).await?;
        if let Some((slot, _)) = config.slots().into_iter().find(|(_, block)| block.has("activate")) {
            return Err(Failure::new(format!("its radio {slot} is still on")));
        }
        Ok(StepOutcome::default())
    }

    async fn login_off_the_internet(&mut self) -> Result<StepOutcome, Failure> {
        let shell = self.shell()?;
        shell.run(&format!("manager ap login-ip {LOGIN_ADDRESS}")).await?;
        let config = running(shell).await?;
        login_moved(&config).map_err(Failure::new)?;
        Ok(StepOutcome::default())
    }

    async fn management(&mut self, plan: &AdoptionPlan) -> Result<StepOutcome, Failure> {
        let vlan = plan.infrastructure_vlan;
        if !(2..=4094).contains(&vlan) {
            return Err(Failure::new(format!("VLAN {vlan} can't be its management VLAN")));
        }
        let shell = self.shell()?;
        let now = cli::management(&shell.run("show manager vlan").await?)
            .ok_or_else(|| Failure::new("`show manager vlan` didn't tell its management VLAN"))?;
        if !now.dhcp {
            return Err(Failure::new("its management address isn't by DHCP"));
        }
        // Its address goes with the VLAN: the session ends here.
        let said = shell.send_last(&format!("manager ap vlan vlan-id {vlan} tag")).await?;
        if let Some(why) = cli::refusal(&said) {
            return Err(Failure::new(format!("it refused its management VLAN: {why}")));
        }
        self.drop_shell().await;
        Ok(StepOutcome::default())
    }

    /// Its first-setup wizard has to be finished before a Wi-Fi client gets anywhere, and the
    /// router can't finish it yet: no lasting way to is known over its CLI, and its web UI's own
    /// wizard, the likely one, isn't captured. So this only reads it, and refuses an unfinished one
    /// before anything is saved, which restarts it without the adoption's changes.
    async fn wizard(&mut self, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        if self.shell.as_ref().is_none_or(|s| s.at != at) {
            self.sign_in_again(at).await?;
        }
        if !wizard_finished(self.shell()?).await? {
            return Err(Failure::new("its first-setup wizard isn't finished, which the router can't do yet"));
        }
        Ok(StepOutcome::default())
    }

    async fn save(&mut self, plan: &AdoptionPlan, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        if self.shell.as_ref().is_none_or(|s| s.at != at) {
            self.sign_in_again(at).await?;
        }
        let shell = self.shell()?;
        let management = cli::management(&shell.run("show manager vlan").await?)
            .ok_or_else(|| Failure::new("`show manager vlan` didn't tell its management VLAN"))?;
        if management != (cli::Management { vlan: plan.infrastructure_vlan, tagged: true, dhcp: true }) {
            return Err(Failure::new(format!("its management isn't on VLAN {} as set", plan.infrastructure_vlan)));
        }
        let netconf = cli::fields(&shell.run("show netconf status").await?);
        if netconf.get("active").map(String::as_str) != Some("no") {
            return Err(Failure::new("cloud management is on again"));
        }
        let config = running(shell).await?;
        login_moved(&config).map_err(Failure::new)?;
        if let Some((slot, _)) = config.slots().into_iter().find(|(_, block)| block.has("activate")) {
            return Err(Failure::new(format!("its radio {slot} is on again")));
        }
        shell.run("write").await?;
        Ok(StepOutcome::default())
    }
}

/// Whether its first-setup wizard is finished, as `show wizard status` tells (`wizard: set`).
///
/// Until it is, the unit keeps every Wi-Fi client in a walled garden whatever its networks say:
/// only ARP, DHCP and multicast pass, and every other packet gets its login page. `wizard has been
/// set` changes what this shows, but frees no client and doesn't outlast a restart, so the router
/// never sends it; `wizard: set` is what a finished wizard shows at the least, not proof of one.
async fn wizard_finished(shell: &mut Shell) -> Result<bool, Failure> {
    let status = cli::fields(&shell.run("show wizard status").await?);
    match status.get("wizard").map(String::as_str) {
        Some(wizard) => Ok(wizard == "set"),
        None => Err(Failure::new("`show wizard status` didn't tell whether its first-setup wizard is finished")),
    }
}

/// Whether its login page is at [`LOGIN_ADDRESS`], and if not, why not, for people.
pub fn login_moved(config: &Config) -> Result<(), String> {
    match config.starting("manager ap login-ip ").next() {
        Some(line) if line.head == format!("manager ap login-ip {LOGIN_ADDRESS}") => Ok(()),
        Some(line) => Err(format!(
            "Its login page catches Wi-Fi clients' traffic to {}.",
            line.head.trim_start_matches("manager ap login-ip ")
        )),
        None => Err("Its login page's address can't be told.".into()),
    }
}

/// Whether an adopted unit's running configuration is as the router keeps it, whatever the
/// household Wi-Fi is: its login page off the internet, and no radio that is on broadcasting a
/// network that does NAT.
pub fn settled(config: &Config) -> Result<(), String> {
    login_moved(config)?;
    wifi::nat_free(config)
}

/// Whether its running configuration, its wizard status and its management are as a unit at its
/// factory settings has them, and if not, why not.
pub fn factory(config: &Config, wizard: Option<&str>, management: &cli::Management) -> Result<(), String> {
    if !config.has("hybrid-mode standalone") {
        return Err("it isn't standalone".into());
    }
    if wizard != Some("default") {
        return Err("its Wi-Fi was set up".into());
    }
    if config.named("wlan-ssid-profile") != ["default"] || config.named("wlan-security-profile") != ["default"] {
        return Err("it has Wi-Fi networks of its own".into());
    }
    for (slot, block) in config.slots() {
        let profiles: Vec<&String> = block.body.iter().filter(|l| l.starts_with("ssid profile ")).collect();
        if profiles != ["ssid profile 1 default"] {
            return Err(format!("its radio {slot} has other networks"));
        }
    }
    if *management != (cli::Management { vlan: 1, tagged: false, dhcp: true }) {
        return Err("its management was moved".into());
    }
    Ok(())
}

#[async_trait::async_trait]
impl Session for Adopting {
    async fn run_step(&mut self, step_id: &str, plan: &AdoptionPlan, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        match step_id {
            "sign_in" => self.sign_in_with_label(plan).await,
            "password" => self.set_password(plan).await,
            "inspect" => self.inspect().await,
            "cloud" => self.cloud_off().await,
            "radios" => self.radios_off().await,
            "login" => self.login_off_the_internet().await,
            "management" => self.management(plan).await,
            "wizard" => self.wizard(at).await,
            "save" => self.save(plan, at).await,
            other => Err(Failure::new(format!("unknown step {other}"))),
        }
    }

    async fn answers(&mut self, at: Ipv4Addr, _plan: &AdoptionPlan) -> bool {
        self.sign_in_again(at).await.is_ok()
    }

    /// Restarts it, which drops every change not saved: it comes back with its saved settings,
    /// the factory's and the router's admin password. Where nothing was changed, nothing is done.
    async fn undo(&mut self, at: Ipv4Addr) -> bool {
        if self.password.is_none() {
            self.drop_shell().await;
            return true;
        }
        let mut places = vec![at];
        if !places.contains(&self.at) {
            places.push(self.at);
        }
        let signed_in = match self.shell.as_ref() {
            Some(shell) => shell.mode.is_some(),
            None => false,
        };
        if !signed_in {
            for place in places {
                if self.sign_in_again(place).await.is_ok() {
                    break;
                }
            }
        }
        let Some(shell) = self.shell.as_mut() else {
            tracing::warn!("the access point couldn't be signed in to, to restart it");
            return false;
        };
        let restarted = match shell.send_last("reboot").await {
            Ok(said) => cli::refusal(&said).is_none(),
            Err(_) => false,
        };
        self.drop_shell().await;
        restarted
    }

    fn recovery(&self, undone: bool) -> String {
        match (self.password.is_some(), undone) {
            (false, _) => "Nothing was changed on it.".into(),
            (true, true) => "Only its new admin password was saved: it restarted without the other changes. Factory \
                             reset it to adopt it again."
                .into(),
            (true, false) => "Its new admin password was saved, but it couldn't be restarted: power-cycle it, then \
                              factory reset it to adopt it again."
                .into(),
        }
    }

    async fn close(&mut self) {
        self.drop_shell().await;
    }

    fn pinned(&self) -> Option<String> {
        self.pin.clone()
    }
}
