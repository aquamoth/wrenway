//! The home's floor plans behind the network map, and where items are placed on it (#419). What an
//! upload is made into, and what is refused, are the module's own tests (`src/floor_plans/tests.rs`).

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use reqwest::Method;
use serde_json::{Value, json};

use crate::support::{Client, PASSWORD, TestCore};

const PLANS: &str = "/api/v1/floor-plans";
const IMAGES: &str = "/api/v1/floor-plans/images";

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let picture = RgbaImage::from_fn(width, height, |x, y| Rgba([x as u8, y as u8, 0, 255]));
    picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
    bytes.into_inner()
}

async fn upload(client: &Client, bytes: Vec<u8>) -> (u16, Value) {
    let response = client.write(Method::POST, IMAGES).body(bytes).send().await.unwrap();
    (response.status().as_u16(), response.json().await.unwrap())
}

/// A plan with an image uploaded for it, and the router placed on it.
async fn arranged(core: &TestCore) -> Value {
    let (status, image) = upload(&core.client, png(300, 200)).await;
    assert_eq!((status, &image["width"], &image["height"]), (201, &json!(300), &json!(200)));
    json!({
        "plans": [{ "id": "ground", "image": image["id"], "x": 10.0, "y": -20.5, "width": 1000.0, "turns": 1, "level": -1 }],
        "places": [
            { "item": { "kind": "infrastructure", "id": "appliance" }, "plan": "ground", "x": 0.25, "y": 0.5 },
            { "item": { "kind": "internet" }, "plan": null, "x": -900.0, "y": 0.0 },
        ],
    })
}

#[tokio::test]
async fn an_arrangement_is_heard_live_and_its_image_served() {
    let core = TestCore::activated().await;
    let mut live = core.live().await;
    live.subscribe("floor_plans").await;
    let nothing = json!({ "spec": { "plans": [], "places": [] }, "status": { "images": [], "measurements": [] } });
    assert_eq!(live.next().await, json!({ "topic": "floor_plans", "kind": "snapshot", "items": [nothing] }));
    let spec = arranged(&core).await;

    let (status, saved) = core.patch(PLANS, json!({ "spec": spec })).await;

    assert_eq!((status, &saved["spec"]), (200, &spec));
    let id = saved["spec"]["plans"][0]["image"].as_str().unwrap().to_owned();
    assert_eq!(saved["status"]["images"], json!([{ "id": id, "width": 300, "height": 200 }]));
    assert_eq!(live.next().await["items"], json!([saved]));
    assert_eq!(core.get(PLANS).await, (200, saved));
    let served = core.client.request(Method::GET, &format!("{IMAGES}/{id}")).send().await.unwrap();
    assert_eq!((served.status().as_u16(), &served.headers()["content-type"]), (200, &"image/png".parse().unwrap()));
    assert_eq!(image::load_from_memory(&served.bytes().await.unwrap()).unwrap().width(), 300);
    assert_eq!(core.get(&format!("{IMAGES}/{}", "0".repeat(64))).await.0, 404);
}

#[tokio::test]
async fn an_arrangement_is_no_revision_and_a_list_left_out_stays() {
    let core = TestCore::activated().await;
    let history = core.get("/api/v1/revisions").await;
    let spec = arranged(&core).await;
    core.patch(PLANS, json!({ "spec": spec })).await;

    let (status, saved) = core.patch(PLANS, json!({ "spec": { "places": [] } })).await;

    assert_eq!((status, &saved["spec"]["plans"], &saved["spec"]["places"]), (200, &spec["plans"], &json!([])));
    assert_eq!(core.get("/api/v1/revisions").await, history);
}

#[tokio::test]
async fn it_takes_a_session_to_see_or_change_it() {
    let core = TestCore::activated().await;
    let anonymous = core.anonymous();
    assert_eq!(anonymous.get(PLANS).await.0, 401);
    assert_eq!(anonymous.patch(PLANS, json!({ "spec": {} })).await.0, 401);
    assert_eq!(upload(&anonymous, png(3, 2)).await.0, 401);

    // Before the admin password exists, nobody is the root account yet.
    let fresh = TestCore::start().await;
    let (status, refusal) = fresh.patch(PLANS, json!({ "spec": {} })).await;
    assert_eq!((status, refusal["code"].as_str()), (401, Some("not_signed_in")));
}

#[tokio::test]
async fn what_is_too_large_or_no_image_is_refused_in_the_routers_words() {
    let core = TestCore::activated().await;

    let (status, refusal) = upload(&core.client, vec![0; 10 * 1024 * 1024 + 1]).await;
    assert_eq!((status, refusal["code"].as_str()), (413, Some("too_large")));
    let (status, refusal) = upload(&core.client, b"%PDF-1.7".to_vec()).await;
    assert_eq!((status, refusal["code"].as_str()), (422, Some("not_an_image")));
}

#[tokio::test]
async fn it_stays_through_a_restart_and_a_restore_of_the_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&store).await;
    core.client.save_password(PASSWORD).await;
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    let (_, file, _) = core.client.download(PASSWORD).await;
    let spec = arranged(&core).await;
    let (_, saved) = core.patch(PLANS, json!({ "spec": spec })).await;

    assert_eq!(core.client.restore("/api/v1/system/restore", &file, PASSWORD, None).await.0, 201);
    assert_eq!(core.get(PLANS).await.1, saved);

    drop(core);
    let mut core = TestCore::start_on(&store).await;
    assert_eq!(core.client.sign_in(PASSWORD).await.0, 204);
    assert_eq!(core.get(PLANS).await.1, saved);
}

const MEASURING: &str = "/api/v1/floor-plans/measuring";
const MEASUREMENTS: &str = "/api/v1/floor-plans/measurements";

#[tokio::test]
async fn a_phone_on_an_openwrt_measures_the_wifi_where_its_owner_stands() {
    use wrenway_fakes::openwrt::{Phone, bssid};
    const ACCESS_POINT: &str = "02:00:00:00:00:42";
    const PHONE: &str = "02:00:00:00:00:01";
    let (core, device, access_point) = crate::speed_tests::a_node().await;
    core.patch(PLANS, json!({ "spec": arranged(&core).await })).await;
    let (_, phone) = core.device_browser(PHONE, "phone", "127.0.2.1").await;
    let spot = json!({ "plan": "ground", "x": 0.25, "y": 0.5 });
    // Its access point heard it at -48, and it hears that at -50, on 2.4 GHz.
    device.radios_from(ACCESS_POINT);
    device.set_running("wireless", "default_radio0", "ieee80211k", json!("1"));
    device.set_running("wireless", "default_radio0", "disabled", json!("0"));
    // It scans only to join, so it has to be sent off to hear anything there (#522).
    let on = |hears| Phone { radio: 0, signal_dbm: -48, hears, scans_to_join: true };
    device.on_its_wifi([(PHONE.to_string(), on(Some(vec![(bssid(ACCESS_POINT, false), -50)])))].into());

    // Asked once a second, as the page does, first before anyone stands anywhere.
    let mut place = Value::Null;
    let mut measuring = Value::Null;
    for _ in 0..120 {
        let (status, now) = phone.put(MEASURING, json!({ "place": place })).await;
        assert_eq!(status, 200, "{now}");
        if !now["on"].is_null() {
            place = spot.clone();
        }
        if now["place"]["done"] == true {
            measuring = now;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    let on = json!({ "access_point": access_point, "band": "2.4", "signal_dbm": -48, "heard_by": "access_point" });
    let signal = json!({ "access_point": access_point, "band": "2.4", "signal_dbm": -50, "heard_by": "phone" });
    let done = json!({ "spot": spot, "signals": [signal], "done": true, "seconds_left": 0 });
    let access_points = [access_point.as_str()];
    let expected = json!({ "trouble": null, "access_points": access_points, "on": on, "place": done });
    assert_eq!(measuring, expected);
    let sent_off = device.log().iter().filter(|line| line.contains("del_client")).count();
    assert_eq!(sent_off, 1);
    let kept = core.get_until(PLANS, |plans| !plans["status"]["measurements"][0].is_null()).await;
    let kept = kept["status"]["measurements"][0].clone();
    assert_eq!((&kept["spot"], &kept["signals"]), (&spot, &json!([signal])));

    // Another one that moved in the home says nothing of it.
    let (status, still) = core.patch(PLANS, json!({ "spec": {}, "moved": ["appliance"] })).await;
    assert_eq!((status, &still["status"]["measurements"]), (200, &json!([kept])));
    let path = format!("{MEASUREMENTS}/{}", kept["id"].as_str().unwrap());
    assert_eq!(core.delete(&path).await.0, 204);
    assert_eq!(core.delete(&path).await.0, 404);
    assert_eq!(core.delete(MEASUREMENTS).await.0, 204, "nothing left to remove");
    assert_eq!(core.get(PLANS).await.1["status"]["measurements"], json!([]));
}

#[tokio::test]
async fn measuring_says_what_is_in_the_way() {
    let core = TestCore::activated().await;
    let trouble = async |client: &Client| client.put(MEASURING, json!({ "place": null })).await.1["trouble"].clone();
    assert_eq!(trouble(&core.client).await, "unknown_device");
    let (_, phone) = core.device_browser("02:00:00:00:00:01", "phone", "127.0.2.1").await;
    for _ in 0..40 {
        if trouble(&phone).await == "no_access_point" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(trouble(&phone).await, "no_access_point");
    let nowhere = json!({ "place": { "plan": "cellar", "x": 0.1, "y": 0.1 } });
    let (status, refusal) = phone.put(MEASURING, nowhere).await;
    assert_eq!((status, &refusal["code"]), (422, &json!("no_such_floor_plan")));
}
