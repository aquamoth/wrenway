//! `/api/v1/wifi`: the household's Wi-Fi, which the first trusted access point brings in, and the
//! wizard's Wi-Fi step that comes with it.

use serde_json::{Value, json};

use crate::support::{Kind, TestCore};

/// Has the appliance hear the access point `attic-ap` at `127.0.5.3`, reached by cable, trusts it
/// (which changes nothing before Activate, where it is trusted at once, #203), sets it up by hand with the SNMP community its steps
/// show and checks it, and gives its path.
async fn trusted_access_point(core: &mut TestCore) -> String {
    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;
    core.heard_answering().await;
    let item = core.get("/api/v1/infrastructure").await.1["items"][0].clone();
    let path = format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap());
    let (status, trusted) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!(status, 200, "{trusted}");
    core.set_up_by_hand("127.0.5.3", trusted["status"]["hand_setup"]["snmp_community"].as_str().unwrap()).await;
    assert_eq!(core.post(&format!("{path}/check"), json!({})).await.1["status"]["check"], "passed");
    path
}

/// Whether a name and a password are ones the appliance takes, as a suggestion must be.
fn taken(spec: &Value) -> bool {
    let name = spec["name"].as_str().unwrap();
    let password = spec["password"].as_str().unwrap();
    (1..=32).contains(&name.len())
        && (8..=63).contains(&password.len())
        && password.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

#[tokio::test]
async fn with_no_trusted_access_point_there_is_no_wifi_and_the_wizard_has_no_wifi_step() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.2", Kind::Switch, "02:00:00:00:00:21", "hall-switch", "Example GS-8").await;
    core.heard_answering().await;

    let expected = json!({
        "code": "no_wifi",
        "message": "There is no Wi-Fi to set up yet: it comes once an access point is trusted."
    });
    assert_eq!(core.get("/api/v1/wifi").await, (404, expected.clone()));
    assert_eq!(core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await, (404, expected));
    let (_, setup) = core.get("/api/v1/setup").await;
    assert_eq!(setup["status"]["steps"], json!(["welcome", "check", "password", "scan", "devices", "ready"]));
    let (status, refusal) = core.patch("/api/v1/setup", json!({ "spec": { "step": "wifi" } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("no_wifi")));
}

#[tokio::test]
async fn a_trusted_access_point_brings_in_the_wifi_with_a_suggestion_and_the_wizard_its_step_after_the_network() {
    let mut core = TestCore::signed_in().await;

    let path = trusted_access_point(&mut core).await;

    let (status, wifi) = core.get("/api/v1/wifi").await;
    assert_eq!(status, 200);
    let id = core.get(&path).await.1["id"].clone();
    assert_eq!(
        wifi["status"],
        json!({ "access_points": [id], "built_in": null, "suggested_country": null }),
        "the box has no radio of its own, and no time zone is saved"
    );
    assert!(taken(&wifi["spec"]), "{wifi}");
    assert_eq!(
        wifi["spec"].as_object().unwrap().len(),
        4,
        "a name, a password, the screen and the router, no radio details"
    );
    assert_eq!(wifi["spec"]["on_screen"], true, "on the box's screen until the owner turns it off");
    assert_eq!(core.get("/api/v1/wifi").await.1, wifi, "the suggestion is saved once, the same for every read");
    let (_, setup) = core.get("/api/v1/setup").await;
    assert_eq!(setup["status"]["steps"], json!(["welcome", "check", "password", "scan", "wifi", "devices", "ready"]));
    let (status, moved) = core.patch("/api/v1/setup", json!({ "spec": { "step": "wifi" } })).await;
    assert_eq!((status, &moved["spec"]["step"]), (200, &json!("wifi")));
}

#[tokio::test]
async fn the_wifi_is_changed_in_place_refused_when_it_cannot_be_and_survives_a_restart_with_its_step() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let session = {
        let mut core = TestCore::start_on(&db).await;
        core.client.save_password(crate::support::PASSWORD).await;
        trusted_access_point(&mut core).await;

        let (status, wifi) = core
            .patch("/api/v1/wifi", json!({ "spec": { "name": " Attic Loft ", "password": "our own words" } }))
            .await;
        assert_eq!(status, 200, "{wifi}");
        assert_eq!(
            wifi["spec"],
            json!({ "name": "Attic Loft", "password": "our own words", "on_screen": true, "on_router": true })
        );
        let (status, refusal) = core.patch("/api/v1/wifi", json!({ "spec": { "password": "short" } })).await;
        assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_wifi_password")));
        let (status, refusal) = core.patch("/api/v1/wifi", json!({ "spec": { "name": "x".repeat(33) } })).await;
        assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_wifi_name")));
        let (status, refusal) = core.patch("/api/v1/wifi", json!({ "spec": { "channel": 6 } })).await;
        assert_eq!((status, refusal["code"].as_str()), (422, Some("invalid_request")), "no radio details");
        core.patch("/api/v1/setup", json!({ "spec": { "step": "wifi" } })).await;
        core.client.session.clone()
    };

    let mut core = TestCore::start_on(&db).await;
    core.client.session = session;

    let (_, wifi) = core.get("/api/v1/wifi").await;
    assert_eq!(
        wifi["spec"],
        json!({ "name": "Attic Loft", "password": "our own words", "on_screen": true, "on_router": true })
    );
    let (_, setup) = core.get("/api/v1/setup").await;
    assert_eq!((&setup["spec"]["step"], setup["status"]["steps"][4].as_str()), (&json!("wifi"), Some("wifi")));
}

#[tokio::test]
async fn the_wifi_and_its_step_stay_once_its_access_point_goes_to_the_black_hole() {
    let mut core = TestCore::signed_in().await;
    let path = trusted_access_point(&mut core).await;
    let before = core.get("/api/v1/wifi").await.1;

    core.patch(&path, json!({ "spec": { "black_hole": true } })).await;

    let (_, wifi) = core.get("/api/v1/wifi").await;
    assert_eq!((&wifi["spec"], &wifi["status"]["access_points"]), (&before["spec"], &json!([])));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["steps"][4], "wifi");
}

#[tokio::test]
async fn once_the_password_exists_reading_the_wifi_needs_a_session() {
    let mut core = TestCore::signed_in().await;
    trusted_access_point(&mut core).await;

    let (status, refusal) = core.anonymous().get("/api/v1/wifi").await;

    assert_eq!((status, refusal["code"].as_str()), (401, Some("not_signed_in")));
    assert!(refusal.get("spec").is_none());
}

#[tokio::test]
async fn the_wifi_and_the_wizards_new_step_arrive_on_the_live_updates() {
    let mut core = TestCore::signed_in().await;
    core.answering("127.0.5.3", Kind::AccessPoint, "02:00:00:00:00:22", "attic-ap", "Example AP-2").await;
    let mut live = core.live().await;
    live.subscribe("wifi").await;
    assert_eq!(live.next().await, json!({ "topic": "wifi", "kind": "snapshot", "items": [] }));
    live.subscribe("setup").await;
    live.next().await;

    // Found by cable, it is trusted at once (#203), and brings the Wi-Fi in.
    core.heard_answering().await;

    let wifi = core.get("/api/v1/wifi").await.1;
    assert_eq!(live.next().await, json!({ "topic": "wifi", "kind": "snapshot", "items": [wifi] }));
    let setup = live.next().await;
    assert_eq!((&setup["topic"], &setup["items"][0]["status"]["steps"][4]), (&json!("setup"), &json!("wifi")));

    let (_, renamed) = core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await;
    assert_eq!(live.next().await, json!({ "topic": "wifi", "kind": "snapshot", "items": [renamed] }));
}

#[tokio::test]
async fn a_fresh_suggestion_is_drawn_for_each_request_and_saved_only_when_sent_back() {
    let mut core = TestCore::signed_in().await;
    trusted_access_point(&mut core).await;
    let saved = core.get("/api/v1/wifi").await.1;

    let (status, first) = core.get("/api/v1/wifi/suggestion").await;
    let (_, second) = core.get("/api/v1/wifi/suggestion").await;

    assert_eq!(status, 200);
    assert!(taken(&first) && taken(&second), "{first} {second}");
    assert_ne!(first["password"], second["password"]);
    assert_eq!(core.get("/api/v1/wifi").await.1, saved, "nothing saved");
}

#[tokio::test]
async fn after_activate_a_change_to_the_wifi_is_a_revision_and_goes_in_a_changeset_like_any_other() {
    let mut core = TestCore::activated().await;
    trusted_access_point(&mut core).await;
    let operations = json!([{ "op": "update_wifi", "spec": { "password": "a new secret here" } }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!(status, 200, "{preview}");
    assert_eq!(preview["status"]["summary"], "Changed the Wi-Fi password");
    assert_eq!(preview["status"]["warnings"][0]["code"], "changes_wifi");
    let diff = &preview["status"]["diff"];
    assert_eq!((diff.as_array().unwrap().len(), &diff[0]["resource"]), (1, &json!("wifi")));
    assert_eq!(diff[0]["after"]["spec"]["password"], "a new secret here");
    let (status, applied) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;
    assert_eq!(status, 201, "{applied}");
    let (status, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(status, 200);
    assert_eq!(core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await.0, 204);
    core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await;
    assert_eq!(core.get("/api/v1/changesets/pending").await.0, 200);

    assert_eq!(
        core.get("/api/v1/wifi").await.1["spec"],
        json!({ "name": "Attic Loft", "password": "a new secret here", "on_screen": true, "on_router": true })
    );
    let (_, revisions) = core.get("/api/v1/revisions").await;
    let summaries: Vec<&str> =
        revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap()).collect();
    assert_eq!(
        summaries,
        [
            "Renamed the Wi-Fi to \"Attic Loft\"",
            "Changed the Wi-Fi password",
            "Trusted access point \"attic-ap\"",
            "Activated"
        ]
    );
}

/// A box tells the core of its own radio in its handshake (#271): the core then has Wi-Fi to set
/// up, served by the box itself, on a box with one port and a radio that serves one network at a
/// time too, such as a bare Raspberry Pi.
#[tokio::test]
async fn a_one_port_box_with_a_radio_of_its_own_has_wifi_to_set_up_and_serves_it_itself() {
    let core = TestCore::on_box(|hal| {
        hal.set_ports(vec![1]);
        hal.set_radio(true, false);
    })
    .await;

    let wifi = core.get_until("/api/v1/wifi", |w| w["status"]["access_points"] != json!([])).await;
    assert_eq!(wifi["status"]["access_points"], json!(["appliance"]), "{wifi}");
    assert_eq!(wifi["status"]["built_in"], json!({ "one_network": true, "fast_handover": false }), "{wifi}");
    assert!(wifi["spec"]["name"].is_string(), "a name is suggested: {wifi}");
}

/// On a box whose own radio serves one network at a time (#272): before Activate its radio serves the
/// setup Wi-Fi, and a phone on it opens the wizard and drives it; Activate puts the household's Wi-Fi
/// in its place, under the confirm window, which the phone confirms from the household's Wi-Fi.
#[tokio::test]
async fn a_radio_that_serves_one_network_serves_the_setup_wifi_to_the_wizard_and_activate_is_confirmed_over_the_households()
 {
    const PHONE: &str = "02:00:00:00:00:05";
    let core = TestCore::on_box(|hal| {
        hal.set_ports(vec![1]);
        hal.set_radio(true, false);
    })
    .await;
    crate::support::eventually("the setup Wi-Fi on the radio", || core.mock.wifi() == Some(None)).await;

    let heard = wrenway_hal::Heard {
        addresses: vec![wrenway_hal::HeardAddress::on_wifi(PHONE.to_string())],
        ..Default::default()
    };
    core.mock.report(wrenway_hal::Observation::heard(heard));
    let (phone, mut on_the_phone) = core.device_browser(PHONE, "phone", "127.0.2.5").await;
    let (status, setup) = on_the_phone.get("/api/v1/setup").await;
    assert_eq!((status, &setup["spec"]["step"]), (200, &json!("welcome")), "{setup}");
    let (status, setup) = on_the_phone.post("/api/v1/setup/takeover", json!({})).await;
    assert_eq!((status, &setup["status"]["driven_by"]), (200, &phone["id"]), "{setup}");
    assert_eq!(on_the_phone.save_password(crate::support::PASSWORD).await.0, 201);
    let name = on_the_phone.get("/api/v1/wifi").await.1["spec"]["name"].as_str().unwrap().to_string();

    let (status, activated) = on_the_phone.post("/api/v1/setup/activate", json!({})).await;

    assert_eq!(status, 201, "{activated}");
    assert_eq!(core.mock.wifi(), Some(Some(name)), "the household's Wi-Fi in place of the setup Wi-Fi");
    let (status, window) = on_the_phone.get("/api/v1/changesets/pending").await;
    assert_eq!(status, 200, "Activate opened the confirm window: {window}");
    let confirm = json!({ "id": window["id"], "revision": activated["id"] });
    assert_eq!(on_the_phone.post("/api/v1/changesets/pending/confirm", confirm).await.0, 204);
    assert_eq!(on_the_phone.get("/api/v1/changesets/pending").await.0, 404, "confirmed");
    assert_eq!(on_the_phone.get("/api/v1/setup").await.1["status"]["activated"], true);
}

/// A phone that drove setup on the setup Wi-Fi joins the household Wi-Fi under another hardware
/// address (#300): there it is a new device, in Untrusted, which reaches the management while
/// Activate's confirm window is open. Its first request signed in with the session that drove setup
/// makes both one machine, in Home, and its page confirms Activate as that machine.
#[tokio::test]
async fn a_phone_back_under_another_hardware_address_is_joined_to_the_one_that_drove_setup_by_its_session_and_confirms()
{
    const ON_SETUP: &str = "02:00:00:00:00:05";
    const ON_HOUSEHOLD: &str = "02:00:00:00:00:06";
    let mut core = TestCore::on_box(|hal| {
        hal.set_ports(vec![1]);
        hal.set_radio(true, false);
    })
    .await;
    let (phone, mut on_the_setup_wifi) = core.device_browser(ON_SETUP, "phone", "127.0.2.5").await;
    assert_eq!(on_the_setup_wifi.post("/api/v1/setup/takeover", json!({})).await.0, 200);
    assert_eq!(on_the_setup_wifi.save_password(crate::support::PASSWORD).await.0, 201);
    let (status, activated) = on_the_setup_wifi.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201, "{activated}");
    core.client.session = on_the_setup_wifi.session.clone();
    let (other, _) = core.device_browser(ON_HOUSEHOLD, "phone", "127.0.2.6").await;
    assert_eq!(other["spec"]["group"], "untrusted", "a new device: {other}");
    let untrusted =
        |core: &TestCore| core.mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "untrusted").unwrap();
    assert!(untrusted(&core).management, "Untrusted reaches the management while Activate's window is open");

    let on_the_household_wifi = on_the_setup_wifi.from("127.0.2.6".parse().unwrap());
    let (status, window) = on_the_household_wifi.get("/api/v1/changesets/pending").await;

    assert_eq!(status, 200, "{window}");
    let summaries: Vec<&str> = window["status"]["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"]["summary"].as_str().unwrap())
        .collect();
    assert_eq!(
        summaries,
        ["Activated", "Merged device \"phone\" into device \"phone\", signed in where it drove setup"]
    );
    let (_, devices) = on_the_household_wifi.get("/api/v1/devices").await;
    let [machine] = devices["items"].as_array().unwrap().as_slice() else { panic!("one machine: {devices}") };
    assert_eq!(machine["id"], phone["id"]);
    assert_eq!(machine["spec"]["group"], "home");
    assert_eq!(machine["status"]["hardware_addresses"], json!([ON_SETUP, ON_HOUSEHOLD]));
    assert_eq!(machine["status"]["this_device"], true, "the request goes on as from the machine");
    let confirm = json!({ "id": window["id"], "revision": window["status"]["revisions"][1]["id"] });
    assert_eq!(on_the_household_wifi.post("/api/v1/changesets/pending/confirm", confirm).await.0, 204);
    assert_eq!(on_the_household_wifi.get("/api/v1/changesets/pending").await.0, 404, "confirmed");
    assert!(!untrusted(&core).management, "Untrusted is back to its own rules");
}

/// The owner says which country the box is in (#274): the time zone saved with the admin password
/// suggests one, any country the appliance lists can be set, and the box's own radio follows it from
/// Activate on.
#[tokio::test]
async fn the_country_suggested_by_the_time_zone_is_set_and_the_radio_follows_it_from_activate_on() {
    let mut core = TestCore::on_box(|hal| {
        hal.set_ports(vec![1]);
        hal.set_radio(true, false);
    })
    .await;
    let response = core
        .client
        .write(reqwest::Method::POST, "/api/v1/accounts")
        .json(&json!({ "spec": { "password": crate::support::PASSWORD, "time_zone": "Pacific/Auckland" } }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    core.client.session = crate::support::session_cookie(&response);

    let wifi = core.get_until("/api/v1/wifi", |w| w["status"]["access_points"] != json!([])).await;
    assert_eq!((&wifi["status"]["suggested_country"], wifi["spec"].get("country")), (&json!("NZ"), None), "{wifi}");
    let (status, countries) = core.get("/api/v1/wifi/countries").await;
    assert_eq!(status, 200);
    let countries = countries.as_array().unwrap();
    assert!(countries.contains(&json!({ "code": "NZ", "name": "New Zealand" })), "{countries:?}");
    assert!(countries.contains(&json!({ "code": "CL", "name": "Chile" })));
    let names: Vec<&str> = countries.iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert!(names.is_sorted(), "by name");

    let (status, refusal) = core.patch("/api/v1/wifi", json!({ "spec": { "country": "Narnia" } })).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("unknown_country")));
    let (status, wifi) = core.patch("/api/v1/wifi", json!({ "spec": { "country": "NZ" } })).await;
    assert_eq!((status, &wifi["spec"]["country"]), (200, &json!("NZ")), "{wifi}");
    assert_eq!(core.mock.wifi_country(), Some(None), "the setup Wi-Fi follows no country");

    let (status, activated) = core.post("/api/v1/setup/activate", json!({})).await;

    assert_eq!(status, 201, "{activated}");
    assert_eq!(core.mock.wifi_country(), Some(Some("NZ".into())), "the household's Wi-Fi follows it");
}
