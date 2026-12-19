//! A Zyxel NWA access point at its factory settings (#251): recognised by the hostname it asks for
//! an address with, offered, adopted over SSH with the password on its label, here a fake one on
//! the computer's loopback.

use serde_json::{Value, json};

use crate::support::TestCore;

const NWA: &str = "02:00:00:00:00:61";
const LABEL: &str = "label-password";

/// A factory NWA on the box's port 2, at `127.0.5.61` on the LAN, moving to `127.0.5.62` with its
/// management: gives the core, the unit and its id, once it is offered.
async fn an_nwa() -> (TestCore, wrenway_fakes::zyxel_nwa::ZyxelNwa, String) {
    let mut core = TestCore::signed_in().await;
    let unit = core.zyxel_nwa("127.0.5.61", "127.0.5.62", NWA, 2, LABEL).await;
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
    let (status, job) =
        core.post(&format!("/api/v1/infrastructure/{id}/adopt"), json!({ "label_password": LABEL })).await;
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

    // Its first-setup wizard, finished by hand while it is adopted: the router can't yet.
    let finishing = unit.clone();
    tokio::spawn(async move {
        while finishing.netconf() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        finishing.wizard_finished(true);
    });
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "done", "{job}");
    assert!(unit.saved(), "saved once reached on the management VLAN");
    assert!(
        unit.saved_config().contains(&format!("manager ap vlan vlan-id {} tag", crate::support::INFRASTRUCTURE_VLAN))
    );
    let item = until(&core, &path, |i| i["status"]["check"] == "passed").await;
    assert_eq!(item["status"]["adoption"]["state"], "adopted");
    assert_eq!(item["status"]["ip_address"], "127.0.5.62", "at its lease on the management VLAN");
    let (_, kept) = core.get(&format!("{path}/admin-password")).await;
    assert_eq!(Some(kept["admin_password"].clone()), unit.password().map(Value::from), "the router's, kept");
    assert!(!job.to_string().contains(LABEL), "the label's password is never kept: {job}");
}

#[tokio::test]
async fn an_nwa_whose_first_setup_wizard_isnt_finished_keeps_only_its_new_password() {
    let (core, unit, id) = an_nwa().await;
    let path = format!("/api/v1/infrastructure/{id}");
    let job = adopt(&core, &id).await;
    assert_eq!(job["status"]["state"], "failed", "{job}");
    let why = job["status"]["error"].as_str().unwrap();
    assert!(why.contains("first-setup wizard isn't finished"), "{job}");
    assert!(why.contains("Only its new admin password was saved"), "{job}");
    assert_eq!(unit.reboots(), 1, "restarted without the adoption's changes");
    assert!(unit.running_config().contains("manager ap vlan vlan-id 1 untag"));
    let item = until(&core, &path, |i| i["status"]["adoption"]["recovery_password_available"] == true).await;
    assert_ne!(item["status"]["adoption"]["state"], "adopted");
}
