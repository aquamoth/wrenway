//! The engine's tests: the household's Wi-Fi.

use super::*;

/// An engine whose scan found the switch `hall-switch` (`02:00:00:00:00:15`) and the access point
/// `attic-ap` (`02:00:00:00:00:16`), both checked and neither trusted, with the admin password
/// saved, and the access point as clients see it.
pub(super) async fn with_an_access_point() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
    let (engine, mock) =
        scanning(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
    let job = engine.scan(root()).await.unwrap();
    ended(&engine, &job.id).await;
    engine.save_password(PASSWORD, None, None).await.unwrap();
    for item in engine.infrastructure().unwrap() {
        engine.check(&item.id).await.unwrap();
    }
    let access_point = engine.infrastructure().unwrap().into_iter().find(|i| i.spec.name == "attic-ap").unwrap();
    (engine, mock, access_point)
}

pub(super) fn wifi_patch(name: Option<&str>, password: Option<&str>) -> WifiSpecPatch {
    WifiSpecPatch { name: name.map(Into::into), password: password.map(Into::into) }
}

#[tokio::test]
pub(super) async fn with_no_trusted_access_point_there_is_no_wifi_and_the_wizard_has_no_wifi_step() {
    let (engine, _mock, _) = with_an_access_point().await;
    let switch = engine.infrastructure().unwrap().into_iter().find(|i| i.spec.name == "hall-switch").unwrap();

    engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();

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
pub(super) async fn trusting_the_first_access_point_brings_in_the_wifi_with_a_suggestion_and_the_wizard_its_step() {
    let (engine, _mock, access_point) = with_an_access_point().await;
    let mut live = engine.subscribe();

    let trusted =
        engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await;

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
    assert_eq!(
        heard,
        [Changed::Infrastructure(trusted.unwrap()), Changed::Wifi(Some(wifi.clone())), Changed::Setup(setup)],
        "clients hear the access point, the Wi-Fi and the wizard's new step"
    );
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

    let holed = infrastructure_patch(None, Some(GroupId::black_hole()), None);
    engine.update_infrastructure(&access_point.id, &holed, None).await.unwrap();

    let wifi = engine.wifi().unwrap().unwrap();
    assert_eq!((&wifi.spec, wifi.status.access_points.len()), (&spec, 0), "it serves nobody now, and stays");
    assert!(engine.setup().unwrap().status.steps.contains(&Step::Wifi));
    let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
    assert!(heard.contains(&Changed::Wifi(Some(wifi))), "clients hear which access points serve it");
    assert!(!heard.iter().any(|changed| matches!(changed, Changed::Setup(_))), "the steps stay as they were");

    engine
        .update_infrastructure(&access_point.id, &infrastructure_patch(None, Some(GroupId::untrusted()), None), None)
        .await
        .unwrap();
    assert_eq!(engine.wifi().unwrap().unwrap().spec, spec, "the suggestion is made once");
}

#[tokio::test]
pub(super) async fn the_wifi_is_renamed_and_given_a_new_password_and_clients_hear_it() {
    let (engine, mock, access_point) = with_an_access_point().await;
    engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();
    let calls = mock.calls().len();
    let mut live = engine.subscribe();

    let changed = engine.update_wifi(&wifi_patch(Some(" Attic Loft "), Some("my own words here")), None).await.unwrap();

    assert_eq!(changed.spec, state::WifiSpec { name: "Attic Loft".into(), password: "my own words here".into() });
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
    assert!(!preview.status.risky);
}
