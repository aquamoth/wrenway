//! A device's likely operating system (#224), in its observed status, from each thing the device
//! sent: its DHCP client's vendor class and the options it asked for (with its lease), the name it
//! gave for itself, and the browser someone signed in from on it. It is never its spec: an icon of its
//! own stays as it was. Which system each example tells is `likely_os`'s unit tests'.

use reqwest::{Method, header::USER_AGENT};
use serde_json::{Value, json};
use wrenway_hal::{DhcpClient, Lease, Observation};

use crate::support::{PASSWORD, TestCore};

const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1";

/// The HAL reports a lease of `mac` named `hostname`, with what its DHCP client sent; gives the device
/// once the core lists it with that likely system.
async fn leased(core: &TestCore, mac: &str, hostname: &str, client: Option<DhcpClient>, os: Value) -> Value {
    core.mock.report(Observation::lease(Lease {
        hardware_address: mac.into(),
        ip_address: "192.0.2.10".into(),
        hostname: Some(hostname.into()),
        granted: None,
        asked_again: false,
        client,
    }));
    let list = core
        .get_until("/api/v1/devices", |list| {
            list["items"].as_array().unwrap().iter().any(|d| {
                d["status"]["hardware_addresses"][0] == mac
                    && d["status"]["hostname"] == hostname
                    && d["status"]["likely_os"] == os
            })
        })
        .await;
    list["items"].as_array().unwrap().iter().find(|d| d["status"]["hardware_addresses"][0] == mac).unwrap().clone()
}

fn vendor_class(class: &str) -> Option<DhcpClient> {
    Some(DhcpClient { vendor_class: Some(class.into()), parameter_request_list: vec![] })
}

fn asking_for(list: &[u8]) -> Option<DhcpClient> {
    Some(DhcpClient { vendor_class: None, parameter_request_list: list.to_vec() })
}

#[tokio::test]
async fn the_dhcp_vendor_class_tells_a_devices_likely_system_in_its_status_not_its_spec() {
    let core = TestCore::activated().await;

    let laptop = leased(&core, "02:00:00:00:00:01", "laptop", vendor_class("MSFT 5.0"), json!("windows")).await;
    let phone = leased(&core, "02:00:00:00:00:02", "phone", vendor_class("android-dhcp-14"), json!("android")).await;

    assert_eq!(laptop["status"]["likely_os"], "windows");
    assert_eq!(laptop["spec"], json!({ "name": "laptop", "group": "untrusted", "paused": false }), "no icon set");
    assert_eq!(phone["status"]["likely_os"], "android");
}

#[tokio::test]
async fn the_options_a_dhcp_client_asked_for_tell_a_devices_likely_system() {
    let core = TestCore::activated().await;

    let phone =
        leased(&core, "02:00:00:00:00:01", "phone", asking_for(&[1, 121, 3, 6, 15, 119, 252]), json!("ios")).await;
    let desktop = leased(
        &core,
        "02:00:00:00:00:02",
        "desktop",
        asking_for(&[1, 3, 6, 12, 15, 33, 42, 114, 119, 120, 121]),
        json!("linux"),
    )
    .await;

    assert_eq!(phone["status"]["likely_os"], "ios");
    assert_eq!(desktop["status"]["likely_os"], "linux");
}

#[tokio::test]
async fn the_hostname_tells_a_devices_likely_system_and_a_plain_one_tells_nothing() {
    let core = TestCore::activated().await;

    let desktop = leased(&core, "02:00:00:00:00:01", "DESKTOP-4F2K9QZ", None, json!("windows")).await;
    let tablet = leased(&core, "02:00:00:00:00:02", "tablet", None, Value::Null).await;

    assert_eq!(desktop["status"]["likely_os"], "windows");
    assert_eq!(tablet["status"]["likely_os"], Value::Null);
}

#[tokio::test]
async fn a_lease_that_says_nothing_of_the_client_keeps_what_it_sent_before() {
    let core = TestCore::activated().await;
    leased(&core, "02:00:00:00:00:01", "laptop", vendor_class("MSFT 5.0"), json!("windows")).await;

    // Told again from the lease file, as a HAL that starts does, with nothing of the client.
    let again = leased(&core, "02:00:00:00:00:01", "laptop-2", None, json!("windows")).await;

    assert_eq!(again["status"]["likely_os"], "windows");
}

#[tokio::test]
async fn signing_in_from_a_device_tells_its_likely_system_by_the_browser_and_clients_hear_it() {
    let core = TestCore::signed_in().await;
    let (tablet, on_the_tablet) = core.device_browser("02:00:00:00:00:01", "tablet", "127.0.2.1").await;
    core.report_lease_at("02:00:00:00:00:02", "laptop", "127.0.2.2").await;
    let path = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    assert_eq!(tablet["status"]["likely_os"], Value::Null);
    let mut live = core.live().await;
    live.subscribe("devices").await;

    let mut browser = on_the_tablet.clone();
    browser.session = None;
    let response = browser
        .write(Method::POST, "/api/v1/accounts/root/sessions")
        .header(USER_AGENT, IPHONE)
        .json(&json!({ "password": PASSWORD }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 204);
    assert_eq!(core.get(&path).await.1["status"]["likely_os"], "ios");
    let (_, list) = core.get("/api/v1/devices").await;
    let laptop =
        list["items"].as_array().unwrap().iter().find(|d| d["status"]["hostname"] == "laptop").unwrap().clone();
    assert_eq!(laptop["status"]["likely_os"], Value::Null, "only the device signed in from");
    let mut heard = false;
    for _ in 0..10 {
        let message = live.next().await;
        if message.to_string().contains("\"likely_os\":\"ios\"") {
            heard = true;
            break;
        }
    }
    assert!(heard, "clients hear the device");
}

#[tokio::test]
async fn saving_the_admin_password_from_a_device_tells_its_likely_system_by_the_browser() {
    let core = TestCore::start().await;
    let (laptop, on_the_laptop) = core.device_browser("02:00:00:00:00:01", "laptop", "127.0.2.1").await;
    let firefox_on_linux = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";

    let response = on_the_laptop
        .write(Method::POST, "/api/v1/accounts")
        .header(USER_AGENT, firefox_on_linux)
        .json(&json!({ "spec": { "password": PASSWORD } }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 201);
    let path = format!("/api/v1/devices/{}", laptop["id"].as_str().unwrap());
    let mut signed_in = on_the_laptop.clone();
    signed_in.session = crate::support::session_cookie(&response);
    assert_eq!(signed_in.get(&path).await.1["status"]["likely_os"], "linux");
}

#[tokio::test]
async fn a_browser_that_signs_in_from_no_device_tells_nothing_and_a_device_without_one_keeps_its_guess() {
    let core = TestCore::signed_in().await;
    let desktop = leased(&core, "02:00:00:00:00:01", "DESKTOP-4F2K9QZ", None, json!("windows")).await;

    let response = core
        .anonymous()
        .write(Method::POST, "/api/v1/accounts/root/sessions")
        .header(USER_AGENT, IPHONE)
        .json(&json!({ "password": PASSWORD }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 204);
    let path = format!("/api/v1/devices/{}", desktop["id"].as_str().unwrap());
    assert_eq!(core.get(&path).await.1["status"]["likely_os"], "windows");
}

#[tokio::test]
async fn an_icon_of_its_own_stays_beside_the_likely_system() {
    let core = TestCore::activated().await;
    let laptop = leased(&core, "02:00:00:00:00:01", "laptop", vendor_class("MSFT 5.0"), json!("windows")).await;
    let path = format!("/api/v1/devices/{}", laptop["id"].as_str().unwrap());

    let (status, set) = core.patch(&path, json!({ "spec": { "icon": "tabler:device-gamepad-2" } })).await;

    assert_eq!(status, 200);
    assert_eq!(
        (&set["spec"]["icon"], &set["status"]["likely_os"]),
        (&json!("tabler:device-gamepad-2"), &json!("windows"))
    );
}
