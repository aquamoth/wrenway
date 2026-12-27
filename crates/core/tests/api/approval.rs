//! From Activate on, a switch or an access point a driver finds waits for the owner's trust (#487):
//! by its SNMP, at its factory address, by a probe on the LAN, or by the hostname it asks for an
//! address with. Until then the router does nothing to it, and its port carries no VLAN. Trust has it
//! offered, and it is adopted as during setup. The ways the core itself finds one are in the
//! engine's own tests.

use serde_json::{Value, json};
use wrenway_hal::{Observation, Presence};

use crate::{
    links::{THE_APPLIANCE, heard, switch_port},
    openwrt::until,
    support::TestCore,
};

const NEW: &str = "02:00:00:00:00:48";

/// The new item as `core` lists it, once it does: its path and itself.
async fn found(core: &TestCore) -> (String, Value) {
    let new = |list: &Value| {
        list["items"].as_array().unwrap().iter().find(|i| i["status"]["hardware_address"] == NEW).cloned()
    };
    let item = new(&until(core, "/api/v1/infrastructure", |list| new(list).is_some()).await).unwrap();
    (format!("/api/v1/infrastructure/{}", item["id"].as_str().unwrap()), item)
}

/// Has the new item on the box's port `port` wait, `untouched` until the owner trusts it, and adopts it
/// then, with `label` for the password on its label.
async fn waits_then_is_adopted(core: &TestCore, port: u32, untouched: impl Fn() -> bool, label: Option<&str>) {
    let (path, item) = found(core).await;
    // Time for the readings that would offer it, were it trusted.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let (_, waiting) = core.get(&path).await;
    assert_eq!((&item["spec"]["trusted"], &waiting["spec"]["trusted"]), (&json!(false), &json!(false)));
    assert_eq!(waiting["status"]["needs_trust"], true, "{waiting}");
    assert_eq!((&waiting["status"]["adoptable"], &waiting["status"]["adoption"]), (&json!(false), &Value::Null));
    assert_eq!(core.mock.networks().unwrap().trunks, Vec::<u32>::new(), "its port carries no VLAN");
    let groups = core.mock.reachability().unwrap().groups;
    let its: Vec<&str> = groups.iter().filter(|g| g.devices.iter().any(|d| d == NEW)).map(|g| g.id.as_str()).collect();
    assert_eq!(its, ["untrusted"]);
    let adopt = json!({ "label_password": label });
    assert_eq!(core.post(&format!("{path}/adopt"), adopt.clone()).await.0, 422, "trust comes first");
    assert!(untouched(), "nothing is done to it");

    let (status, trusted) = core.patch(&path, json!({ "spec": { "trusted": true } })).await;
    assert_eq!((status, &trusted["status"]["needs_trust"]), (200, &json!(false)), "{trusted}");
    until(core, &path, |i| i["status"]["adoption"]["state"] == "offered").await;
    assert_eq!(core.mock.networks().unwrap().trunks, [port]);
    let (status, job) = core.post(&format!("{path}/adopt"), adopt).await;
    assert_eq!(status, 202, "{job}");
    let job = format!("/api/v1/jobs/{}", job["id"].as_str().unwrap());
    let job = until(core, &job, |j| j["status"]["state"] != "running").await;
    assert_eq!(job["status"]["state"], "done", "{job}");
}

#[tokio::test]
async fn a_switch_found_by_its_snmp_waits() {
    let mut core = TestCore::activated().await;
    let mut ports: Vec<_> = (1..=9).map(|_| switch_port(None, &[], None)).collect();
    ports.push(switch_port(Some(1000), &[THE_APPLIANCE], None));
    let switch = core.gs1900("127.0.5.48", NEW, &ports).await;
    core.mock.report(heard(&[(NEW, 4)]));
    core.mock.report(Observation::presence(Presence::online(NEW, Some("127.0.5.48".into()))));

    waits_then_is_adopted(&core, 4, || switch.log().is_empty(), None).await;
}

#[tokio::test]
async fn a_switch_found_at_its_factory_address_or_by_a_probe_on_the_lan_waits() {
    for at_its_factory_address in [true, false] {
        let mut core = TestCore::activated().await;
        let switch = core.gs108t(NEW, at_its_factory_address, 8).await;

        waits_then_is_adopted(&core, 2, || switch.sign_ins() == 0, None).await;
    }
}

/// The router tells a fresh OpenWrt as a switch or an access point by signing in with OpenWrt's own
/// empty password (ADR 0005), which any device may be sent: it changes nothing on it before Adopt.
#[tokio::test]
async fn an_openwrt_at_its_first_boot_waits() {
    let mut core = TestCore::activated().await;
    let switch = core.openwrt("127.0.5.48", NEW, 2).await;
    core.mock.report(heard(&[(NEW, 2)]));
    core.mock.report(Observation::presence(Presence::online(NEW, None)));

    waits_then_is_adopted(&core, 2, || switch.log().iter().all(|asked| asked == "login taken"), None).await;
}

#[tokio::test]
async fn an_access_point_found_by_the_hostname_it_asks_for_an_address_with_waits() {
    let mut core = TestCore::activated().await;
    let unit = core.zyxel_nwa("127.0.5.48", NEW, 2, "label-password").await;

    waits_then_is_adopted(&core, 2, || unit.sign_ins() == 0, Some("label-password")).await;
}
