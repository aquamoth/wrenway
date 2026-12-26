//! The driver against the unit's captured CLI transcripts (`transcripts/`), and adopting the fake
//! unit (`wrenway-fakes`), which answers as those transcripts do.

use std::{net::Ipv4Addr, time::Duration};

use wrenway_adoption::{
    AdoptionPlan, Credentials, DeviceKind, Driver, DriverCheckReason, HouseholdWifi, Reach, ReadAuth, Resumed, Session,
    Timestamp, Timing,
};
use wrenway_fakes::zyxel_nwa::{Fault, Lockout, ZyxelNwa as Fake};

use crate::{
    MODEL, NO_LOGIN_ADDRESS, ZyxelNwa,
    cli::{self, Config, Mode},
    speed, ssh, wifi,
};

macro_rules! transcript {
    ($file:literal) => {
        include_str!(concat!("../transcripts/v7.10-acge.4/", $file))
    };
}

/// The captured session `$file` of a unit on `V7.12(ACGE.1)` (#255).
macro_rules! transcript_v712 {
    ($file:literal) => {
        include_str!(concat!("../transcripts/v7.12-acge.1/", $file))
    };
}

/// What `command` printed in `transcript`: the lines after it up to the next prompt.
fn answer(transcript: &str, command: &str) -> String {
    let mut lines = transcript.lines().skip_while(|l| l.trim() != command);
    assert!(lines.next().is_some(), "`{command}` isn't in the transcript");
    lines.take_while(|l| cli::prompt(l).is_none()).collect::<Vec<_>>().join("\n")
}

// --- The unit's CLI, as captured ---------------------------------------------------------------

#[test]
fn every_prompt_in_the_transcripts_is_told_and_its_mode_with_it() {
    assert_eq!(cli::prompt("Router>"), Some(Mode::User));
    assert_eq!(cli::prompt("Router#"), Some(Mode::Privileged));
    assert_eq!(cli::prompt("show version\nRouter(config)# "), Some(Mode::Config("config".into())));
    assert_eq!(cli::prompt("Router(config-wlan-ssid default)#"), Some(Mode::Config("config-wlan-ssid default".into())));
    assert_eq!(cli::prompt("Router(config-wlan-slot)#"), Some(Mode::Config("config-wlan-slot".into())));
    for text in [
        transcript!("privilege.txt"),
        transcript!("factory-network.txt"),
        transcript!("psk-and-radius.txt"),
        transcript!("reboot.txt"),
        transcript!("profile-help.txt"),
    ] {
        for line in text.lines().filter(|l| l.starts_with("Router") && !l.contains(' ') || l.starts_with("Router(")) {
            let line = line.split("# ").next().unwrap_or(line);
            let line = if line.ends_with('#') || line.ends_with('>') { line } else { continue };
            assert!(cli::prompt(line).is_some(), "{line:?} isn't taken for a prompt");
        }
    }
    // Answers that aren't prompts.
    assert_eq!(cli::prompt("model           : NWA50AX PRO"), None);
    assert_eq!(cli::prompt("New password:"), None);
    assert_eq!(cli::prompt("<1..4094>"), None);
    assert_eq!(cli::prompt("% EnterpriseWLAN is going to reboot!"), None);
}

#[test]
fn the_units_error_lines_are_refusals_and_its_notices_are_not() {
    let parse = answer(transcript!("factory-network.txt"), "show socket listen");
    assert!(cli::refusal(&parse).unwrap().contains("Parse error"), "{parse}");
    let privilege = answer(transcript!("privilege.txt"), "show running-config");
    assert_eq!(cli::refusal(&privilege).as_deref(), Some("% Insufficient privilege"));
    let apply = answer(transcript!("reset.txt"), "apply /conf/system-default.conf");
    assert_eq!(cli::refusal(&apply), None, "{apply}");
    let reboot = answer(transcript!("reboot.txt"), "reboot");
    assert_eq!(cli::refusal(&reboot), None, "{reboot}");
    let radio = answer(transcript!("psk-and-radius.txt"), "vlan-id 20");
    assert_eq!(cli::refusal(&radio), None, "{radio}");
}

#[test]
fn show_version_names_the_confirmed_model_and_firmware() {
    let version = cli::version(&answer(transcript!("factory-network.txt"), "show version")).unwrap();
    assert_eq!(version.model, MODEL);
    assert_eq!(version.firmware, "V7.10(ACGE.4)");
    let driver = ZyxelNwa::new(22, Timing::REAL);
    let manifest = driver.manifest();
    let spec = manifest.models.iter().find(|m| m.matches(&version.model)).unwrap();
    assert!(spec.tested_with(&version.firmware));
    assert_eq!(spec.kind, DeviceKind::AccessPoint);
    let wifi = spec.wifi.as_ref().unwrap();
    assert_eq!(wifi.group_vlans, wrenway_adoption::FeatureSupport::Unsupported);
    assert_eq!(wifi.fast_handover, wrenway_adoption::FeatureSupport::Unsupported, "802.11r can leave it open");
    assert!(manifest.asks_label_password && manifest.requires_pin && !manifest.probes_lan);
    assert!(manifest.factory_probes.is_empty(), "nothing is probed before Adopt");
    let sibling = manifest.models.iter().find(|m| m.matches("NWA90AX PRO")).unwrap();
    assert!(!sibling.tested_with("V7.10(ACGE.4)"));
    let ids: Vec<&str> = spec.steps.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["sign_in", "password", "inspect", "cloud", "radios", "login", "save"]);
    assert_eq!(spec.managed_on, wrenway_adoption::ManagedOn::Lan, "a single management VLAN (#291)");
    assert!(manifest.models.iter().all(|m| m.managed_on == wrenway_adoption::ManagedOn::Lan));
}

#[test]
fn its_management_and_status_answers_read_as_captured() {
    let network = transcript!("factory-network.txt");
    let management = cli::management(&answer(network, "show manager vlan")).unwrap();
    assert_eq!(management, cli::Management { vlan: 1, tagged: false, dhcp: true });
    assert_eq!(cli::fields(&answer(network, "show hybrid-mode"))["mode"], "standalone");
    assert_eq!(cli::fields(&answer(network, "show netconf status"))["active"], "yes");
    assert_eq!(cli::fields(&answer(network, "show wizard status"))["status"], "default");
    let claim = cli::fields(&answer(transcript!("before-reset.txt"), "show nebula claim status"));
    assert!(claim["nebula claim reason"].starts_with("Not registered yet"), "{claim:?}");
}

#[test]
fn its_wifi_clients_are_read_with_their_signal() {
    let listed = transcript!("psk-and-radius.txt").replace("MAC: REDACTED", "MAC: 02:00:00:00:00:30");
    let at = listed.find("index: 0").unwrap();
    let stations = cli::stations(&listed[at..listed[at..].find("Router").map_or(listed.len(), |n| at + n)]);
    assert_eq!(stations, [("02:00:00:00:00:30".to_string(), -36)]);
    assert!(cli::stations(&answer(transcript!("psk-and-radius.txt"), "show wireless-hal current channel")).is_empty());
}

#[test]
fn the_captured_factory_configuration_is_at_its_factory_settings_and_a_set_up_one_is_not() {
    let factory = Config::parse(&answer(transcript!("factory-running.txt"), "show running-config"));
    let management = cli::Management { vlan: 1, tagged: false, dhcp: true };
    assert_eq!(factory.slots().iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(), ["slot1", "slot2"]);
    assert_eq!(crate::factory(&factory, Some("default"), &management), Ok(()));
    // After the forced password change, before anything else: still at its factory settings.
    let changed = Config::parse(&answer(transcript!("before-reset.txt"), "show running-config"));
    assert_eq!(crate::factory(&changed, Some("default"), &management), Ok(()));
    assert!(crate::factory(&factory, Some("notDefault"), &management).is_err(), "changed since");
    assert!(crate::factory(&factory, Some("hasWizProfile"), &management).is_err(), "set up by its web wizard");
    let moved = cli::Management { vlan: 20, tagged: true, dhcp: true };
    assert!(crate::factory(&factory, Some("default"), &moved).is_err());
    // The trial's own profiles.
    let trial =
        Config::parse(&answer(transcript!("psk-and-radius.txt"), "show running-config [test profile sections]"));
    assert_eq!(trial.block("wlan-ssid-profile LabWiFi").unwrap().value("data-forward"), Some("localbridge"));
    assert_eq!(trial.block("wlan slot1").unwrap().value("ssid profile 1"), Some("LabWiFi"));
    assert!(trial.block("wlan slot1").unwrap().has("activate"));
    assert_eq!(wifi::nat_free(&trial), Ok(()), "the trial's network bridges onto the LAN");
    // The factory's own network does NAT, and both radios broadcast it.
    assert!(wifi::nat_free(&factory).unwrap_err().contains("default"));
    // A login address at the factory (scrubbed in the capture): Wi-Fi clients held.
    assert_eq!(crate::login_removed(&factory), Err("Clients are held at the access point's login page.".into()));
}

#[test]
fn every_command_the_driver_sends_is_one_the_units_help_or_transcripts_show() {
    let help = transcript!("command-help.txt");
    let profile = transcript!("profile-help.txt");
    let taken = transcript!("psk-and-radius.txt");
    let listed = |word: &str| help.lines().any(|l| l == word) || profile.lines().any(|l| l == word);
    for word in [
        "enable",
        "configure",
        "show",
        "write",
        "reboot",
        "netconf",
        "manager",
        "wlan",
        "wlan-ssid-profile",
        "wlan-security-profile",
    ] {
        assert!(listed(word), "{word} isn't in the help");
    }
    for word in ["mode", "wpa-psk", "exit", "ssid", "security", "data-forward", "vlan-id", "description"] {
        assert!(listed(word), "{word} isn't in the profiles' help");
    }
    assert!(help.contains("manager ap vlan vlan-id 1\ntag\nuntag"));
    assert_eq!(answer(transcript!("login-ip.txt"), NO_LOGIN_ADDRESS), "", "taken, as the lab saw");
    for line in
        ["mode wpa2", "data-forward localbridge", "vlan-id 1", "ssid profile 1 LabWiFi", "security LabPSK", "write"]
    {
        assert!(taken.lines().any(|l| l == line) || transcript!("reboot.txt").lines().any(|l| l == line), "{line}");
    }
}

#[test]
fn a_dhcp_hostname_names_its_model_or_nothing() {
    let driver = ZyxelNwa::new(22, Timing::REAL);
    let found = driver.recognise_hostname("NWA50AX-PRO").unwrap();
    assert_eq!((found.model.as_str(), found.kind, found.pin), (MODEL, DeviceKind::AccessPoint, None));
    assert_eq!(driver.recognise_hostname("nwa50ax_pro").unwrap().model, MODEL);
    assert_eq!(driver.recognise_hostname("NWA50AX-PRO-0A1B").unwrap().model, MODEL);
    assert_eq!(driver.recognise_hostname("NWA50AX").unwrap().model, "NWA50AX");
    assert_eq!(driver.recognise_hostname("NWA90AX-PRO").unwrap().model, "NWA90AX PRO");
    assert_eq!(driver.recognise_hostname("WAX620D-6E").unwrap().model, "WAX620D-6E");
    for other in ["tablet", "OpenWrt", "NWA", "wax-figure", "GS1900-10HP", ""] {
        assert!(driver.recognise_hostname(other).is_none(), "{other}");
    }
}

#[test]
fn a_wifi_name_goes_as_the_rest_of_its_line_and_a_password_as_one_word() {
    // The rest of the line, as the unit stores it: unquoted, quotes and backslashes its own.
    let ssid = Config::parse(&answer(transcript!("ssid.txt"), "show running-config [SSID section]"));
    assert_eq!(ssid.block("wlan-ssid-profile LabSSID").unwrap().value("ssid"), Some("Ww Test A"));
    for name in ["Copper Den", "say \"hi\"", "it's", "back\\slash", "Den; Loft | Attic!"] {
        assert_eq!(wifi::name_line(name).unwrap(), name);
    }
    for bad in ["", " lead", "trail ", "line\nbreak", "tab\there", "Den?", &"x".repeat(33)] {
        assert!(wifi::name_line(bad).is_err(), "{bad:?}");
    }
    assert_eq!(wifi::key_word("otter-maple-canyon-ember-4172").unwrap(), "otter-maple-canyon-ember-4172");
    for bad in ["with a space", "short", "why?-not-this-one"] {
        assert!(wifi::key_word(bad).is_err(), "{bad:?}");
    }
}

// --- Adopting the fake ---------------------------------------------------------------------------

const LABEL: &str = "label-on-the-unit";
const PASSWORD: &str = "k7m2p9q4w8x3c6v5";
const VLAN: u16 = 99;

fn timing() -> Timing {
    Timing { read_back: Duration::from_secs(2), poll: Duration::from_millis(20), answer: Duration::from_secs(2) }
}

fn plan() -> AdoptionPlan {
    AdoptionPlan {
        hardware_address: "02:00:00:00:00:51".into(),
        station: Ipv4Addr::new(192, 0, 2, 1),
        infrastructure_vlan: VLAN,
        vlans: vec![],
        port_roles: Default::default(),
        admin_password: PASSWORD.into(),
        snmp_community: None,
        started: Timestamp::UNIX_EPOCH,
        label_password: Some(LABEL.into()),
    }
}

/// A fake unit at its factory settings, served on the loopback: it, and a driver that reaches it.
async fn unit() -> (Fake, ZyxelNwa, Reach) {
    let fake = Fake::factory(LABEL, 7);
    serve(fake).await
}

async fn serve(fake: Fake) -> (Fake, ZyxelNwa, Reach) {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(fake.clone().serve(listener));
    (fake, ZyxelNwa::new(port, timing()), Reach::direct(Ipv4Addr::LOCALHOST))
}

const CONFIGURE: &[&str] = &["sign_in", "password", "inspect", "cloud", "radios", "login"];
const COMMIT: &[&str] = &["save"];

/// Runs `steps` in order: the first that fails, with why.
async fn run(session: &mut dyn Session, steps: &[&str], plan: &AdoptionPlan) -> Result<(), (String, String)> {
    for step in steps {
        session.run_step(step, plan, Ipv4Addr::LOCALHOST).await.map_err(|f| (step.to_string(), f.0))?;
    }
    Ok(())
}

fn creds(password: Option<&str>) -> Credentials {
    Credentials {
        trusted: true,
        admin_password: password.map(str::to_string),
        hardware_address: "02:00:00:00:00:51".into(),
        ..Credentials::default()
    }
}

/// An adopted fake: it, the driver, and the reach with the pin the adoption kept.
async fn adopted() -> (Fake, ZyxelNwa, Reach) {
    let (fake, driver, reach) = unit().await;
    let mut session = driver.session(&reach).await;
    run(session.as_mut(), CONFIGURE, &plan()).await.unwrap();
    assert!(session.answers(Ipv4Addr::LOCALHOST, &plan()).await);
    run(session.as_mut(), COMMIT, &plan()).await.unwrap();
    let pin = session.pinned();
    session.close().await;
    (fake, driver, Reach { pin, ..reach })
}

#[tokio::test]
async fn a_factory_unit_is_adopted_on_the_lan_untagged_and_saved_only_once_reached_there() {
    let (fake, driver, reach) = unit().await;
    let moved = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = moved.clone();
    fake.on_management(move |vlan| seen.lock().unwrap().push(vlan));
    let mut session = driver.session(&reach).await;

    let outcome = session.run_step("sign_in", &plan(), Ipv4Addr::LOCALHOST).await.unwrap();
    assert!(!outcome.password_set);
    assert_eq!(session.pinned(), Some(fake.pin()), "its host key, pinned at first contact");
    let outcome = session.run_step("password", &plan(), Ipv4Addr::LOCALHOST).await.unwrap();
    assert!(outcome.password_set && outcome.password_persists);
    assert_eq!(fake.password().as_deref(), Some(PASSWORD));
    run(session.as_mut(), &CONFIGURE[2..], &plan()).await.unwrap();
    assert!(moved.lock().unwrap().is_empty(), "its management never moved (#291)");
    assert!(!fake.saved(), "nothing but the password is saved before the router reaches it");
    assert!(fake.saved_config().contains("manager ap vlan vlan-id 1 untag"));

    assert!(session.answers(Ipv4Addr::LOCALHOST, &plan()).await);
    run(session.as_mut(), COMMIT, &plan()).await.unwrap();
    session.close().await;
    assert!(fake.saved());
    let saved = fake.saved_config();
    assert!(saved.contains("manager ap vlan vlan-id 1 untag"), "on the LAN untagged, as at the factory: {saved}");
    assert!(!fake.log().iter().any(|line| line.starts_with("manager ap vlan")), "no management VLAN sent");
    assert!(!saved.contains("manager ap login-ip"), "no login address holding Wi-Fi clients: {saved}");
    assert!(saved.contains("manager ap ac-discovery disable"), "{saved}");
    assert!(!fake.netconf(), "cloud management off");
    let config = Config::parse(&saved);
    assert!(config.slots().iter().all(|(_, b)| !b.has("activate")), "no Wi-Fi until the household's: {saved}");
    assert_eq!(fake.reboots(), 0);
    // Nothing it wasn't seen to take: every line typed is one of these.
    let allowed = [
        "show ",
        "netconf inactivate",
        "manager ap ac-discovery disable",
        "wlan slot",
        "no activate",
        "exit",
        NO_LOGIN_ADDRESS,
        "write",
        "configure terminal",
    ];
    for line in fake.log() {
        assert!(allowed.iter().any(|a| line.starts_with(a)), "{line}");
    }
}

#[tokio::test]
async fn a_unit_that_stays_at_its_prompt_after_the_password_change_is_adopted_too() {
    let fake = Fake::factory(LABEL, 7);
    fake.fail_at(Fault::StaysAfterPasswordChange);
    let (fake, driver, reach) = serve(fake).await;
    let mut session = driver.session(&reach).await;
    run(session.as_mut(), CONFIGURE, &plan()).await.unwrap();
    assert!(session.answers(Ipv4Addr::LOCALHOST, &plan()).await);
    run(session.as_mut(), COMMIT, &plan()).await.unwrap();
    assert!(fake.saved());
}

#[tokio::test]
async fn a_wrong_label_password_changes_nothing_and_nothing_is_undone() {
    let (fake, driver, reach) = unit().await;
    let mut session = driver.session(&reach).await;
    let wrong = AdoptionPlan { label_password: Some("not-the-label".into()), ..plan() };
    let failed = session.run_step("sign_in", &wrong, Ipv4Addr::LOCALHOST).await.unwrap_err();
    assert!(failed.0.contains("refused the password on its label"), "{failed}");
    assert!(session.label_refused());
    // One password, by one method: the unit offers two, and counts each toward its lockout.
    assert_eq!(fake.sign_ins(), 1);
    assert!(session.undo(Ipv4Addr::LOCALHOST).await);
    assert_eq!(session.recovery(true), "Nothing was changed on it.");
    assert_eq!((fake.password(), fake.reboots()), (None, 0));
    let missing = AdoptionPlan { label_password: None, ..plan() };
    assert!(session.run_step("sign_in", &missing, Ipv4Addr::LOCALHOST).await.is_err());
}

#[test]
fn the_units_lockout_is_told_by_what_the_lab_saw() {
    let lockout = transcript!("lockout.txt");
    assert!(lockout.lines().any(|l| l == ssh::NOT_ALLOWED));
    assert_eq!(ssh::NOT_ALLOWED, wrenway_fakes::zyxel_nwa::NOT_ALLOWED);
    assert!(lockout.contains("Authentications that can continue: publickey\n"), "password sign-in withdrawn");
}

/// Signs in to `fake` with the password on its label `label`: how it failed, and whether the
/// session counts the label as refused.
async fn sign_in_with(driver: &ZyxelNwa, reach: &Reach, label: &str) -> Result<(), (String, bool)> {
    let mut session = driver.session(reach).await;
    let plan = AdoptionPlan { label_password: Some(label.into()), ..plan() };
    let signed_in = session.run_step("sign_in", &plan, Ipv4Addr::LOCALHOST).await;
    let refused = session.label_refused();
    session.close().await;
    signed_in.map(|_| ()).map_err(|f| (f.0, refused))
}

#[tokio::test]
async fn a_unit_that_locked_sign_in_says_so_either_way_and_no_password_counts_as_refused() {
    for how in [Lockout::Banner, Lockout::PublicKeyOnly] {
        let (fake, driver, reach) = unit().await;
        fake.lock_out(Some(how));
        let (why, refused) = sign_in_with(&driver, &reach, LABEL).await.unwrap_err();
        assert_eq!(why, ssh::LOCKED, "{how:?}");
        assert!(!refused, "{how:?}: the label wasn't refused, the unit was locked");
        assert_eq!((fake.password(), fake.reboots(), fake.log().len()), (None, 0, 0));
        // Its lockout over, the same password signs in.
        fake.lock_out(None);
        assert!(sign_in_with(&driver, &reach, LABEL).await.is_ok(), "{how:?}");
    }
}

#[tokio::test]
async fn the_wrong_password_that_locks_the_unit_counts_as_its_lockout_not_as_refused() {
    let (fake, driver, reach) = unit().await;
    fake.locks_after(2, Lockout::Banner);
    // Refused while sign-in by password is still offered: refused.
    assert!(sign_in_with(&driver, &reach, "first-guess").await.unwrap_err().1);
    // The refusal that locks it leaves sign-in by public key alone: its lockout.
    let (why, refused) = sign_in_with(&driver, &reach, "second-guess").await.unwrap_err();
    assert_eq!((why.as_str(), refused), (ssh::LOCKED, false));
    // A new connection meanwhile gets its line instead of a banner, and tries no password.
    let (why, refused) = sign_in_with(&driver, &reach, LABEL).await.unwrap_err();
    assert_eq!((why.as_str(), refused), (ssh::LOCKED, false));
    assert_eq!(fake.sign_ins(), 2);
    // Read with the router's password meanwhile: refused, since only the router's own wrong tries
    // lock it (#296).
    let read = driver.read(&Reach { pin: Some(fake.pin()), ..reach.clone() }, &creds(Some(PASSWORD))).await;
    assert!(matches!(read.auth, ReadAuth::Refused(_)), "{:?}", read.auth);
}

#[tokio::test]
async fn a_unit_set_up_by_hand_with_its_password_changed_is_refused_at_its_sign_in_before_any_change() {
    // As the lab's second unit: offered (nothing tells it apart before Adopt), yet set up by hand.
    let fake = Fake::factory(LABEL, 7);
    fake.password_changed_by_hand("changed-by-hand");
    fake.set_up_already();
    let (fake, driver, reach) = serve(fake).await;
    assert_eq!(driver.read(&reach, &creds(None)).await.auth, ReadAuth::Factory, "deferred: asked nothing");
    assert!(fake.log().is_empty());
    let mut session = driver.session(&reach).await;
    let (at, failed) = run(session.as_mut(), CONFIGURE, &plan()).await.unwrap_err();
    assert_eq!(at, "sign_in");
    assert!(failed.contains("refused the password on its label"), "{failed}");
    assert!(session.label_refused(), "the core refuses this password again at once");
    assert!(session.undo(Ipv4Addr::LOCALHOST).await);
    assert_eq!(session.recovery(true), "Nothing was changed on it.");
    assert_eq!((fake.log().len(), fake.reboots(), fake.password().as_deref()), (0, 0, Some("changed-by-hand")));
}

#[tokio::test]
async fn a_unit_that_doesnt_ask_for_a_new_password_isnt_at_its_factory_settings() {
    let (fake, driver, reach) = adopted().await;
    let mut session = driver.session(&Reach { pin: None, ..reach }).await;
    let as_label = AdoptionPlan { label_password: Some(PASSWORD.into()), ..plan() };
    let failed = session.run_step("sign_in", &as_label, Ipv4Addr::LOCALHOST).await.unwrap_err();
    assert!(failed.0.contains("factory reset it first"), "{failed}");
    assert_eq!(fake.reboots(), 0);
}

/// Adopting `fake` fails at `step`, why containing `why`; then it is restarted, back at its saved
/// settings: the factory's, with the router's password.
async fn fails_and_restarts(fake: Fake, step: &str, why: &str) {
    let (fake, driver, reach) = serve(fake).await;
    let mut session = driver.session(&reach).await;
    let (at, failed) = run(session.as_mut(), CONFIGURE, &plan()).await.unwrap_err();
    assert_eq!(at, step, "{failed}");
    assert!(failed.contains(why), "{failed}");
    assert!(session.undo(Ipv4Addr::LOCALHOST).await);
    assert!(session.recovery(true).starts_with("Only its new admin password was saved"));
    assert_eq!(fake.reboots(), 1);
    assert!(fake.saved(), "nothing unsaved is left");
    assert_eq!(fake.password().as_deref(), Some(PASSWORD), "the router's password, which it saved at once");
    assert!(fake.netconf(), "cloud management as it was");
    assert!(fake.running_config().contains("manager ap vlan vlan-id 1 untag"));
}

#[tokio::test]
async fn a_unit_in_nebula_is_refused_before_any_change_but_its_password_and_restarted() {
    let fake = Fake::factory(LABEL, 7);
    fake.in_nebula();
    fails_and_restarts(fake, "inspect", "remove it from Nebula, then factory reset it").await;
}

#[tokio::test]
async fn a_unit_set_up_already_is_refused_before_any_change_but_its_password() {
    let fake = Fake::factory(LABEL, 7);
    fake.set_up_already();
    fails_and_restarts(fake, "inspect", "factory reset it first").await;
}

#[tokio::test]
async fn a_refused_change_restarts_it_which_drops_everything_unsaved() {
    let fake = Fake::factory(LABEL, 7);
    fake.fail_at(Fault::Refuse(NO_LOGIN_ADDRESS.into()));
    fails_and_restarts(fake, "login", "Parse error").await;
}

#[tokio::test]
async fn a_unit_the_router_no_longer_reaches_must_be_power_cycled() {
    let (fake, driver, reach) = unit().await;
    let mut session = driver.session(&reach).await;
    run(session.as_mut(), CONFIGURE, &plan()).await.unwrap();
    fake.fail_at(Fault::Unreached);
    assert!(!session.answers(Ipv4Addr::LOCALHOST, &plan()).await);
    assert!(!session.undo(Ipv4Addr::LOCALHOST).await);
    assert!(session.recovery(false).contains("power-cycle it"));
    assert!(!fake.saved(), "nothing saved: a power cycle brings back its saved settings");
}

#[tokio::test]
async fn an_adopted_unit_is_read_and_checked_over_its_pinned_host_key_alone() {
    let (fake, driver, reach) = adopted().await;
    fake.stations(&[("02:00:00:00:00:30", -48)]);
    let read = driver.read(&reach, &creds(Some(PASSWORD))).await;
    assert_eq!(read.auth, ReadAuth::Own);
    let stations = read.reading.unwrap().stations;
    assert_eq!((stations[0].hardware_address.as_str(), stations[0].signal_dbm), ("02:00:00:00:00:30", -48));
    assert_eq!(driver.check(&reach, &creds(Some(PASSWORD))).await, Ok(()));

    let wrong = driver.check(&reach, &creds(Some("another-password"))).await.unwrap_err();
    assert_eq!(wrong.reason, DriverCheckReason::Password);
    // A login address set again by hand, whatever it is: told by its check.
    fake.by_hand(&["manager ap login-ip 192.0.2.99"]);
    let held = driver.check(&reach, &creds(Some(PASSWORD))).await.unwrap_err();
    assert_eq!(
        (held.reason, held.why.as_str()),
        (DriverCheckReason::SomethingElse, "Clients are held at the access point's login page.")
    );
    fake.by_hand(&[NO_LOGIN_ADDRESS]);
    assert_eq!(driver.check(&reach, &creds(Some(PASSWORD))).await, Ok(()));

    // Another unit at its address: another host key, and nothing sent.
    let other_key = Reach { pin: Some(Fake::factory(LABEL, 8).pin()), ..reach.clone() };
    let refused = driver.check(&other_key, &creds(Some(PASSWORD))).await.unwrap_err();
    assert_eq!(refused.reason, DriverCheckReason::Pin);
    assert_eq!(driver.read(&other_key, &creds(Some(PASSWORD))).await.auth, ReadAuth::OtherPin);
}

/// Reset, or locked by the router's wrong tries alone, it refused the kept password (#296): read,
/// checked and its Wi-Fi set, each tells so, whatever words it gives.
#[tokio::test]
async fn an_adopted_unit_reset_or_locked_refuses_the_kept_password_on_every_sign_in() {
    let (fake, driver, reach) = adopted().await;
    fake.factory_reset();
    for _ in 0..2 {
        assert!(matches!(driver.read(&reach, &creds(Some(PASSWORD))).await.auth, ReadAuth::Refused(_)));
        let checked = driver.check(&reach, &creds(Some(PASSWORD))).await.unwrap_err();
        assert_eq!(checked.reason, DriverCheckReason::Password);
        assert!(driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap_err().was_refused());
        // Then locked, as after too many wrong passwords.
        fake.lock_out(Some(Lockout::Banner));
    }
    // A Wi-Fi it can't take is no refusal.
    let (fake, driver, reach) = adopted().await;
    fake.fail_at(wrenway_fakes::zyxel_nwa::Fault::Refuse("ssid".into()));
    assert!(!driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap_err().was_refused());
}

#[tokio::test]
async fn before_adoption_nothing_is_sent_to_it() {
    let (fake, driver, reach) = unit().await;
    let read = driver.read(&reach, &creds(None)).await;
    assert_eq!(read.auth, ReadAuth::Factory);
    assert!(read.survey.unwrap().deferred);
    assert!(fake.log().is_empty() && fake.password().is_none());
}

fn house(active: bool) -> HouseholdWifi {
    HouseholdWifi {
        name: "Copper Den".into(),
        password: "otter-maple-canyon-ember-4172".into(),
        active,
        group_vlans: vec![10, 20],
        radius: None,
        stations: vec![],
        default_vlan: Some(20),
        moved_stations: vec![],
    }
}

#[tokio::test]
async fn the_household_wifi_waits_for_activate_then_goes_onto_the_untagged_lan_secured_without_802_11r() {
    let (fake, driver, reach) = adopted().await;
    let applied = driver.configure_wifi(&reach, PASSWORD, &house(false)).await.unwrap().unwrap();
    assert!(!applied.changed, "off already, as its adoption left it");

    let applied = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    assert!(applied.changed && !applied.fast_handover && !applied.group_vlans);
    assert!(fake.saved(), "saved once set");
    let config = Config::parse(&fake.running_config());
    let ssid = config.block("wlan-ssid-profile wrenway").unwrap();
    assert_eq!(ssid.value("ssid"), Some("Copper Den"));
    assert_eq!(ssid.value("data-forward"), Some("localbridge"));
    assert_eq!(ssid.value("vlan-id"), Some("1"));
    let security = config.block("wlan-security-profile wrenway").unwrap();
    assert_eq!(security.value("mode"), Some("wpa2"));
    assert!(security.value("encrypted-wpa-psk").is_some());
    assert!(wifi::secured(security) && wifi::closed(&config).is_ok());
    let log = fake.log();
    assert!(!log.iter().any(|l| l.starts_with("dot11r")), "never 802.11r: {log:?}");
    // In the security profile, `mode wpa2` and `wpa-psk` come last.
    let at = log.iter().position(|l| l == "wlan-security-profile wrenway").unwrap();
    let profile: Vec<&str> = log[at + 1..].iter().map(String::as_str).take_while(|l| *l != "exit").collect();
    assert_eq!(profile, ["mode wpa2", "wpa-psk otter-maple-canyon-ember-4172"]);
    for (_, slot) in config.slots() {
        assert!(slot.has("activate") && slot.value("ssid profile 1") == Some("wrenway"));
    }
    assert_eq!(wifi::nat_free(&config), Ok(()));
    assert!(fake.log().iter().any(|l| l == "ssid Copper Den"), "the name as the rest of the line, unquoted");
    assert!(!fake.running_config().contains('"'), "no quote in its name");

    let again = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    assert!(!again.changed, "nothing to do");

    // Deactivated again: the radios go off.
    let off = driver.configure_wifi(&reach, PASSWORD, &house(false)).await.unwrap().unwrap();
    assert!(off.changed);
    assert!(Config::parse(&fake.saved_config()).slots().iter().all(|(_, b)| !b.has("activate")));
}

#[tokio::test]
async fn hand_edits_are_put_back_the_wifi_password_too() {
    let (fake, driver, reach) = adopted().await;
    driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    for edit in [
        &["wlan-ssid-profile wrenway", "ssid Elsewhere", "exit"][..],
        &["wlan-ssid-profile wrenway", "data-forward nat", "exit"],
        &["wlan-security-profile wrenway", "wpa-psk another-password-1", "exit"],
        &["wlan-security-profile wrenway", "mode none", "exit"],
        &["wlan slot2", "no activate", "exit"],
        &["manager ap login-ip 192.0.2.99"],
    ] {
        fake.by_hand(edit);
        let applied = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
        assert!(applied.changed, "{edit:?} put back");
        let config = Config::parse(&fake.saved_config());
        assert!(
            wifi::differs(
                &config,
                &wifi::Wanted {
                    name: "Copper Den".into(),
                    password: "otter-maple-canyon-ember-4172".into(),
                    active: true,
                }
            )
            .slots
            .is_empty()
        );
        assert_eq!(crate::settled(&config), Ok(()), "{edit:?}");
        let again = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
        assert!(!again.changed, "{edit:?} stays put back");
    }
    // A network added by hand on a radio is refused, not removed.
    fake.by_hand(&["wlan slot1", "ssid profile 2 default", "exit"]);
    let refused = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap_err();
    assert!(refused.0.contains("another network, default"), "{refused}");
}

#[tokio::test]
async fn leaving_a_radio_or_profile_waits_long_for_its_prompt_through_the_units_setup_lines() {
    let (fake, driver, reach) = adopted().await;
    // Its prompt comes well after the usual time to answer, between `Setup …` lines, and one more
    // after it, as the lab's units did while reconfiguring their radios.
    fake.fail_at(Fault::SlowRadios(1200));
    let impatient = ZyxelNwa::new(driver.ssh_port, Timing { answer: Duration::from_millis(500), ..timing() });
    let applied = impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    assert!(applied.changed);
    let config = Config::parse(&fake.running_config());
    assert!(config.slots().iter().all(|(_, b)| b.has("activate")));
    assert!(!impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap().changed, "read as set");
    assert_eq!(impatient.check(&reach, &creds(Some(PASSWORD))).await, Ok(()));
}

#[tokio::test]
async fn entering_a_radio_waits_long_for_its_prompt_through_the_units_setup_lines() {
    let (fake, driver, reach) = adopted().await;
    // Its prompt after `wlan slot2` comes well after the usual time to answer, between `Setup …`
    // lines, as a lab unit's did right after it came back (#286).
    fake.fail_at(Fault::SlowToEnter("wlan slot2".into(), 1200));
    let impatient = ZyxelNwa::new(driver.ssh_port, Timing { answer: Duration::from_millis(500), ..timing() });
    let applied = impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    assert!(applied.changed);
    assert!(fake.log().iter().any(|l| l == "wlan slot2"), "entered slowly");
    let config = Config::parse(&fake.running_config());
    assert!(config.slots().iter().all(|(_, b)| b.has("activate")));
    assert!(!impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap().changed, "read as set");
}

#[tokio::test]
async fn reading_its_running_configuration_waits_longer_than_other_commands_and_a_missed_answer_fails() {
    let (fake, driver, reach) = adopted().await;
    // Busy with its radios, its prompt after `show running-config` comes after the usual time to
    // answer, within three times it (#297).
    fake.fail_at(Fault::SlowToEnter("show running-config".into(), 1200));
    let impatient = ZyxelNwa::new(driver.ssh_port, Timing { answer: Duration::from_millis(500), ..timing() });
    assert!(impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap().changed);
    fake.heal();
    // One it misses fails once the longer wait is over, and the next try is answered.
    fake.fail_at(Fault::Misses("show running-config".into(), 1));
    let started = std::time::Instant::now();
    let missed = impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap_err();
    assert!(missed.0.contains("`show running-config` got no answer"), "{missed}");
    assert!(!missed.was_refused());
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(!impatient.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap().changed, "read as set");
}

#[test]
fn only_entering_or_leaving_a_radio_or_profile_gets_the_long_wait() {
    let config = Mode::Config("config".into());
    let slot = Mode::Config("config-wlan-slot".into());
    for command in ["wlan slot2", "wlan-ssid-profile wrenway", "wlan-security-profile wrenway"] {
        assert!(ssh::reconfigures(command, Some(&config)), "{command}");
    }
    assert!(ssh::reconfigures("exit", Some(&slot)));
    for (command, mode) in [
        ("exit", &config),
        ("show wlan-security-profile wrenway", &config),
        ("ssid profile 1 wrenway", &slot),
        ("activate", &slot),
        ("write", &config),
        ("show running-config", &config),
    ] {
        assert!(!ssh::reconfigures(command, Some(mode)), "{command}");
    }
    // A read whose answer is long waits longer than the usual time, shorter than a reconfiguring one.
    for command in ["show running-config", "show wireless-hal station info"] {
        assert!(ssh::answers_long(command), "{command}");
    }
    for command in ["show version", "show netconf status", "write", "wlan slot2"] {
        assert!(!ssh::answers_long(command), "{command}");
    }
}

#[test]
fn the_units_setup_lines_are_no_answer_before_or_after_a_prompt() {
    let setup = "Setup 5G 11AX HE160 channel 44";
    let text = format!("exit\n{setup}\n{setup}\nRouter(config)# \n{setup}\n");
    let plain = cli::without_notices(&text);
    assert_eq!(cli::prompt(&plain), Some(Mode::Config("config".into())));
    assert_eq!(cli::answer_of("exit", &plain), "");
    assert_eq!(cli::without_notices("show version\nmodel : X\n"), "show version\nmodel : X\n", "nothing else dropped");
}

#[tokio::test]
async fn a_profile_that_lost_wpa2_while_show_still_says_wpa2_is_told_open_and_secured_again() {
    let (fake, driver, reach) = adopted().await;
    driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    assert_eq!(driver.check(&reach, &creds(Some(PASSWORD))).await, Ok(()));
    // As both lab units after 802.11r and a restart: `mode wpa2` gone, beaconing open.
    fake.lose_security("wrenway");
    assert!(fake.shows("show wlan-security-profile wrenway").contains("Security: wpa2"), "what it shows misleads");
    let open = driver.check(&reach, &creds(Some(PASSWORD))).await.unwrap_err();
    assert_eq!(
        (open.reason, open.why.as_str()),
        (DriverCheckReason::SomethingElse, "The household Wi-Fi is open: anyone nearby can join.")
    );
    let asked = fake.log().iter().filter(|l| l.starts_with("show wlan-security-profile")).count();
    assert_eq!(asked, 1, "the test's own: the driver never asks it");
    // The Wi-Fi sync sends `mode wpa2` and `wpa-psk` again, which brings it back.
    let applied = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    assert!(applied.changed);
    assert_eq!(driver.check(&reach, &creds(Some(PASSWORD))).await, Ok(()));
    assert!(Config::parse(&fake.saved_config()).block("wlan-security-profile wrenway").unwrap().has("mode wpa2"));
}

#[tokio::test]
async fn an_open_network_the_router_cant_secure_is_taken_off_the_air() {
    let (fake, driver, reach) = adopted().await;
    driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap().unwrap();
    fake.lose_security("wrenway");
    fake.fail_at(Fault::Refuse("wpa-psk".into()));
    let failed = driver.configure_wifi(&reach, PASSWORD, &house(true)).await.unwrap_err();
    assert!(failed.0.contains("radios were turned off"), "{failed}");
    for config in [fake.running_config(), fake.saved_config()] {
        assert!(Config::parse(&config).slots().iter().all(|(_, b)| !b.has("activate")), "{config}");
    }
    assert_eq!(driver.check(&reach, &creds(Some(PASSWORD))).await, Ok(()), "nothing open on the air");
}

#[tokio::test]
async fn a_wifi_name_is_set_as_it_is_and_one_its_cli_cant_take_is_refused_before_anything_changes() {
    let (fake, driver, reach) = adopted().await;
    let odd = HouseholdWifi { name: "Den?".into(), ..house(true) };
    let quoted = HouseholdWifi { name: "The \"Den\" \\ Loft".into(), ..house(true) };
    assert!(driver.configure_wifi(&reach, PASSWORD, &quoted).await.unwrap().unwrap().changed);
    let config = Config::parse(&fake.running_config());
    assert_eq!(config.block("wlan-ssid-profile wrenway").unwrap().value("ssid"), Some("The \"Den\" \\ Loft"));
    assert!(!driver.configure_wifi(&reach, PASSWORD, &quoted).await.unwrap().unwrap().changed, "read back as set");
    let before = fake.running_config();
    let refused = driver.configure_wifi(&reach, PASSWORD, &odd).await.unwrap_err();
    assert!(refused.0.contains("Wi-Fi name"), "{refused}");
    assert_eq!(fake.running_config(), before, "nothing changed");
}

#[tokio::test]
async fn an_unreachable_unit_is_no_answer_for_its_wifi() {
    let driver = ZyxelNwa::new(1, timing());
    let reach = Reach { pin: Some("SHA256:x".into()), ..Reach::direct(Ipv4Addr::LOCALHOST) };
    assert_eq!(driver.configure_wifi(&reach, PASSWORD, &house(true)).await, Ok(None));
}

// --- Try again (#258) ----------------------------------------------------------------------------

/// A session of `driver` that Try again signs in with at `reach`, over the host key pinned for it.
async fn resumed(driver: &ZyxelNwa, reach: &Reach, fake: &Fake) -> (Box<dyn Session>, Result<Resumed, String>) {
    let mut session = driver.session(&Reach { pin: Some(fake.pin()), ..reach.clone() }).await;
    let found = session.resume(&plan()).await.map_err(|f| f.0);
    (session, found)
}

#[tokio::test]
async fn tried_again_where_its_wait_ended_it_signs_in_with_the_kept_password_and_skips_every_change_it_finds() {
    // Every change made, and not reached in time: nothing undone yet.
    let (fake, driver, reach) = unit().await;
    let mut session = driver.session(&reach).await;
    run(session.as_mut(), CONFIGURE, &plan()).await.unwrap();
    session.close().await;
    let sign_ins = fake.sign_ins();

    let (mut session, found) = resumed(&driver, &reach, &fake).await;
    assert_eq!(found, Ok(Resumed::AsLeft { password: true }));
    assert_eq!(fake.sign_ins(), sign_ins + 1, "once, with the router's password");
    for step in ["sign_in", "password", "cloud", "radios", "login"] {
        assert_eq!(session.done(step, &plan(), Ipv4Addr::LOCALHOST).await, Ok(true), "{step}");
    }
    // Checked again, though not at its factory settings any more.
    run(session.as_mut(), &["inspect"], &plan()).await.unwrap();
    assert!(session.answers(Ipv4Addr::LOCALHOST, &plan()).await);
    run(session.as_mut(), COMMIT, &plan()).await.unwrap();
    assert!(fake.saved());
    assert!(!fake.log().iter().any(|line| line.contains(LABEL)), "its label's password never sent again");
}

#[tokio::test]
async fn tried_again_after_its_restart_it_runs_again_what_the_restart_dropped() {
    let (fake, driver, reach) = unit().await;
    let mut session = driver.session(&reach).await;
    run(session.as_mut(), CONFIGURE, &plan()).await.unwrap();
    session.close().await;
    // Power-cycled, as its failure said: back with its saved settings, the router's password among them.
    fake.by_hand(&["reboot"]);

    let (mut session, found) = resumed(&driver, &reach, &fake).await;
    assert_eq!(found, Ok(Resumed::AsLeft { password: true }));
    assert_eq!(session.done("password", &plan(), Ipv4Addr::LOCALHOST).await, Ok(true));
    for step in ["cloud", "radios", "login"] {
        assert_eq!(session.done(step, &plan(), Ipv4Addr::LOCALHOST).await, Ok(false), "{step}: dropped");
    }
}

#[tokio::test]
async fn tried_again_with_its_management_moved_off_the_lan_by_hand_it_isnt_saved() {
    let (fake, driver, reach) = unit().await;
    let mut session = driver.session(&reach).await;
    run(session.as_mut(), CONFIGURE, &plan()).await.unwrap();
    session.close().await;
    fake.by_hand(&["manager ap vlan vlan-id 50 tag"]);

    let (mut session, found) = resumed(&driver, &reach, &fake).await;
    assert_eq!(found, Ok(Resumed::AsLeft { password: true }));
    assert_eq!(session.done("login", &plan(), Ipv4Addr::LOCALHOST).await, Ok(true));
    let (at, failed) = run(session.as_mut(), COMMIT, &plan()).await.unwrap_err();
    assert_eq!(at, "save");
    assert!(failed.contains("isn't on the LAN untagged"), "{failed}");
    assert!(!fake.saved());
}

#[tokio::test]
async fn tried_again_a_locked_unit_is_tried_later_and_a_reset_one_starts_over_with_its_label() {
    let (fake, driver, reach) = adopted().await;
    fake.lock_out(Some(Lockout::Banner));
    let (_, found) = resumed(&driver, &reach, &fake).await;
    assert_eq!(found, Ok(Resumed::NotNow { why: ssh::LOCKED.into() }));

    // A factory reset brings back the password on its label: the router's is refused.
    let (fake, driver, reach) = unit().await;
    let (mut session, found) = resumed(&driver, &reach, &fake).await;
    assert_eq!(found, Ok(Resumed::Reset));
    run(session.as_mut(), &CONFIGURE[..3], &plan()).await.unwrap();
    assert_eq!(fake.password().as_deref(), Some(PASSWORD));
}

#[test]
fn on_v7_12_its_factory_settings_and_an_adopted_unit_read_as_on_v7_10() {
    let adopted = transcript_v712!("adopted.txt");
    let version = cli::version(&answer(adopted, "show version")).unwrap();
    assert_eq!((version.model.as_str(), version.firmware.as_str()), (MODEL, "V7.12(ACGE.1)"));
    let manifest = ZyxelNwa::new(22, Timing::REAL).manifest();
    let spec = manifest.models.iter().find(|m| m.matches(&version.model)).unwrap();
    assert!(spec.tested_with(&version.firmware));

    // Its factory configuration is V7.10's, line for line.
    let factory = answer(transcript_v712!("factory-running.txt"), "show running-config");
    assert_eq!(factory, answer(transcript!("factory-running.txt"), "show running-config"));
    let management = cli::Management { vlan: 1, tagged: false, dhcp: true };
    assert_eq!(crate::factory(&Config::parse(&factory), Some("default"), &management), Ok(()));

    // Adopted by the router: cloud management off, managed on the LAN untagged, the household
    // Wi-Fi secured and bridged on both radios, and no login address.
    assert_eq!(cli::fields(&answer(adopted, "show hybrid-mode"))["mode"], "standalone");
    assert_eq!(cli::fields(&answer(adopted, "show netconf status"))["active"], "no");
    assert_eq!(cli::management(&answer(adopted, "show manager vlan")), Some(management));
    let running = Config::parse(&answer(adopted, "show running-config"));
    assert_eq!(crate::settled(&running), Ok(()));
    assert_eq!(running.block("wlan-ssid-profile wrenway").unwrap().value("data-forward"), Some("localbridge"));
    assert!(running.slots().iter().all(|(_, slot)| slot.has("activate") && slot.has("ssid profile 1 wrenway")));
}

// --- Newer firmware (#416) ----------------------------------------------------------------------

/// Zyxel's zip with the image of `holds`, in a folder of its own.
fn zyxels_file(holds: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let makers = wrenway_fakes::makers::Makers::in_folder(&folder.path().join("makers")).unwrap();
    makers.zyxel_holding(MODEL, "V7.12(ACGE.1)", "October 22, 2026", holds).unwrap();
    let published = folder.path().join("makers/download.zyxel.com/NWA50AX_PRO/firmware");
    let zip = std::fs::read_dir(published).unwrap().next().unwrap().unwrap().path();
    let file = folder.path().join("firmware");
    std::fs::rename(zip, &file).unwrap();
    (folder, file)
}

/// Reads it until it answers: it, back from its restart.
async fn back(driver: &ZyxelNwa, reach: &Reach) -> wrenway_adoption::DriverRead {
    for _ in 0..200 {
        let read = driver.read(reach, &creds(Some(PASSWORD))).await;
        if read.reading.is_some() {
            return read;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("it never came back");
}

#[tokio::test]
async fn an_adopted_unit_takes_zyxels_image_over_ftp_with_tls_and_keeps_its_password() {
    let (fake, driver, reach) = adopted().await;
    let (_folder, file) = zyxels_file("V7.12(ACGE.1)");
    driver.install_firmware(&reach, &creds(Some(PASSWORD)), &file).await.unwrap();
    let read = back(&driver, &reach).await;
    assert_eq!(read.reading.unwrap().firmware.as_deref(), Some("V7.12(ACGE.1)"));
    assert!(!fake.ftp_on(), "its restart turned the server off again");
}

#[tokio::test]
async fn an_image_is_taken_whole_by_a_unit_that_reads_it_long_after_it_was_sent() {
    let (fake, driver, reach) = adopted().await;
    let (_folder, file) = zyxels_file("V7.12(ACGE.1)");
    fake.fail_at(Fault::SlowToTake(200));
    driver.install_firmware(&reach, &creds(Some(PASSWORD)), &file).await.unwrap();
    let read = back(&driver, &reach).await;
    assert_eq!(read.reading.unwrap().firmware.as_deref(), Some("V7.12(ACGE.1)"));
}

#[tokio::test]
async fn an_image_the_unit_refuses_leaves_it_as_it_was_with_its_ftp_server_off() {
    let (fake, driver, reach) = adopted().await;
    let before = fake.version();
    let (_folder, file) = zyxels_file("V7.12(ACGE.1)");
    fake.fail_at(Fault::RefusesImage);
    let refused = driver.install_firmware(&reach, &creds(Some(PASSWORD)), &file).await.unwrap_err();
    assert!(refused.0.contains("refused the image"), "{refused}");
    assert!(!fake.ftp_on(), "turned off again");
    assert_eq!(fake.version(), before);

    std::fs::write(&file, b"<html>not a zip</html>").unwrap();
    let refused = driver.install_firmware(&reach, &creds(Some(PASSWORD)), &file).await.unwrap_err();
    assert!(refused.0.contains("couldn't be unpacked"), "{refused}");
    let wrong = driver.install_firmware(&reach, &creds(Some("not-its-password")), &file).await;
    assert!(wrong.is_err());
}

// --- Speed tests (#417) -------------------------------------------------------------------------

#[test]
fn its_iperf_server_says_what_the_driver_waits_for() {
    let captured = transcript_v712!("iperf.txt");
    let started = captured.find(&format!("Router# {}", speed::SERVER)).unwrap();
    let (stands, ran) = (captured.find(speed::STANDS).unwrap(), captured.find(speed::RAN).unwrap());
    let run = captured.find("0.00-4.00").unwrap();
    assert!(started < stands && stands < run && run < ran, "it stands, runs, then takes the next");
    assert!(captured[ran..].contains(speed::TAKEN));
    assert!(captured.contains("Router(config)# iperf server\n% (after 'terminal'): Parse error"), "not there");
}

#[tokio::test]
async fn an_adopted_unit_serves_each_direction_of_a_speed_test_in_a_session_of_its_own() {
    let (fake, driver, reach) = adopted().await;
    let manifest = driver.manifest();
    let measured: Vec<_> = manifest.models.iter().filter(|m| m.speed_test).collect();
    assert!(measured.len() == 1 && measured[0].matches(MODEL), "only the model that was measured");

    assert_eq!(driver.serve_speed_test(&reach, PASSWORD).await.unwrap(), 5201);
    assert!(fake.iperf_stands());
    // The second waits for the first one's run to end, and its session with it.
    assert_eq!(driver.serve_speed_test(&reach, PASSWORD).await.unwrap(), 5201);
    assert_eq!(fake.iperf_starts(), 2);
    for _ in 0..200 {
        if !fake.iperf_stands() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!fake.iperf_stands(), "gone once its run is over");
    assert!(fake.saved(), "nothing on it changed");
}

#[tokio::test]
async fn a_unit_that_cant_serve_a_speed_test_says_why() {
    let (fake, driver, reach) = adopted().await;
    fake.fail_at(Fault::Refuse("iperf".into()));
    let refused = driver.serve_speed_test(&reach, PASSWORD).await.unwrap_err();
    assert!(refused.0.contains("`iperf server` didn't start: % (after 'iperf'): Parse error"), "{refused}");
    assert!(driver.serve_speed_test(&reach, "not-its-password").await.is_err());
}
