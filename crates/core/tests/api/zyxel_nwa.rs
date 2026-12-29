//! A Zyxel NWA access point at its factory settings (#251): recognised by the hostname it asks for
//! an address with, offered, adopted over SSH with the password on its label, here a fake one on
//! the computer's loopback.

use serde_json::{Value, json};
use wrenway_hal::{Observation, Presence};

use crate::support::TestCore;

const NWA: &str = "02:00:00:00:00:61";
const LABEL: &str = "label-password";

/// A factory NWA on the box's port 2, at `127.0.5.61` on the LAN: gives the core, the unit and its id,
/// once it is offered.
async fn an_nwa() -> (TestCore, wrenway_fakes::zyxel_nwa::ZyxelNwa, String) {
    let mut core = TestCore::signed_in().await;
    let unit = core.zyxel_nwa("127.0.5.61", NWA, 2, LABEL).await;
    let list = until(&core, "/api/v1/infrastructure", |l| {
        l["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["status"]["hardware_address"] == NWA && i["status"]["adoption"]["state"] == "offered")
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == NWA).unwrap();
    (core, unit, item["id"].as_str().unwrap().to_string())
}

/// `GET path` again and again, for up to 20 seconds, until its answer passes `check`.
async fn until(core: &TestCore, path: &str, check: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..400 {
        let (_, answer) = core.get(path).await;
        if check(&answer) {
            return answer;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("{path} never answered as expected: {}", core.get(path).await.1);
}

/// Adopts `id` with the password on its label and waits for its job's end: the job.
async fn adopt(core: &TestCore, id: &str) -> Value {
    adopt_with(core, id, LABEL).await
}

/// Adopts `id` with `label` for the password on its label and waits for its job's end: the job.
async fn adopt_with(core: &TestCore, id: &str, label: &str) -> Value {
    let (status, job) =
        core.post(&format!("/api/v1/infrastructure/{id}/adopt"), json!({ "label_password": label })).await;
    assert_eq!(status, 202, "{job}");
    until(core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running").await
}

#[tokio::test]
async fn a_factory_nwa_is_recognised_by_its_hostname_and_adopted_with_the_password_on_its_label() {
    let (core, unit, id) = an_nwa().await;
    let path = format!("/api/v1/infrastructure/{id}");
    let (_, item) = core.get(&path).await;
    assert_eq!(item["spec"]["kind"], "access_point");
    assert_eq!(item["status"]["model"], "NWA50AX PRO");
    assert!(item["spec"]["name"].as_str().unwrap().starts_with("NWA50AX PRO"), "{item}");
    assert_eq!(item["status"]["adoption"]["asks_label_password"], true);
    assert!(unit.log().is_empty(), "nothing sent before Adopt");

    let (status, refused) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 422, "{refused}");
    assert!(refused.to_string().contains("label_password"), "{refused}");
    assert!(unit.log().is_empty() && unit.password().is_none());

    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert!(unit.saved(), "saved once reached on the LAN");
    assert!(!unit.saved_config().contains("manager ap login-ip"), "no Wi-Fi client held at its login page");
    assert!(unit.saved_config().contains("manager ap vlan vlan-id 1 untag"), "managed on the LAN untagged (#291)");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["adoption"]["guard_unavailable"], true);
    assert_eq!(item["status"]["ip_address"], "127.0.5.61", "at its lease on the LAN, as before");
    let (_, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(Some(kept["admin_password"].clone()), unit.password().map(Value::from), "the router's, kept");
    assert!(!job.to_string().contains(LABEL), "the label's password is never kept: {job}");
}

#[tokio::test]
async fn an_nwa_that_refuses_a_change_is_restarted_and_keeps_only_its_new_password() {
    let (core, unit, id) = an_nwa().await;
    unit.fail_at(wrenway_fakes::zyxel_nwa::Fault::Refuse(wrenway_driver_zyxel_nwa::NO_LOGIN_ADDRESS.into()));
    let path = format!("/api/v1/infrastructure/{id}");
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "failed", "{job}");
    let why = job["status"]["error"].as_str().unwrap();
    assert!(why.contains("Parse error"), "{job}");
    assert!(why.contains("Only its new admin password was saved"), "{job}");
    assert_eq!(unit.reboots(), 1, "restarted without the adoption's changes");
    assert!(unit.running_config().contains("manager ap vlan vlan-id 1 untag"));
    let item = until(&core, &path, |i| i["status"]["adoption"]["recovery_password_available"] == true).await;
    assert_ne!(item["status"]["adoption"]["state"], "adopted");
}

/// Waits until `id` is offered again, as after a failed adoption once it is read again.
async fn offered(core: &TestCore, id: &str) -> Value {
    until(core, &format!("/api/v1/infrastructure/{id}"), |i| i["status"]["adoption"]["state"] == "offered").await
}

#[tokio::test]
async fn a_label_password_it_refused_is_refused_again_at_once_until_it_may_have_changed() {
    let (core, unit, id) = an_nwa().await;
    let adopt_path = format!("/api/v1/infrastructure/{id}/adopt");
    let job = adopt_with(&core, &id, "not-the-label").await;
    assert_eq!(job["status"]["state"], "failed", "{job}");
    assert_eq!(unit.sign_ins(), 1);
    offered(&core, &id).await;

    // The same again: refused at once, the unit never asked, so it counts nothing toward its lockout.
    let (status, refused) = core.post(&adopt_path, json!({ "label_password": "not-the-label" })).await;
    assert_eq!(
        (status, refused["code"].as_str(), refused["message"].as_str()),
        (422, Some("label_password"), Some("That password was already refused. Check the label."))
    );
    assert_eq!(unit.sign_ins(), 1, "not sent");
    // Another one is always sent.
    assert_eq!(adopt_with(&core, &id, "another-guess").await["status"]["state"], "failed");
    assert_eq!(unit.sign_ins(), 2);
    offered(&core, &id).await;

    // It drops off and comes back: it may have been reset, so nothing refused is remembered.
    core.mock.report(Observation::presence(Presence::offline(NWA)));
    until(&core, &format!("/api/v1/infrastructure/{id}"), |i| i["status"]["online"] == false).await;
    core.mock.report(Observation::presence(Presence::online(NWA, Some("127.0.5.61".into()))));
    offered(&core, &id).await;
    assert_eq!(adopt_with(&core, &id, "not-the-label").await["status"]["state"], "failed");
    assert_eq!(unit.sign_ins(), 3, "sent again");
}

/// An activated core with a factory NWA, offered, and the household Wi-Fi suggested.
async fn an_nwa_once_activated() -> (TestCore, wrenway_fakes::zyxel_nwa::ZyxelNwa, String) {
    let (core, unit, id) = an_nwa().await;
    let (status, wifi) = core.get("/api/v1/wifi").await;
    assert_eq!(status, 200, "{wifi}");
    let (status, revision) = core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(status, 201, "{revision}");
    offered(&core, &id).await;
    (core, unit, id)
}

#[tokio::test]
async fn once_activated_an_access_points_adoption_ends_with_the_household_wifi_running() {
    let (core, unit, id) = an_nwa_once_activated().await;
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let steps: Vec<&str> =
        job["status"]["steps"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert_eq!(steps.last(), Some(&"Start the household Wi-Fi"), "{steps:?}");
    let (_, wifi) = core.get("/api/v1/wifi").await;
    let config = unit.saved_config();
    assert!(config.contains(&format!("ssid {}", wifi["spec"]["name"].as_str().unwrap())), "{config}");
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "adopted").await;
    let radio = &item["status"]["adoption"]["radio"];
    assert_eq!((&radio["current"], &radio["updating"]), (&json!(true), &json!(false)), "running as adopted: {radio}");
    assert_eq!(radio.get("failure"), None);

    // A new name: under way, not failed, until it runs.
    unit.fail_at(wrenway_fakes::zyxel_nwa::Fault::SlowRadios(300));
    let (status, renamed) = core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await;
    assert_eq!(status, 200, "{renamed}");
    let radio = core.get(&path).await.1["status"]["adoption"]["radio"].clone();
    assert_eq!((&radio["current"], &radio["updating"]), (&json!(false), &json!(true)), "{radio}");
    assert_eq!(radio.get("failure"), None);
    until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;

    // One that fails says why.
    unit.fail_at(wrenway_fakes::zyxel_nwa::Fault::Refuse("ssid".into()));
    core.patch("/api/v1/wifi", json!({ "spec": { "name": "Cellar Nook" } })).await;
    let item = until(&core, &path, |i| i["status"]["adoption"]["radio"]["failure"].is_string()).await;
    let radio = &item["status"]["adoption"]["radio"];
    assert_eq!((&radio["current"], &radio["updating"]), (&json!(false), &json!(false)), "{radio}");
    assert!(radio["failure"].as_str().unwrap().contains("refused `ssid"), "{radio}");
}

/// Its firmware has a single management VLAN (#291): tagged, the household Wi-Fi's untagged LAN
/// traffic coming back is dropped. So it stays managed on the LAN untagged, with no anomaly for it.
#[tokio::test]
async fn an_nwa_is_adopted_on_the_lan_untagged_with_no_anomaly_about_its_management_and_its_wifi_set() {
    let (core, unit, id) = an_nwa_once_activated().await;
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let steps: Vec<&str> =
        job["status"]["steps"].as_array().unwrap().iter().map(|s| s["label"].as_str().unwrap()).collect();
    assert!(!steps.contains(&"Move to management network"), "{steps:?}");
    assert!(!unit.log().iter().any(|line| line.starts_with("manager ap vlan")), "{:?}", unit.log());
    assert!(unit.saved_config().contains("manager ap vlan vlan-id 1 untag"));

    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted", "{item}");
    assert_eq!(item["status"]["ip_address"], "127.0.5.61");
    assert!(item["status"]["check_failure"].is_null(), "{item}");
    let (_, anomalies) = core.get("/api/v1/anomalies").await;
    let untagged = format!("management_vlan:{id}");
    assert!(anomalies["items"].as_array().unwrap().iter().all(|a| a["id"] != untagged.as_str()), "{anomalies}");

    let (_, wifi) = core.get("/api/v1/wifi").await;
    let name = wifi["spec"]["name"].as_str().unwrap();
    assert!(unit.saved_config().contains(&format!("ssid {name}")), "{}", unit.saved_config());
    let item = until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;
    assert_eq!(item["status"]["adoption"]["radio"].get("failure"), None, "{item}");
}

#[tokio::test]
async fn an_access_point_whose_wifi_doesnt_start_isnt_adopted_and_says_why() {
    let (core, unit, id) = an_nwa_once_activated().await;
    unit.fail_at(wrenway_fakes::zyxel_nwa::Fault::Refuse("wpa-psk".into()));
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "failed", "{job}");
    let why = job["status"]["error"].as_str().unwrap();
    assert!(why.starts_with("Start the household Wi-Fi failed: "), "{why}");
    assert!(why.ends_with("Its settings were saved on it: try again."), "{why}");
    assert_eq!(unit.reboots(), 0, "nothing put back: its settings are saved");
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["recovery_password_available"] == true).await;
    assert_ne!(item["status"]["adoption"]["state"], "adopted");

    // Try again (#258), once it takes the Wi-Fi: signed in with the router's password, no label asked
    // for, every change found made, and its Wi-Fi started.
    until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    unit.heal();
    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let found: Vec<&str> = job["status"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["found_done"] == true)
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(found, ["sign_in", "password", "cloud", "radios", "login"]);
    assert_eq!(unit.reboots(), 0);
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "adopted").await;
    assert_eq!(item["status"]["adoption"]["radio"]["current"], true, "{item}");
}

#[tokio::test]
async fn before_activate_an_access_points_adoption_leaves_its_wifi_for_then() {
    let (core, unit, id) = an_nwa().await;
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let steps = job["status"]["steps"].to_string();
    assert!(!steps.contains("Start the household Wi-Fi"), "{steps}");
    assert!(!unit.saved_config().contains("wlan-ssid-profile wrenway"));
    let item =
        until(&core, &format!("/api/v1/infrastructure/{id}"), |i| i["status"]["adoption"]["state"] == "adopted").await;
    assert!(item["status"]["adoption"].get("radio").is_none_or(Value::is_null), "Wi-Fi starts at Activate");
}

#[tokio::test]
async fn a_unit_that_locked_sign_in_is_said_to_and_its_lockout_neither_records_a_refusal_nor_holds_the_next_try() {
    use wrenway_fakes::zyxel_nwa::Lockout;
    let (core, unit, id) = an_nwa().await;
    let adopt_path = format!("/api/v1/infrastructure/{id}/adopt");
    let locked = "it is refusing sign-ins for now after too many wrong passwords: wait a while, then try again";

    // The wrong password that locks it: its lockout, not a refusal of that password.
    unit.locks_after(1, Lockout::PublicKeyOnly);
    let job = adopt_with(&core, &id, "not-the-label").await;
    assert_eq!(job["status"]["state"], "failed", "{job}");
    assert!(job["status"]["error"].as_str().unwrap().contains(locked), "{job}");
    let item = offered(&core, &id).await;
    assert!(item["status"]["adoption"]["why"].as_str().unwrap().contains(locked), "{item}");

    // Locked, it shows a line in place of its SSH banner: the label is no more refused than before.
    unit.lock_out(Some(Lockout::Banner));
    let job = adopt(&core, &id).await;
    assert!(job["status"]["error"].as_str().unwrap().contains(locked), "{job}");
    offered(&core, &id).await;
    assert_eq!(unit.sign_ins(), 1, "no password tried at a banner it never showed");

    // Its lockout over, the same wrong password is sent again: refused now, and only then held.
    unit.lock_out(None);
    unit.locks_after(5, Lockout::Banner);
    let job = adopt_with(&core, &id, "not-the-label").await;
    assert!(job["status"]["error"].as_str().unwrap().contains("refused the password on its label"), "{job}");
    assert_eq!(unit.sign_ins(), 2);
    offered(&core, &id).await;
    let (status, _) = core.post(&adopt_path, json!({ "label_password": "not-the-label" })).await;
    assert_eq!(status, 422);
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
}

#[tokio::test]
async fn an_access_point_offline_has_no_wifi_line_and_isnt_tried_until_it_is_back() {
    let (core, unit, id) = an_nwa_once_activated().await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;

    // Unplugged: no Wi-Fi to tell of, nor a failure, and a change of the Wi-Fi isn't tried on it.
    core.mock.report(Observation::presence(Presence::offline(NWA)));
    let item = until(&core, &path, |i| i["status"]["online"] == false).await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted", "{item}");
    assert!(item["status"]["adoption"].get("radio").is_none_or(Value::is_null), "{item}");
    let wifi_set = || unit.log().iter().filter(|c| c.starts_with("wlan-ssid-profile")).count();
    let before = wifi_set();
    let (status, renamed) = core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await;
    assert_eq!(status, 200, "{renamed}");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(wifi_set(), before, "not tried: {:?}", unit.log());
    assert!(!unit.running_config().contains("ssid Attic Loft"));
    let item = core.get(&path).await.1;
    assert!(item["status"]["adoption"].get("radio").is_none_or(Value::is_null), "{item}");

    // Back: its Wi-Fi is brought up to date.
    core.mock.report(Observation::presence(Presence::online(NWA, Some("127.0.5.61".into()))));
    let item = until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;
    assert_eq!(item["status"]["adoption"]["radio"].get("failure"), None, "{item}");
    assert!(unit.saved_config().contains("ssid Attic Loft"), "{}", unit.saved_config());
}

#[tokio::test]
async fn a_trusted_nwas_hand_setup_steps_leave_its_management_on_the_lan_while_a_gs1900s_move_it_onto_vlan_99() {
    const GS1900: &str = "02:00:00:00:00:41";
    let mut core = TestCore::signed_in().await;
    let mut ports: Vec<_> = (1..=9).map(|_| crate::links::switch_port(None, &[], None)).collect();
    ports.push(crate::links::switch_port(Some(1000), &[crate::links::THE_APPLIANCE], None));
    core.gs1900("127.0.5.41", GS1900, &ports).await;
    core.zyxel_nwa("127.0.5.61", NWA, 2, LABEL).await;
    core.mock.report(crate::links::heard(&[(GS1900, 4), (NWA, 2)]));
    core.heard_answering().await;

    // Both reached by cable, so trusted at once (#203), with their steps; neither adopted.
    let steps = |list: &Value, mac: &str| {
        list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == mac).unwrap()["status"]
            ["hand_setup"]
            .clone()
    };
    let list = until(&core, "/api/v1/infrastructure", |l| {
        [GS1900, NWA]
            .iter()
            .all(|mac| l["items"].as_array().unwrap().iter().any(|i| i["status"]["hardware_address"] == *mac))
            && steps(l, GS1900).is_object()
            && steps(l, NWA).is_object()
    })
    .await;
    let (nwa, gs1900) = (steps(&list, NWA), steps(&list, GS1900));
    assert_eq!(
        (&nwa["infrastructure_vlan"], &nwa["infrastructure_subnet"]),
        (&Value::Null, &Value::Null),
        "managed on the LAN untagged (#292): {nwa}"
    );
    assert_eq!(gs1900["infrastructure_vlan"], 99, "{gs1900}");
    assert!(gs1900["infrastructure_subnet"].is_string(), "{gs1900}");
    // Its other steps stay as they are.
    assert_eq!((&nwa["vlans"], &nwa["snmp_community"]), (&gs1900["vlans"], &gs1900["snmp_community"]));
}

/// Reset by its owner, an adopted unit refuses the password the router kept for it (#296): the router
/// tries it no more, short of the unit's lockout, offers the unit again, and adopts it again with the
/// password on its label.
#[tokio::test]
async fn an_adopted_nwa_factory_reset_is_tried_no_more_with_the_kept_password_and_offered_again() {
    let (core, unit, id) = an_nwa_once_activated().await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;
    let (_, before) = core.get(&format!("{path}/admin-password")).await;

    // Reset, it restarts: the Wi-Fi loop and the reading of one restarted each try the kept password.
    unit.factory_reset();
    let tried = unit.sign_ins();
    core.mock.report(Observation::presence(Presence::offline(NWA)));
    until(&core, &path, |i| i["status"]["online"] == false).await;
    core.mock.report(Observation::presence(Presence::online(NWA, Some("127.0.5.61".into()))));
    let item = offered(&core, &id).await;
    let adoption = &item["status"]["adoption"];
    assert_eq!(adoption["why"], "Adopt it again with the password on its label.", "{item}");
    assert_eq!(adoption["asks_label_password"], true);
    assert!(adoption.get("radio").is_none_or(Value::is_null), "{item}");
    let (status, _) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(status, 404, "no longer adopted");

    // Neither a new Wi-Fi, a reading nor a check tries the kept password again.
    let (status, renamed) = core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await;
    assert_eq!(status, 200, "{renamed}");
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!(status, 200, "{checked}");
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let wrong = unit.sign_ins() - tried;
    assert!((1..=2).contains(&wrong), "the kept password tried {wrong} times");
    assert!(wrong < wrenway_fakes::zyxel_nwa::RETRY_COUNT);
    assert_eq!(offered(&core, &id).await["status"]["adoption"]["why"], adoption["why"]);

    // Adopted again with the password on its label: a new password kept, its Wi-Fi set.
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted", "{item}");
    assert!(unit.saved_config().contains("ssid Attic Loft"), "{}", unit.saved_config());
    let (_, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(Some(kept["admin_password"].clone()), unit.password().map(Value::from), "the router's, kept anew");
    assert_ne!(kept["admin_password"], before["admin_password"]);
}

/// What the sheet of `id` shows of its Wi-Fi now.
async fn radio(core: &TestCore, id: &str) -> Value {
    core.get(&format!("/api/v1/infrastructure/{id}")).await.1["status"]["adoption"]["radio"].clone()
}

/// A unit that misses one answer while a new Wi-Fi is set on it, as a lab unit busy with its radios
/// did (#297), shows its Wi-Fi under way, never a failure, until the next try sets it. One that
/// misses two in a row shows the failure.
#[tokio::test]
async fn an_nwa_that_misses_one_answer_shows_its_wifi_under_way_until_the_next_try_sets_it() {
    use wrenway_fakes::zyxel_nwa::Fault;
    let (core, unit, id) = an_nwa_once_activated().await;
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    let path = format!("/api/v1/infrastructure/{id}");
    until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;

    unit.fail_at(Fault::Misses("show running-config".into(), 1));
    let (status, renamed) = core.patch("/api/v1/wifi", json!({ "spec": { "name": "Attic Loft" } })).await;
    assert_eq!(status, 200, "{renamed}");
    let started = std::time::Instant::now();
    loop {
        let radio = radio(&core, &id).await;
        assert_eq!(radio.get("failure"), None, "{radio}");
        if radio["current"] == true && unit.saved_config().contains("ssid Attic Loft") {
            break;
        }
        assert_eq!(radio["updating"], true, "under way: {radio}");
        assert!(started.elapsed() < std::time::Duration::from_secs(30), "never set: {radio}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(unit.missed(), 1, "it missed one");

    // Two in a row: the second shows.
    unit.fail_at(Fault::Misses("show running-config".into(), 2));
    core.patch("/api/v1/wifi", json!({ "spec": { "name": "Cellar Nook" } })).await;
    let item = until(&core, &path, |i| i["status"]["adoption"]["radio"]["failure"].is_string()).await;
    assert_eq!(unit.missed(), 3);
    let radio = &item["status"]["adoption"]["radio"];
    assert_eq!((&radio["current"], &radio["updating"]), (&json!(false), &json!(false)), "{radio}");
    assert!(radio["failure"].as_str().unwrap().contains("`show running-config` got no answer"), "{radio}");

    // Answered again: set, and the failure gone.
    let item = until(&core, &path, |i| i["status"]["adoption"]["radio"]["current"] == true).await;
    assert_eq!(item["status"]["adoption"]["radio"].get("failure"), None, "{item}");
    assert!(unit.saved_config().contains("ssid Cellar Nook"), "{}", unit.saved_config());
}

/// An NWA whose adoption the router was cut off from in the middle of turning its cloud management
/// off, after it took the router's password, the core started again on its store (#309): gives the
/// new core, the unit, its id and the password the router set on it.
async fn cut_off_after_its_password(
    db: &std::path::Path,
) -> (TestCore, wrenway_fakes::zyxel_nwa::ZyxelNwa, String, String) {
    let (unit, id, password) = crate::support::until_a_power_cut(async || {
        let mut core = TestCore::start_on(db).await;
        assert_eq!(core.client.save_password(crate::support::PASSWORD).await.0, 201);
        let unit = core.zyxel_nwa("127.0.5.61", NWA, 2, LABEL).await;
        let id = offered_nwa(&core).await;
        unit.fail_at(wrenway_fakes::zyxel_nwa::Fault::SlowToEnter("netconf".into(), 60_000));
        let (status, job) =
            core.post(&format!("/api/v1/infrastructure/{id}/adopt"), json!({ "label_password": LABEL })).await;
        assert_eq!(status, 202, "{job}");
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["step"] == "cloud")
            .await;
        let password = unit.password().expect("the router's, taken");
        let stored = crate::support::store_on_disk(db);
        assert!(stored.contains(&password), "kept before it was sent");
        assert!(stored.contains(LABEL), "and the label's, which it signed in with");
        (unit, id, password)
    });
    unit.heal();

    let mut core = TestCore::start_on(db).await;
    assert_eq!(core.client.sign_in(crate::support::PASSWORD).await.0, 204);
    core.plug_zyxel_nwa(&unit, "127.0.5.61", NWA, 2).await;
    (core, unit, id, password)
}

/// The NWA's id, once it is offered.
async fn offered_nwa(core: &TestCore) -> String {
    let list = until(core, "/api/v1/infrastructure", |l| {
        l["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["status"]["hardware_address"] == NWA && i["status"]["adoption"]["state"] == "offered")
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == NWA).unwrap();
    item["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn an_adoption_cut_off_by_a_restart_shows_the_password_it_set_and_is_tried_again_from_there() {
    let dir = tempfile::tempdir().unwrap();
    let (core, unit, id, password) = cut_off_after_its_password(&dir.path().join("store.sqlite")).await;
    let path = format!("/api/v1/infrastructure/{id}");
    let item = until(&core, &path, |i| i["status"]["adoption"]["retry"] == true).await;
    assert_eq!(item["status"]["adoption"]["state"], "failed", "{item}");
    assert_eq!(item["status"]["adoption"]["why"], "Turn off cloud management didn't finish: the router restarted.");
    assert_eq!(item["status"]["adoption"]["recovery_password_available"], true);
    assert!(!item.to_string().contains(&password));
    assert_eq!(core.get(&format!("{path}/admin-password")).await.1["admin_password"], password);

    // Try again, with no label password: signed in with the router's, from where it was cut off.
    let job = adopt_with(&core, &id, "").await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let found: Vec<&str> = job["status"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["found_done"] == true)
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(found[..2], ["sign_in", "password"], "signed in with the password it kept: {job}");
    assert_eq!(unit.password(), Some(password.clone()));
    assert!(unit.saved());
    let item = until(&core, &path, |i| i["status"]["adoption"]["state"] == "adopted").await;
    assert_eq!(item["status"]["adoption"].get("recovery_password_available"), None);
    assert_eq!(core.get(&format!("{path}/admin-password")).await.1["admin_password"], password);
}

#[tokio::test]
async fn one_reset_after_an_adoption_was_cut_off_is_tried_again_with_the_label_password_it_kept() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let (core, unit, id, _) = cut_off_after_its_password(&db).await;
    until(&core, &format!("/api/v1/infrastructure/{id}"), |i| i["status"]["adoption"]["retry"] == true).await;
    // Back at the password on its label: the router's is refused, and the label's it kept is taken.
    unit.factory_reset();
    let job = adopt_with(&core, &id, "").await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let password = unit.password().expect("the router's again");
    assert_eq!(core.get(&format!("/api/v1/infrastructure/{id}/admin-password")).await.1["admin_password"], password);
    drop(core);
    use wrenway_core::store::Store;
    let state = wrenway_core::store::SqliteStore::open(&db).unwrap().state().unwrap();
    assert!(state.retries.is_empty(), "the label's password with the rest, forgotten once adopted");
}

/// An NWA adopted by the OpenWrt driver, switched back to its own firmware and factory reset (#314):
/// at the same hardware address and lease, its web pages show another identity key than the one
/// pinned for the OpenWrt, and it asks for its address as an NWA again. The router signs in to it no
/// more, reads it as one never adopted, which makes it an NWA, and offers it, to be adopted again by
/// the NWA driver with the password on its label.
#[tokio::test]
async fn an_adopted_openwrt_access_point_back_on_its_zyxel_firmware_is_offered_and_adopted_as_an_nwa() {
    let mut core = TestCore::signed_in().await;
    // Its firmware once it is back on it, which answers nothing until then.
    let unit = wrenway_fakes::zyxel_nwa::ZyxelNwa::factory(LABEL, 3);
    core.serve_zyxel_nwa(&unit, "127.0.5.61").await;
    let openwrt = core.openwrt("127.0.5.61", NWA, 2).await;
    openwrt.lay_out_as_an_access_point();
    core.mock.report(crate::links::heard(&[(NWA, 2)]));
    core.mock.report(Observation::presence(Presence::online(NWA, None)));
    let list = until(&core, "/api/v1/infrastructure", |l| {
        l["items"].as_array().unwrap().iter().any(|i| {
            i["status"]["hardware_address"] == NWA
                && i["status"]["model"] == "OpenWrt access point"
                && i["status"]["adoption"]["state"] == "offered"
        })
    })
    .await;
    let item = list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == NWA).unwrap();
    let id = item["id"].as_str().unwrap().to_string();
    let path = format!("/api/v1/infrastructure/{id}");
    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;
    let kept = openwrt.password();

    // Back on its own firmware, reset: another identity key where the OpenWrt's was, and its
    // hostname as an NWA.
    openwrt.new_certificate();
    core.cable_zyxel_nwa("127.0.5.61", NWA, 2);
    let (status, checked) = core.post(&format!("{path}/check"), json!({})).await;
    assert_eq!((status, &checked["status"]["check_failure"]["reason"]), (200, &json!("pin")), "{checked}");

    let item =
        until(&core, &path, |i| i["status"]["model"] == "NWA50AX PRO" && i["status"]["adoption"]["state"] == "offered")
            .await;
    let adoption = &item["status"]["adoption"];
    assert_eq!(adoption["why"], "Adopt it again with the password on its label.", "{item}");
    assert_eq!(adoption["asks_label_password"], true);
    assert_eq!(unit.sign_ins(), 0, "nothing sent before Adopt");
    assert_eq!(openwrt.password(), kept);

    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(
        (&item["status"]["adoption"]["state"], &item["status"]["model"]),
        (&json!("adopted"), &json!("NWA50AX PRO"))
    );
    let (_, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(Some(kept["admin_password"].clone()), unit.password().map(Value::from), "the NWA's, kept");
}

/// An adopted NWA with OpenWrt put on it: at the same hardware address, but at OpenWrt's factory
/// address and no longer at its lease. The router takes it for what it runs now, and offers it to be
/// adopted by the OpenWrt driver, with no password from its label.
#[tokio::test]
async fn an_adopted_nwa_with_openwrt_put_on_it_is_offered_and_adopted_as_an_openwrt_access_point() {
    let mut core = TestCore::signed_in().await;
    let unit = wrenway_fakes::zyxel_nwa::ZyxelNwa::factory(LABEL, 3);
    core.serve_zyxel_nwa(&unit, "127.0.5.61").await;
    // Tells the OpenWrt driver its port, and is gone before anything finds it.
    core.openwrt("127.0.5.63", NWA, 2).await;
    core.mock.remove_factory("192.168.1.1", NWA);
    core.cable_zyxel_nwa("127.0.5.61", NWA, 2);
    let id = offered_nwa(&core).await;
    let path = format!("/api/v1/infrastructure/{id}");
    assert_eq!(adopt(&core, &id).await["status"]["state"], "done");
    until(&core, &path, |i| i["status"]["check"] == "passed").await;
    let kept = unit.password();

    // Its own firmware answers no more; OpenWrt does, at its factory address.
    core.stop_answering();
    core.mock.report(Observation::presence(Presence::offline(NWA)));
    let openwrt = core.openwrt("127.0.5.62", NWA, 2).await;
    openwrt.lay_out_as_an_access_point();
    core.mock.report(crate::links::heard(&[(NWA, 3)]));

    let item = until(&core, &path, |i| {
        i["status"]["model"] == "OpenWrt access point" && i["status"]["adoption"]["state"] == "offered"
    })
    .await;
    assert_eq!(item["spec"]["kind"], "access_point");
    assert_ne!(item["status"]["adoption"]["asks_label_password"], true, "{item}");
    assert_eq!(unit.password(), kept);

    let (status, job) = core.post(&format!("{path}/adopt"), json!({})).await;
    assert_eq!(status, 202, "{job}");
    let job =
        until(&core, &format!("/api/v1/jobs/{}", job["id"].as_str().unwrap()), |j| j["status"]["state"] != "running")
            .await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted", "{item}");
    let (_, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(Some(kept["admin_password"].clone()), openwrt.password().map(Value::from), "the OpenWrt's, kept");
}
