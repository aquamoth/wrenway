//! The engine's tests: the household's Wi-Fi.

use super::groups::rename_group;
use super::*;
use crate::resources::{AnomalyKind, BuiltInRadio};

/// An engine that heard the switch `hall-switch` (`02:00:00:00:00:15`) and the access point
/// `attic-ap` (`02:00:00:00:00:16`), both reached by cable, so trusted (#203), which brought the
/// Wi-Fi in, with the admin password saved, and the access point as clients see it.
pub(super) async fn with_an_access_point() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    let (engine, mock, _) =
        hearing(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    hear(&engine, 21).await;
    hear(&engine, 22).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    let access_point = found_items(&engine).into_iter().find(|i| i.spec.name == "attic-ap").unwrap();
    (engine, mock, access_point)
}

/// A capable radio of the box's own, as its handshake tells: two networks at once, fast handover.
pub(super) fn capable_radio() -> Option<BuiltInRadio> {
    Some(BuiltInRadio { one_network: false, fast_handover: true })
}

/// A radio of the box's own that serves one network at a time, with no fast handover, as a Raspberry
/// Pi's does.
pub(super) fn one_network_radio() -> Option<BuiltInRadio> {
    Some(BuiltInRadio { one_network: true, fast_handover: false })
}

/// An engine on a box whose own radio serves one network at a time, with the admin password saved,
/// before Activate.
async fn on_a_one_network_radio() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = connected_engine().await;
    mock.set_radio(true, false);
    engine.handshake_has_radio(one_network_radio());
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    (engine, mock)
}

pub(super) fn wifi_patch(name: Option<&str>, password: Option<&str>) -> WifiSpecPatch {
    WifiSpecPatch {
        name: name.map(Into::into),
        password: password.map(Into::into),
        country: None,
        on_screen: None,
        on_router: None,
    }
}

#[tokio::test]
pub(super) async fn with_no_trusted_access_point_there_is_no_wifi_and_the_wizard_has_no_wifi_step() {
    let (engine, _mock, _) = hearing(vec![answering(21, 2, false, "hall-switch")]).await;
    hear(&engine, 21).await;
    assert_eq!(found_items(&engine)[0].spec.trusted, Some(true), "trusted by cable");
    engine.save_password(PASSWORD, None, None).await.unwrap();

    assert_eq!(engine.wifi().unwrap(), None, "a switch serves no Wi-Fi");
    assert!(!engine.setup().unwrap().status.steps.contains(&Step::Wifi));
    let Err(Error::Refused(refusal)) = engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await else {
        panic!("refused")
    };
    assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_wifi"));
    let Err(Error::Refused(refusal)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Wifi) }) else {
        panic!("refused")
    };
    assert_eq!(refusal.code(), "no_wifi");
}

#[tokio::test]
pub(super) async fn the_first_access_point_found_by_cable_brings_in_the_wifi_with_a_suggestion_and_the_wizard_its_step()
{
    let (engine, _mock, _) =
        hearing(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    hear(&engine, 21).await;
    let mut live = engine.subscribe();

    hear(&engine, 22).await;

    let access_point = found_items(&engine).into_iter().find(|i| i.spec.name == "attic-ap").unwrap();
    assert_eq!(access_point.spec.trusted, Some(true), "trusted by cable, with no change (#203)");
    let wifi = engine.wifi().unwrap().expect("the Wi-Fi is in");
    assert_eq!(wifi.status.access_points, std::slice::from_ref(&access_point.id));
    let suggested = &wifi.spec;
    assert_eq!(wifi_patch(Some(&suggested.name), Some(&suggested.password)).apply_to(suggested), Ok(suggested.clone()));
    let setup = engine.setup().unwrap();
    assert_eq!(
        setup.status.steps,
        [Step::Welcome, Step::Check, Step::Password, Step::Scan, Step::Wifi, Step::Devices, Step::Ready]
    );
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Wifi(Some(wifi.clone()))), "clients hear the Wi-Fi: {heard:?}");
    assert!(heard.contains(&Changed::Setup(setup)), "and the wizard's new step: {heard:?}");
    // Saved once: every read shows the same suggestion (a restart too: the API tests).
    assert_eq!(engine.wifi().unwrap(), Some(wifi));
}

#[tokio::test]
pub(super) async fn once_the_wifi_is_in_it_stays_with_its_step_and_its_suggestion_through_the_black_hole_and_back() {
    let (engine, _mock, access_point) = with_an_access_point().await;
    let trust = infrastructure_patch(None, None, Some(true));
    engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
    let spec = engine.wifi().unwrap().unwrap().spec;
    let mut live = engine.subscribe();

    let holed = infrastructure_patch(None, Some(true), None);
    engine.update_infrastructure(&access_point.id, &holed, None).await.unwrap();

    let wifi = engine.wifi().unwrap().unwrap();
    assert_eq!((&wifi.spec, wifi.status.access_points.len()), (&spec, 0), "it serves nobody now, and stays");
    assert!(engine.setup().unwrap().status.steps.contains(&Step::Wifi));
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Wifi(Some(wifi))), "clients hear which access points serve it");
    assert!(!heard.iter().any(|changed| matches!(changed, Changed::Setup(_))), "the steps stay as they were");

    engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, Some(false), None), None).await.unwrap();
    assert_eq!(engine.wifi().unwrap().unwrap().spec, spec, "the suggestion is made once");
}

#[tokio::test]
pub(super) async fn the_wifi_is_renamed_and_given_a_new_password_and_clients_hear_it() {
    let (engine, mock, access_point) = with_an_access_point().await;
    engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    let calls = mock.calls().len();
    let mut live = engine.subscribe();

    let changed = engine.update_wifi(&wifi_patch(Some(" Attic Loft "), Some("my own words here")), None).await.unwrap();

    assert_eq!(
        changed.spec,
        state::WifiSpec {
            name: "Attic Loft".into(),
            password: "my own words here".into(),
            country: None,
            on_screen: true,
            on_router: true
        }
    );
    assert_eq!(engine.wifi().unwrap(), Some(changed.clone()));
    assert_eq!(live.try_recv().unwrap(), Changed::Wifi(Some(changed.clone())));
    assert_eq!(mock.calls().len(), calls, "the router can't change an access point set up by hand");
    let same = engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await.unwrap();
    assert_eq!(same, changed);
    assert!(live.try_recv().is_err(), "a change that changes nothing is not announced");
    let Err(Error::Refused(refusal)) = engine.update_wifi(&wifi_patch(None, Some("short")), None).await else {
        panic!("refused")
    };
    assert_eq!(refusal.code(), "invalid_wifi_password");
    assert_eq!(engine.wifi().unwrap(), Some(changed));
}

#[tokio::test]
pub(super) async fn after_activate_a_change_to_the_wifi_is_a_revision_that_never_says_the_password() {
    let (engine, _mock, access_point) = with_an_access_point().await;
    engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    engine.activate(root()).await.unwrap();

    engine.update_wifi(&wifi_patch(Some("Attic Loft"), Some("secret words here")), root()).await.unwrap();
    engine.update_wifi(&wifi_patch(None, Some("other secret words")), root()).await.unwrap();

    assert_eq!(
        summaries(&engine),
        ["Activated", "Renamed the Wi-Fi to \"Attic Loft\" and changed its password", "Changed the Wi-Fi password"]
    );
    let preview = engine
        .preview(&changeset(serde_json::json!([{ "op": "update_wifi", "spec": { "name": "Cellar" } }])), None)
        .await
        .unwrap();
    let [Difference::Wifi { before: Some(before), after: Some(after) }] = preview.status.diff.as_slice() else {
        panic!("{:?}", preview.status.diff)
    };
    assert_eq!((before.spec.name.as_str(), after.spec.name.as_str()), ("Attic Loft", "Cellar"));
    assert_eq!(preview.status.summary.as_deref(), Some("Renamed the Wi-Fi to \"Cellar\""));
    assert!(preview.status.risky);
}

#[tokio::test]
async fn unconfirmed_activation_on_the_router_radio_restores_setup_and_can_be_retried() {
    let (engine, mock) = connected_engine().await;
    engine.handshake_has_radio(capable_radio());
    engine.connected(mock, BOX.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();
    engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await.unwrap();
    let setup = engine.setup().unwrap();
    let wifi = engine.wifi().unwrap();
    let first = engine.activate(root()).await.unwrap();
    assert_eq!(first.id, RevisionId(1));
    let pending = engine.confirm_window().unwrap().unwrap();
    assert_eq!(pending.id, first.id);
    assert_eq!(engine.revisions().unwrap().len(), 1);
    engine.check_window(first.status.made_at + ACTIVATE_WITHIN).unwrap();
    assert_eq!(engine.setup().unwrap(), setup);
    assert_eq!(engine.wifi().unwrap(), wifi);
    assert!(engine.revisions().unwrap().is_empty());
    let retry = engine.activate(root()).await.unwrap();
    assert_ne!(retry.id, first.id);
    engine.confirm(retry.id, retry.id, root()).await.unwrap();
    assert!(engine.activated().unwrap());
    assert!(engine.confirm_window().unwrap().is_none());
}

#[tokio::test]
async fn a_radio_that_serves_one_network_serves_the_setup_wifi_and_says_what_it_can_do() {
    let (engine, mock) = on_a_one_network_radio().await;

    assert_eq!(mock.wifi(), Some(None), "the setup Wi-Fi, before Activate");
    let wifi = engine.wifi().unwrap().expect("its radio brings the Wi-Fi in");
    assert_eq!(wifi.status.access_points, [crate::wiring::appliance()]);
    assert_eq!(wifi.status.built_in, one_network_radio());
}

#[tokio::test]
async fn on_a_radio_that_serves_one_network_activate_brings_up_the_household_wifi_and_is_confirmed() {
    let (engine, mock) = on_a_one_network_radio().await;
    let name = engine.wifi().unwrap().unwrap().spec.name;

    let activated = engine.activate(root()).await.unwrap();

    assert_eq!(mock.wifi(), Some(Some(name)), "the household's Wi-Fi in place of the setup Wi-Fi");
    let window = engine.confirm_window().unwrap().expect("it may cut off the device that activated");
    assert_eq!(window.id, activated.id);
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
    assert!(engine.confirm_window().unwrap().is_none());
    clock_at(&engine, &mock, "2030-01-01T00:05:00Z").await;
    assert!(engine.activated().unwrap(), "confirmed, it stays");
    assert!(engine.anomalies().unwrap().is_empty());
}

#[tokio::test]
async fn on_a_radio_that_serves_one_network_an_unconfirmed_activate_brings_the_setup_wifi_back_and_can_be_tried_again()
{
    let (engine, mock) = on_a_one_network_radio().await;
    let (setup, wifi) = (engine.setup().unwrap(), engine.wifi().unwrap());
    let first = engine.activate(root()).await.unwrap();
    assert_eq!(mock.wifi(), Some(Some(wifi.as_ref().unwrap().spec.name.clone())));
    let window = engine.confirm_window().unwrap().expect("open");
    assert_eq!(window.status.confirm_seconds, 390, "time to join the household Wi-Fi by hand");

    // A change that joins the window, and a reading of the clock, leave it its 6½ minutes.
    engine.update_group(&GroupId::home(), &rename_group("Family"), root(), None).await.unwrap();
    clock_at(&engine, &mock, "2030-01-01T00:01:30Z").await;
    assert!(engine.activated().unwrap(), "after the 90 seconds of other changes, it is still pending");
    assert_eq!(
        engine.confirm_window().unwrap().expect("open").status.deadline.0.timestamp(),
        "2030-01-01T00:06:30Z".parse().unwrap()
    );

    clock_at(&engine, &mock, "2030-01-01T00:06:30Z").await;

    assert_eq!(mock.wifi(), Some(None), "the setup Wi-Fi is back");
    assert!(!engine.activated().unwrap());
    assert_eq!((engine.setup().unwrap(), engine.wifi().unwrap()), (setup, wifi), "with the settings kept");
    assert!(engine.revisions().unwrap().is_empty());
    let notice = engine.revert_notice().expect("the revert says so");
    assert_eq!(
        (notice.status.summary.as_str(), notice.status.wifi_refused, notice.status.confirm_seconds),
        ("Activated, Renamed access group \"Home\" to \"Family\"", None, 390)
    );
    let retry = engine.activate(root()).await.unwrap();
    assert_ne!(retry.id, first.id);
    engine.confirm(retry.id, retry.id, root()).await.unwrap();
    assert!(engine.activated().unwrap());
}

/// The Wi-Fi's state in a revision from before the box had any, as from before it had a radio.
async fn with_a_revision_from_before_the_wifi() -> (Arc<Engine>, Arc<MockHal>, RevisionId) {
    let (engine, mock) = on_a_one_network_radio().await;
    let activated = engine.activate(root()).await.unwrap();
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
    let (before, older) = {
        let mut store = engine.store();
        let now = store.state().unwrap();
        let made_at = activated.status.made_at;
        let made =
            |summary: &str| RevisionStatus { made_at, made_by: None, summary: summary.into(), same_as_now: true };
        let without = state::State { wifi: None, ..now.clone() };
        let older = store.save_revision(&without, &made("Without Wi-Fi"), WindowAfter::Unchanged).unwrap();
        store.save_revision(&now, &made("With Wi-Fi"), WindowAfter::Unchanged).unwrap();
        (now, older.id)
    };
    assert!(before.wifi.is_some());
    // Something else changed since, so there is something to roll back.
    engine.update_group(&GroupId::home(), &rename_group("Family"), root(), None).await.unwrap();
    (engine, mock, older)
}

#[tokio::test]
async fn a_rollback_to_before_the_wifi_keeps_the_household_wifi_and_never_opens_the_setup_wifi() {
    let (engine, mock, older) = with_a_revision_from_before_the_wifi().await;
    let household = engine.wifi().unwrap().unwrap().spec;

    engine.roll_back(older, root(), None).await.unwrap();

    assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home", "rolled back");
    assert_eq!(engine.wifi().unwrap().unwrap().spec, household);
    assert_eq!(mock.wifi(), Some(Some(household.name)));
}

#[tokio::test]
async fn an_activated_box_with_no_household_wifi_hands_its_radio_nothing_rather_than_the_setup_wifi() {
    let (engine, mock) = on_a_one_network_radio().await;
    let activated = engine.activate(root()).await.unwrap();
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
    let without = state::State { wifi: None, ..engine.store().state().unwrap() };
    engine.store().save_state(&without).unwrap();
    let handed = mock.calls().len();

    // Handed everything afresh, with no Wi-Fi in the state.
    let mut conn = engine.connection.lock().await;
    conn.handed = None;
    hand_over(&mut conn, engine.handing().unwrap()).await.unwrap();

    let calls = mock.calls().split_off(handed);
    assert!(calls.iter().any(|c| matches!(c, Call::ApplyNetworks(..))), "{calls:?}");
    assert!(!calls.iter().any(|c| matches!(c, Call::ApplyWifi(..))), "{calls:?}");
}

#[tokio::test]
async fn a_radio_that_refuses_the_household_wifi_is_an_anomaly_and_the_revert_of_activate_says_what_it_refused() {
    let (engine, mock) = on_a_one_network_radio().await;
    mock.set_refusing_wifi(Some("ACS: Unable to collect survey data"));
    let mut live = engine.subscribe();

    let activated = engine.activate(root()).await.unwrap();

    let anomalies = engine.anomalies().unwrap();
    let [refused] = anomalies.as_slice() else { panic!("{anomalies:?}") };
    assert_eq!(refused.status.kind, AnomalyKind::WifiRefused);
    assert_eq!(refused.status.on.item, crate::wiring::appliance());
    assert_eq!(refused.status.why, "The built-in Wi-Fi didn't start: ACS: Unable to collect survey data.");
    assert_eq!(refused.status.keep, None, "a fault");
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Anomalies(anomalies.clone())), "clients hear it: {heard:?}");
    let Err(Error::Refused(refusal)) = engine.confirm(activated.id, activated.id, root()).await else {
        panic!("nobody confirms a change the HAL hasn't taken")
    };
    assert_eq!(refusal.code(), "applying");

    clock_at(&engine, &mock, "2030-01-01T00:06:30Z").await;

    assert!(!engine.activated().unwrap());
    assert_eq!(mock.wifi(), Some(None), "the setup Wi-Fi is back");
    let notice = engine.revert_notice().expect("the revert says so");
    assert_eq!(notice.status.wifi_refused.as_deref(), Some("ACS: Unable to collect survey data"));
    assert!(engine.anomalies().unwrap().is_empty(), "the radio took the setup Wi-Fi");

    // Once the radio takes it, Activate holds.
    mock.set_refusing_wifi(None);
    let retry = engine.activate(root()).await.unwrap();
    engine.confirm(retry.id, retry.id, root()).await.unwrap();
    assert!(engine.activated().unwrap());
    assert!(engine.anomalies().unwrap().is_empty());
}

#[tokio::test]
async fn a_capable_radio_says_so_and_serves_the_setup_pair_as_before() {
    let (engine, mock) = connected_engine().await;
    mock.set_radio(true, true);
    engine.handshake_has_radio(capable_radio());
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

    assert_eq!(mock.wifi(), Some(None), "the setup Wi-Fi");
    assert_eq!(engine.wifi().unwrap().unwrap().status.built_in, capable_radio());
}

/// A change to the country the box is in, as a client sends it.
fn country(code: &str) -> WifiSpecPatch {
    WifiSpecPatch { country: Some(code.into()), ..WifiSpecPatch::default() }
}

#[tokio::test]
async fn the_time_zone_suggests_the_country_and_the_one_answered_goes_to_the_radio_with_the_household_wifi() {
    let (engine, mock) = connected_engine().await;
    mock.set_radio(true, false);
    engine.handshake_has_radio(one_network_radio());
    engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
    engine.save_password(PASSWORD, Some("America/Santiago"), None).await.unwrap();
    let wifi = engine.wifi().unwrap().unwrap();
    assert_eq!((wifi.spec.country, wifi.status.suggested_country.as_deref()), (None, Some("CL")));

    let answered = engine.update_wifi(&country("CL"), None).await.unwrap();

    assert_eq!(answered.spec.country.as_deref(), Some("CL"));
    assert_eq!(mock.wifi_country(), Some(None), "the setup Wi-Fi follows no country");
    let activated = engine.activate(root()).await.unwrap();
    assert_eq!(mock.wifi_country(), Some(Some("CL".into())), "the household's follows the one answered");
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
}

#[tokio::test]
async fn without_an_answer_the_household_wifi_goes_to_the_radio_with_no_country() {
    let (engine, mock) = on_a_one_network_radio().await;

    let activated = engine.activate(root()).await.unwrap();

    assert_eq!(mock.wifi(), Some(Some(engine.wifi().unwrap().unwrap().spec.name)));
    assert_eq!(mock.wifi_country(), Some(None));
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
}

#[tokio::test]
async fn after_activate_a_new_country_is_a_revision_handed_to_the_radio_and_unconfirmed_it_reverts() {
    let (engine, mock) = on_a_one_network_radio().await;
    let activated = engine.activate(root()).await.unwrap();
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
    clock_at(&engine, &mock, "2030-01-01T00:05:00Z").await;
    let calls = mock.calls().len();

    let changed = engine.update_wifi(&country("KE"), root()).await.unwrap();

    assert_eq!(changed.spec.country.as_deref(), Some("KE"));
    assert_eq!(summaries(&engine).last().map(String::as_str), Some("Set the country to Kenya"));
    assert_eq!(mock.wifi_country(), Some(Some("KE".into())), "handed to the radio at once");
    let handed: Vec<Call> =
        mock.calls().split_off(calls).into_iter().filter(|c| !matches!(c, Call::Now | Call::ApplyAlarm(_))).collect();
    assert!(matches!(handed.as_slice(), [Call::ApplyWifi(..)]), "no area but the radio's: {handed:?}");
    assert!(engine.confirm_window().unwrap().is_some(), "the radio restarts, perhaps on another band");
    let both = WifiSpecPatch { name: Some("Attic Loft".into()), ..country("NZ") };
    assert_eq!(
        engine.update_wifi(&both, root()).await.unwrap().spec,
        state::WifiSpec { country: Some("NZ".into()), name: "Attic Loft".into(), ..changed.spec.clone() }
    );
    assert_eq!(
        summaries(&engine).last().map(String::as_str),
        Some("Renamed the Wi-Fi to \"Attic Loft\" and set its country to New Zealand")
    );

    clock_at(&engine, &mock, "2030-01-01T00:06:30Z").await;

    assert_eq!(engine.wifi().unwrap().unwrap().spec.country, None, "unconfirmed, it reverts");
    assert_eq!(mock.wifi_country(), Some(None));
    let Err(Error::Refused(refusal)) = engine.update_wifi(&country("XX"), root()).await else { panic!("refused") };
    assert_eq!(refusal.code(), "unknown_country");
}

#[tokio::test]
async fn a_box_with_one_port_and_a_radio_has_the_wifi_step_and_no_your_network_step() {
    let (engine, mock) = connected_engine().await;
    mock.set_radio(true, false);
    engine.handshake_has_radio(one_network_radio());
    engine.is_on_box(crate::configuration::Origin { id: "board".into(), model: String::new(), ports: vec![1] });
    engine.connected(mock.clone(), vec![1]).await.unwrap();
    engine.save_password(PASSWORD, None, None).await.unwrap();

    let setup = engine.setup().unwrap();

    assert_eq!(
        setup.status.steps,
        [Step::Welcome, Step::Check, Step::Password, Step::Wifi, Step::Devices, Step::Ready]
    );
    let Err(Error::Refused(refusal)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Scan) }) else {
        panic!("refused")
    };
    assert_eq!(refusal.code(), "no_lan_ports");
    assert_eq!(engine.update_setup(&SetupSpecPatch { step: Some(Step::Wifi) }).unwrap().spec.step, Step::Wifi);
}

/// Whether the box's screen shows the Wi-Fi, as a client sends it.
fn on_screen(on: bool) -> WifiSpecPatch {
    WifiSpecPatch { on_screen: Some(on), ..WifiSpecPatch::default() }
}

#[tokio::test]
async fn the_screen_shows_the_setup_wifi_then_the_households_and_the_owner_takes_it_off_and_back_at_once() {
    let (engine, mock) = on_a_one_network_radio().await;
    assert_eq!((mock.wifi(), mock.wifi_on_screen()), (Some(None), Some(true)), "the setup Wi-Fi, on the screen");
    let activated = engine.activate(root()).await.unwrap();
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
    assert_eq!(mock.wifi_on_screen(), Some(true), "the household's, on the screen");
    clock_at(&engine, &mock, "2030-01-01T00:05:00Z").await;
    let calls = mock.calls().len();

    let off = engine.update_wifi(&on_screen(false), root()).await.unwrap();

    assert!(!off.spec.on_screen);
    assert_eq!(summaries(&engine).last().map(String::as_str), Some("Took the Wi-Fi off the screen"));
    assert_eq!(mock.wifi_on_screen(), Some(false), "handed to the HAL at once");
    let handed: Vec<Call> =
        mock.calls().split_off(calls).into_iter().filter(|c| !matches!(c, Call::Now | Call::ApplyAlarm(_))).collect();
    assert!(matches!(handed.as_slice(), [Call::ApplyWifi(..)]), "no area but the radio's: {handed:?}");
    assert!(engine.confirm_window().unwrap().is_none(), "nothing on the radio changes");

    assert!(engine.update_wifi(&on_screen(true), root()).await.unwrap().spec.on_screen);
    assert_eq!(mock.wifi_on_screen(), Some(true));
    assert_eq!(summaries(&engine).last().map(String::as_str), Some("Showed the Wi-Fi on the screen"));
}

#[tokio::test]
async fn on_a_box_with_no_radio_of_its_own_the_screen_shows_the_households_wifi_and_the_owner_takes_it_off() {
    let (engine, mock, _) = with_an_access_point().await;
    assert_eq!(mock.wifi(), None, "no setup Wi-Fi to show: only the box's own radio serves one");
    // The HAL refuses the Wi-Fi itself, with no radio to serve it, but shows it on the screen.
    mock.set_refusing_wifi(Some("no usable local radio"));

    engine.activate(root()).await.unwrap();

    let name = engine.wifi().unwrap().unwrap().spec.name;
    assert_eq!((mock.wifi(), mock.wifi_on_screen()), (Some(Some(name)), Some(true)), "the household's, on the screen");
    let anomalies = engine.anomalies().unwrap();
    assert!(
        !anomalies.iter().any(|a| a.status.kind == AnomalyKind::WifiRefused),
        "no radio of its own to refuse it: no fault: {anomalies:?}"
    );
    assert!(engine.update_wifi(&on_screen(false), root()).await.is_ok());
    assert_eq!(mock.wifi_on_screen(), Some(false), "handed to the HAL at once");
}

/// Whether the box's own radio serves the Wi-Fi, as a client sends it.
fn on_router(on: bool) -> WifiSpecPatch {
    WifiSpecPatch { on_router: Some(on), ..WifiSpecPatch::default() }
}

/// An activated router with a radio of its own, its Activate confirmed, at 00:05.
async fn activated_with_a_radio() -> (Arc<Engine>, Arc<MockHal>) {
    let (engine, mock) = on_a_one_network_radio().await;
    let activated = engine.activate(root()).await.unwrap();
    engine.confirm(activated.id, activated.id, root()).await.unwrap();
    clock_at(&engine, &mock, "2030-01-01T00:05:00Z").await;
    (engine, mock)
}

#[tokio::test]
async fn the_routers_own_wifi_turned_off_comes_back_unless_someone_reaches_the_router_without_it() {
    let (engine, mock) = activated_with_a_radio().await;
    assert_eq!(mock.wifi_on_router(), Some(true));
    let name = engine.wifi().unwrap().unwrap().spec.name;

    let off = engine.update_wifi(&on_router(false), root()).await.unwrap();

    assert_eq!(mock.wifi_on_router(), Some(false), "handed to the radio at once");
    assert_eq!(off.status.access_points, [], "nothing serves it");
    assert!(off.status.built_in.is_some(), "it can be turned on again");
    assert_eq!(mock.wifi_on_screen(), Some(false), "no code for a Wi-Fi nobody serves");
    let window = engine.confirm_window().unwrap().expect("nobody may reach the router now");
    assert!(window.status.revisions[0].status.summary.contains("Turned off the router's own Wi-Fi"));

    // The internet's cable is the only one: nobody confirms it.
    clock_at(&engine, &mock, "2030-01-01T00:06:31Z").await;

    assert!(engine.wifi().unwrap().unwrap().spec.on_router);
    assert_eq!((mock.wifi(), mock.wifi_on_router()), (Some(Some(name)), Some(true)), "serving again");
    assert!(engine.revert_notice().is_some());
}

#[tokio::test]
async fn the_routers_own_wifi_stays_off_once_confirmed_and_turning_it_on_waits_for_nobody() {
    let (engine, mock) = activated_with_a_radio().await;
    engine.update_wifi(&on_router(false), root()).await.unwrap();
    let id = engine.confirm_window().unwrap().unwrap().id;
    engine.confirm(id, id, root()).await.unwrap();
    clock_at(&engine, &mock, "2030-01-01T01:00:00Z").await;
    assert_eq!(mock.wifi_on_router(), Some(false));

    // Nor does the country cut anyone off a radio that serves nobody.
    engine.update_wifi(&country("NZ"), root()).await.unwrap();
    assert!(engine.confirm_window().unwrap().is_none());

    let on = engine.update_wifi(&on_router(true), root()).await.unwrap();

    assert!(engine.confirm_window().unwrap().is_none());
    assert_eq!((mock.wifi_on_router(), mock.wifi_on_screen()), (Some(true), Some(true)));
    assert_eq!(on.status.access_points, [crate::wiring::appliance()]);
}

#[tokio::test]
async fn a_radio_that_refuses_holds_up_no_other_change_and_isnt_asked_again_at_each_one() {
    let (engine, mock) = activated_with_a_radio().await;
    mock.set_refusing_wifi(Some("Failed to set beacon parameters"));
    engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), root()).await.unwrap();
    let window = engine.confirm_window().unwrap().unwrap();
    let newest = window.status.revisions.last().unwrap().id;
    let Err(Error::Refused(refusal)) = engine.confirm(window.id, newest, root()).await else {
        panic!("a Wi-Fi the radio didn't take isn't kept")
    };
    assert_eq!(refusal.code(), "applying");
    // The Wi-Fi it reverts to is refused too, as by a radio that broke since.
    clock_at(&engine, &mock, "2030-01-01T00:06:31Z").await;
    assert!(engine.confirm_window().unwrap().is_none());
    assert!(engine.anomalies().unwrap().iter().any(|a| a.status.kind == AnomalyKind::WifiRefused));
    let asked = |mock: &MockHal| mock.calls().iter().filter(|c| matches!(c, Call::ApplyWifi(..))).count();
    let before = asked(&mock);

    engine.update_group(&GroupId("home".into()), &rename_group("Family"), root(), None).await.unwrap();
    assert_eq!(asked(&mock), before, "not at every change");

    // Any other risky change is confirmed all the same.
    let patch = state::GroupSpecPatch { management: Some(true), ..Default::default() };
    engine.update_group(&GroupId("untrusted".into()), &patch, root(), None).await.unwrap();
    let window = engine.confirm_window().unwrap().expect("management access is risky");
    engine.confirm(window.id, window.id, root()).await.unwrap();

    // Minutes later, it is asked again.
    mock.set_refusing_wifi(None);
    clock_at(&engine, &mock, "2030-01-01T00:20:00Z").await;
    engine.update_group(&GroupId("home".into()), &rename_group("House"), root(), None).await.unwrap();
    assert!(!engine.anomalies().unwrap().iter().any(|a| a.status.kind == AnomalyKind::WifiRefused));
}

#[tokio::test]
async fn a_restore_at_first_boot_leaves_a_router_with_one_port_its_own_wifi() {
    let (engine, _mock) = activated_with_a_radio().await;
    engine.update_wifi(&on_router(false), root()).await.unwrap();
    let image = engine.store().image().unwrap();
    let file = SqliteStore::from_image(&image).unwrap().state().unwrap();
    let on = |image: &[u8]| SqliteStore::from_image(image).unwrap().state().unwrap().wifi.unwrap().on_router;
    assert!(!on(&engine.reachable_after(image.clone(), file.clone()).unwrap()), "it has other ports");

    engine.ports().as_mut().unwrap().all = vec![1];

    assert!(on(&engine.reachable_after(image, file).unwrap()));
}
