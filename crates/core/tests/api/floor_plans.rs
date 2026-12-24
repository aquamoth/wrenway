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
        "plans": [{ "id": "ground", "image": image["id"], "x": 10.0, "y": -20.5, "width": 1000.0, "turns": 1 }],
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
    let nothing = json!({ "spec": { "plans": [], "places": [] }, "status": { "images": [] } });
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
