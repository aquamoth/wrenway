//! The Zyxel NWA adoption driver (#251): an NWA50AX PRO on its standalone firmware, through its
//! CLI over SSH alone ([`ssh`]), its host key pinned at first contact.
//!
//! Recognised by the hostname it asks DHCP for, with nothing sent to it before Adopt. Adopt signs in
//! with the password on its label and answers the forced first password change with the router's
//! (which it saves at once), checks it is standalone and at its factory settings, then changes the
//! rest without saving: cloud management off, the factory Wi-Fi off, no login page for Wi-Fi
//! clients. Its management stays on the LAN untagged, as at its factory settings (#291): the firmware
//! has a single management VLAN, and tagged, it drops what comes back to its Wi-Fi untagged. Only once
//! the router reaches it there, its management still on the LAN, is it saved (`write`); a failure
//! before restarts it (`reboot`), which drops everything unsaved. The household Wi-Fi is reconciled
//! afterwards ([`wifi`]), onto the uplink's untagged LAN: the model has no RADIUS, so no group VLANs.
//!
//! **Try again** (#258) signs in over the pinned host key with the password the failed adoption set,
//! which it saved at once: the label sign-in and the password change are done then. Checked again
//! as at Adopt, but for its factory settings, each later change reads back from its CLI, and the
//! restart that undid them is no matter. One that refuses that password was reset, and starts over
//! with the password on its label; one that locks sign-in is tried again later.

pub mod cli;
pub mod ftp;
mod speed;
pub mod ssh;
pub mod wifi;

#[cfg(test)]
mod tests;

use std::{net::Ipv4Addr, path::Path};

use wrenway_adoption::{
    AdoptionPlan, Credentials, DeviceKind, Driver, DriverCheckFailure, DriverCheckReason, DriverManifest, DriverRead,
    Failure, FeatureSupport, FirmwareFile, FirmwareNews, FirmwareTrouble, HouseholdWifi, Internet, ItemReading,
    MacAuthSupport, ManagedOn, ModelPattern, ModelSpec, PortsSupport, Reach, ReadAuth, Recognised, Resumed, Session,
    Station, StepOutcome, StepSpec, Survey, Timing, WifiApplied, WifiCapabilities, http::Connector,
};

use crate::{
    cli::{Config, Mode},
    ssh::{Shell, Start},
};

/// The confirmed model, as `show version` names it.
pub const MODEL: &str = "NWA50AX PRO";
/// Its firmware tested on a real unit.
pub const CONFIRMED_FIRMWARE: &[&str] = &["V7.10(ACGE.4)", "V7.12(ACGE.1)"];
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
/// Removes its login address for Wi-Fi clients. While it has one (`manager ap login-ip`, set at the
/// factory, to any address), the unit holds every Wi-Fi client at its login page: no unicast DNS,
/// HTTP or HTTPS reaches the wire. Removed, clients are free at once; saved, it outlasts a restart.
/// `no manager ap login-ip` is a parse error: `no` goes after `manager ap`.
pub const NO_LOGIN_ADDRESS: &str = "manager ap no login-ip";
/// Its management as at its factory settings, and as the router keeps it (#291): VLAN 1, untagged,
/// its address by DHCP (`manager ap vlan vlan-id 1 untag`).
pub const ON_THE_LAN: cli::Management = cli::Management { vlan: 1, tagged: false, dhcp: true };

/// The adoption steps, in the order they run; the router's wait for it on the LAN comes between the
/// configuring steps and `save`.
fn steps() -> Vec<StepSpec> {
    vec![
        StepSpec::inspect("sign_in", "Sign in with the label password").reads_back(),
        StepSpec::configure("password", "Set admin password").reads_back().sets_password(),
        StepSpec::inspect("inspect", "Check settings").repeats(),
        StepSpec::configure("cloud", "Turn off cloud management").reads_back().repeats(),
        StepSpec::configure("radios", "Turn off the factory Wi-Fi").reads_back().repeats(),
        StepSpec::configure("login", "Let Wi-Fi clients through").reads_back(),
        StepSpec::commit("save", "Save settings").repeats(),
    ]
}

/// What the model can do of the household Wi-Fi: no RADIUS, so no group VLANs; no 802.11r, which
/// can leave its network open on this firmware (see the `wifi` module).
fn capabilities() -> WifiCapabilities {
    WifiCapabilities {
        group_vlans: FeatureSupport::Unsupported,
        fast_handover: FeatureSupport::Unsupported,
        restores_hand_edits: true,
        reads_clients: true,
        measures_coverage: false,
    }
}

/// The Zyxel NWA driver, its SSH reached on `ssh_port`.
pub struct ZyxelNwa {
    pub ssh_port: u16,
    pub timing: Timing,
}

impl ZyxelNwa {
    pub fn new(ssh_port: u16, timing: Timing) -> ZyxelNwa {
        ZyxelNwa { ssh_port, timing }
    }

    /// A shell signed in at `reach` with the router's `password`, over the pinned host key, at its
    /// first prompt.
    async fn signed_in(&self, reach: &Reach, password: &str) -> Result<Shell, ssh::Error> {
        let pin = reach.pin.as_deref().ok_or(ssh::Error::OtherPin)?;
        let (shell, start) =
            Shell::open(&reach.connector, reach.at, self.ssh_port, Some(pin), password, self.timing.answer).await?;
        if start != Start::Prompt(Mode::User) {
            shell.close().await;
            return Err(ssh::Error::NoAnswer("it didn't show its prompt after signing in".into()));
        }
        Ok(shell)
    }

    /// [`ZyxelNwa::signed_in`], in configuration mode.
    async fn configuring(&self, reach: &Reach, password: &str) -> Result<Shell, ssh::Error> {
        let mut shell = self.signed_in(reach, password).await?;
        to_config(&mut shell).await.map_err(|f| ssh::Error::NoAnswer(f.0))?;
        Ok(shell)
    }
}

/// Why signing in with the router's password failed: a refusal, where it is of the password.
fn sign_in_failed(e: ssh::Error) -> Failure {
    let failure = e.failure("couldn't sign in to it");
    match e {
        ssh::Error::Password | ssh::Error::Locked => Failure::refused(failure.0),
        _ => failure,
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
            // One port, its uplink: nothing on it to set.
            ports: PortsSupport::OnePort,
            // A single management VLAN: tagged, its Wi-Fi's untagged LAN traffic is dropped (#291).
            managed_on: ManagedOn::Lan,
            ..spec
        };
        let confirmed = ModelSpec::confirmed(ModelPattern::exact(MODEL), DeviceKind::AccessPoint, CONFIRMED_FIRMWARE);
        // Only where a real one was measured at its cable's speed: a slower sibling would tell its processor's.
        let mut models = vec![ModelSpec { speed_test: true, ..model(confirmed) }];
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
            // Locked by the router's own wrong tries alone: as refused (#296).
            Err(ssh::Error::Password | ssh::Error::Locked) => {
                let why = "It refuses the password the router gave it.".to_string();
                return DriverRead { reading: None, survey: None, auth: ReadAuth::Refused(why) };
            }
            Err(ssh::Error::NoAnswer(why)) => return DriverRead::no_answer(why),
        };
        let stations = shell.run("show wireless-hal station info").await;
        let version = shell.run("show version").await.ok().and_then(|answer| cli::version(&answer));
        shell.close().await;
        let reading = stations.ok().map(|answer| ItemReading {
            firmware: version.map(|v| v.firmware),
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
                let config = running(&mut shell).await;
                shell.close().await;
                let config = config.map_err(|f| DriverCheckFailure {
                    reason: DriverCheckReason::NoAnswer,
                    why: format!("Its settings couldn't be read: {f}."),
                })?;
                settled(&config).map_err(|why| DriverCheckFailure { reason: DriverCheckReason::SomethingElse, why })
            }
            Err(ssh::Error::OtherPin) => fail(
                DriverCheckReason::Pin,
                "It shows another host key than the access point that was adopted: replaced or reset?",
            ),
            // Locked by the router's own wrong tries alone: as refused (#296).
            Err(ssh::Error::Password | ssh::Error::Locked) => fail(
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
            label_refused: false,
            resumed: false,
        })
    }

    async fn configure_wifi(
        &self,
        reach: &Reach,
        password: &str,
        house: &HouseholdWifi,
    ) -> Result<Option<WifiApplied>, Failure> {
        if reach.pin.is_none() {
            return Err(Failure::new("no host key is kept for it"));
        }
        if password.is_empty() {
            return Err(Failure::new("no admin password is kept for it"));
        }
        let mut shell = match self.configuring(reach, password).await {
            Ok(shell) => shell,
            Err(ssh::Error::NoAnswer(_)) => return Ok(None),
            // Locked by the router's own wrong tries alone: as refused (#296).
            Err(e @ (ssh::Error::Password | ssh::Error::Locked)) => {
                return Err(Failure::refused(e.failure("couldn't sign in to it").0));
            }
            Err(e) => return Err(e.failure("couldn't sign in to it")),
        };
        let applied = wifi::reconcile(&mut shell, house).await;
        shell.close().await;
        Ok(Some(applied?))
    }

    async fn firmware_news(
        &self,
        _reach: &Reach,
        _creds: &Credentials,
        model: &str,
        running: Option<&str>,
        internet: &dyn Internet,
    ) -> Result<FirmwareNews, FirmwareTrouble> {
        let newer = match running {
            Some(running) => Some(wrenway_zyxel_downloads::newer(model, running, true, internet).await?),
            None => None,
        };
        Ok(FirmwareNews { running: running.map(str::to_string), newer })
    }

    async fn firmware_file(
        &self,
        _reach: &Reach,
        _creds: &Credentials,
        model: &str,
        version: &str,
        internet: &dyn Internet,
    ) -> Result<FirmwareFile, FirmwareTrouble> {
        wrenway_zyxel_downloads::file(model, version, internet).await
    }

    /// Over its own FTP server ([`ftp`]), turned on over its CLI for the while. Nothing is saved on
    /// it: the settings it keeps through the upgrade are the ones it had.
    async fn install_firmware(&self, reach: &Reach, creds: &Credentials, file: &Path) -> Result<(), Failure> {
        let password =
            creds.admin_password.as_deref().ok_or_else(|| Failure::new("no admin password is kept for it"))?;
        let (image, name) = wrenway_zyxel_downloads::image_in(file, "bin").await?;
        let mut shell = self.configuring(reach, password).await.map_err(sign_in_failed)?;
        let on = ftp::turn_on(&mut shell).await;
        shell.close().await;
        let (was, pin) = on?;
        let answer = self.timing.answer;
        let put = ftp::put(&reach.connector, reach.at, was.port, &pin, password, &image, &name, answer).await;
        if put.is_err() {
            match self.configuring(reach, password).await {
                Ok(mut shell) => {
                    if let Err(why) = ftp::put_back(&mut shell, &was).await {
                        tracing::warn!("the FTP server of the access point at {} was left on: {why}", reach.at);
                    }
                    shell.close().await;
                }
                Err(e) => tracing::warn!("the FTP server of the access point at {} was left on: {e:?}", reach.at),
            }
        }
        put
    }

    async fn serve_speed_test(&self, reach: &Reach, password: &str) -> Result<u16, Failure> {
        speed::serve(self, reach, password).await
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
    /// It refused the password on its label.
    label_refused: bool,
    /// Try again found it as the failed adoption left it: changed since its factory settings.
    resumed: bool,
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
                self.label_refused = true;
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

    /// Try again: signed in with the router's password, as a unit the failed adoption left keeps it.
    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        let pin = self.pin.clone().ok_or_else(|| Failure::new("no host key is kept for it"))?;
        let opened =
            Shell::open(&self.connector, self.at, self.port, Some(&pin), &plan.admin_password, self.timing.answer)
                .await;
        let (mut shell, start) = match opened {
            Ok(opened) => opened,
            // Back at the password on its label: reset.
            Err(ssh::Error::Password) => return Ok(Resumed::Reset),
            Err(ssh::Error::Locked) => return Ok(Resumed::NotNow { why: ssh::LOCKED.into() }),
            Err(e) => return Err(e.failure("it couldn't be signed in to")),
        };
        if start != Start::Prompt(Mode::User) {
            shell.close().await;
            return Err(Failure::new("it asked for a new password, as no unit the router set does"));
        }
        if let Err(why) = to_config(&mut shell).await {
            shell.close().await;
            return Err(why);
        }
        self.shell = Some(shell);
        self.password = Some(plan.admin_password.clone());
        self.resumed = true;
        Ok(Resumed::AsLeft { password: true })
    }

    /// Whether step `step` reads back as done, as Try again asks.
    async fn done(&mut self, step: &str) -> Result<bool, Failure> {
        let shell = self.shell()?;
        match step {
            // Signed in with the router's password: it took it, the label's no more.
            "sign_in" | "password" => Ok(true),
            "cloud" => {
                Ok(cli::fields(&shell.run("show netconf status").await?).get("active").map(String::as_str)
                    == Some("no"))
            }
            "radios" => Ok(!running(shell).await?.slots().into_iter().any(|(_, block)| block.has("activate"))),
            "login" => Ok(login_removed(&running(shell).await?).is_ok()),
            other => Err(Failure::new(format!("its step {other} can't be read back"))),
        }
    }

    async fn inspect(&mut self) -> Result<StepOutcome, Failure> {
        let resumed = self.resumed;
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
        // On Try again it was changed already, by the router: each change reads back on its own.
        if !resumed {
            factory(&config, wizard.get("status").map(String::as_str), &management).map_err(|why| {
                Failure::new(format!("it isn't at its factory settings ({why}): factory reset it first"))
            })?;
        }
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
        shell.run(NO_LOGIN_ADDRESS).await?;
        let config = running(shell).await?;
        login_removed(&config).map_err(Failure::new)?;
        Ok(StepOutcome::default())
    }

    async fn save(&mut self, at: Ipv4Addr) -> Result<StepOutcome, Failure> {
        if self.shell.as_ref().is_none_or(|s| s.at != at) {
            self.sign_in_again(at).await?;
        }
        let shell = self.shell()?;
        let management = cli::management(&shell.run("show manager vlan").await?)
            .ok_or_else(|| Failure::new("`show manager vlan` didn't tell its management VLAN"))?;
        if management != ON_THE_LAN {
            return Err(Failure::new("its management isn't on the LAN untagged"));
        }
        let netconf = cli::fields(&shell.run("show netconf status").await?);
        if netconf.get("active").map(String::as_str) != Some("no") {
            return Err(Failure::new("cloud management is on again"));
        }
        let config = running(shell).await?;
        login_removed(&config).map_err(Failure::new)?;
        if let Some((slot, _)) = config.slots().into_iter().find(|(_, block)| block.has("activate")) {
            return Err(Failure::new(format!("its radio {slot} is on again")));
        }
        shell.run("write").await?;
        Ok(StepOutcome::default())
    }
}

/// Whether it has no login address for Wi-Fi clients (see [`NO_LOGIN_ADDRESS`]), and if it has,
/// what that does, for people.
pub fn login_removed(config: &Config) -> Result<(), String> {
    match config.starting("manager ap login-ip").next() {
        None => Ok(()),
        Some(_) => Err("Clients are held at the access point's login page.".into()),
    }
}

/// Whether an adopted unit's running configuration is as the router keeps it, whatever the
/// household Wi-Fi is: no radio that is on broadcasting an open network, no login address holding
/// Wi-Fi clients, and no radio that is on broadcasting a network that does NAT.
pub fn settled(config: &Config) -> Result<(), String> {
    wifi::closed(config)?;
    login_removed(config)?;
    wifi::nat_free(config)
}

/// Whether its running configuration, the `status` of `show wizard status` and its management are
/// as a unit at its factory settings has them, and if not, why not. That `status` reads `default`
/// at the factory and after the forced password change, `hasWizProfile` once its web wizard made
/// profiles, and `notDefault` after other changes; its `wizard` field tells nothing the router needs.
pub fn factory(config: &Config, status: Option<&str>, management: &cli::Management) -> Result<(), String> {
    if !config.has("hybrid-mode standalone") {
        return Err("it isn't standalone".into());
    }
    if status != Some("default") {
        return Err("its settings were changed".into());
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
    if *management != ON_THE_LAN {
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
            "save" => self.save(at).await,
            other => Err(Failure::new(format!("unknown step {other}"))),
        }
    }

    async fn resume(&mut self, plan: &AdoptionPlan) -> Result<Resumed, Failure> {
        Adopting::resume(self, plan).await
    }

    async fn done(&mut self, step_id: &str, _plan: &AdoptionPlan, _at: Ipv4Addr) -> Result<bool, Failure> {
        Adopting::done(self, step_id).await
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
            (true, true) => {
                "Only its new admin password was saved: it restarted without the other changes. Try again.".into()
            }
            (true, false) => {
                "Its new admin password was saved, but it couldn't be restarted: power-cycle it, then try again.".into()
            }
        }
    }

    async fn close(&mut self) {
        self.drop_shell().await;
    }

    fn pinned(&self) -> Option<String> {
        self.pin.clone()
    }

    fn label_refused(&self) -> bool {
        self.label_refused
    }
}
