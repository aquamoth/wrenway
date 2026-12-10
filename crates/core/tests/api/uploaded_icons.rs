//! An image of one's own as a device's or an access group's icon (#225): uploaded, kept as a PNG the
//! core encoded itself (square, at most 256 pixels a side, nothing of the upload's but its pixels),
//! served by its hash, named in a spec as `upload:<hash>`, and kept while any revision names it. Every
//! test image is made here, never a real photo.

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use reqwest::{Method, Response};
use serde_json::{Value, json};

use crate::support::{Client, PASSWORD, TestCore};

const ICONS: &str = "/api/v1/icons";

/// A `width` by `height` image in `format`: a gradient, so it neither compresses to nothing nor is
/// the same as another size.
fn image(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let picture =
        RgbaImage::from_fn(width, height, |x, y| Rgba([(x * 7) as u8, (y * 5) as u8, ((x + y) * 3) as u8, 255]));
    let mut bytes = Cursor::new(Vec::new());
    match format {
        // JPEG has no alpha.
        ImageFormat::Jpeg => image::DynamicImage::ImageRgba8(picture).to_rgb8().write_to(&mut bytes, format),
        _ => picture.write_to(&mut bytes, format),
    }
    .unwrap();
    bytes.into_inner()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    image(width, height, ImageFormat::Png)
}

/// The CRC of a PNG chunk, over its type and data.
fn crc(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { 0xedb8_8320 ^ (crc >> 1) } else { crc >> 1 };
        }
    }
    !crc
}

/// A PNG chunk of `kind` holding `data`.
fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    let start = chunk.len();
    chunk.extend_from_slice(kind);
    chunk.extend_from_slice(data);
    chunk.extend_from_slice(&crc(&chunk[start..]).to_be_bytes());
    chunk
}

/// Each chunk of the PNG `png`, by its type, in order.
fn chunks(png: &[u8]) -> Vec<String> {
    let mut kinds = Vec::new();
    let mut at = 8;
    while at + 8 <= png.len() {
        let length = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        kinds.push(String::from_utf8_lossy(&png[at + 4..at + 8]).into_owned());
        at += 12 + length;
    }
    kinds
}

/// `png` with `extra` chunks right after its header (IHDR, the first chunk, 25 bytes in all).
fn with_chunks(png: &[u8], extra: &[Vec<u8>]) -> Vec<u8> {
    let (head, rest) = png.split_at(8 + 25);
    [head.to_vec(), extra.concat(), rest.to_vec()].concat()
}

/// A PNG whose header says it is `width` by `height` pixels, with a pixel's worth of data: a
/// decompression bomb's header, as a client may send it.
fn png_claiming(width: u32, height: u32) -> Vec<u8> {
    let small = png(1, 1);
    let mut header = width.to_be_bytes().to_vec();
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&small[8 + 8 + 8..8 + 8 + 13]);
    let mut claimed = small[..8].to_vec();
    claimed.extend(chunk(b"IHDR", &header));
    claimed.extend_from_slice(&small[8 + 25..]);
    claimed
}

/// Uploads `bytes` as a client does, with `content_type`: the status and the answer.
async fn upload_as(client: &Client, bytes: Vec<u8>, content_type: &str) -> (u16, Value) {
    let response = client.write(Method::POST, ICONS).header("Content-Type", content_type).body(bytes).send().await;
    let response = response.unwrap();
    (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
}

async fn upload(core: &TestCore, bytes: Vec<u8>) -> (u16, Value) {
    upload_as(&core.client, bytes, "image/png").await
}

/// Uploads `bytes`, which it must take, and answers the icon's name.
async fn uploaded(core: &TestCore, bytes: Vec<u8>) -> String {
    let (status, icon) = upload(core, bytes).await;
    assert!(status == 201 || status == 200, "{status} {icon}");
    icon["status"]["icon"].as_str().unwrap().to_owned()
}

/// The image an icon's name points at, as served.
async fn served(client: &Client, icon: &str) -> Response {
    let hash = icon.strip_prefix("upload:").unwrap();
    client.request(Method::GET, &format!("{ICONS}/{hash}")).send().await.unwrap()
}

async fn served_status(core: &TestCore, icon: &str) -> u16 {
    served(&core.client, icon).await.status().as_u16()
}

fn hex_sha256(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The summary of each revision, newest first.
async fn summaries(core: &TestCore) -> Vec<String> {
    let (_, revisions) = core.get("/api/v1/revisions").await;
    revisions["items"].as_array().unwrap().iter().map(|r| r["status"]["summary"].as_str().unwrap().into()).collect()
}

async fn tablet(core: &TestCore) -> String {
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap())
}

#[tokio::test]
async fn an_upload_is_kept_as_a_square_png_of_at_most_256_pixels_named_by_its_hash_and_served_for_good() {
    let core = TestCore::activated().await;

    let (status, answer) = upload(&core, image(400, 300, ImageFormat::Jpeg)).await;

    assert_eq!(status, 201, "{answer}");
    let hash = answer["id"].as_str().unwrap().to_owned();
    assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{hash}");
    assert_eq!(answer, json!({ "id": hash, "status": { "icon": format!("upload:{hash}") } }));
    let response = served(&core.client, &format!("upload:{hash}")).await;
    assert_eq!(response.status(), 200);
    let headers = response.headers().clone();
    assert_eq!(headers["content-type"], "image/png");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(headers["cache-control"], "private, max-age=31536000, immutable");
    let kept = response.bytes().await.unwrap();
    assert_eq!(hex_sha256(&kept), hash, "named by the SHA-256 of the PNG kept");
    let picture = image::load_from_memory_with_format(&kept, ImageFormat::Png).unwrap();
    assert_eq!((picture.width(), picture.height()), (256, 256), "cropped square, then made smaller");

    let (again, same) = upload(&core, image(400, 300, ImageFormat::Jpeg)).await;
    assert_eq!((again, &same["id"]), (200, &json!(hash)), "the same image again is the one kept already");

    for (bytes, side) in [(png(40, 20), 20), (image(300, 900, ImageFormat::WebP), 256), (png(256, 256), 256)] {
        let icon = uploaded(&core, bytes).await;
        let kept = served(&core.client, &icon).await.bytes().await.unwrap();
        let picture = image::load_from_memory_with_format(&kept, ImageFormat::Png).unwrap();
        assert_eq!((picture.width(), picture.height()), (side, side), "never made larger");
    }
}

#[tokio::test]
async fn the_png_kept_holds_nothing_of_the_upload_but_its_pixels() {
    let core = TestCore::activated().await;
    let text = chunk(b"tEXt", b"Comment\0<script>alert(1)</script>");
    let exif = chunk(b"eXIf", b"MM\0*\0\0\0\x08\0\0");
    let upload = with_chunks(&png(64, 64), &[text, exif]);
    assert_eq!(chunks(&upload)[..3], ["IHDR", "tEXt", "eXIf"]);

    let icon = uploaded(&core, upload).await;

    let kept = served(&core.client, &icon).await.bytes().await.unwrap();
    let mut kinds = chunks(&kept);
    kinds.dedup();
    assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);
    assert!(!kept.windows(8).any(|w| w == b"<script>"));
}

#[tokio::test]
async fn a_device_and_a_group_use_an_uploaded_icon_replace_it_and_take_it_away_each_a_revision() {
    let core = TestCore::activated().await;
    let path = tablet(&core).await;
    let (first, second) = (uploaded(&core, png(64, 64)).await, uploaded(&core, png(80, 80)).await);

    let (status, used) = core.patch(&path, json!({ "spec": { "icon": first } })).await;
    assert_eq!((status, &used["spec"]["icon"]), (200, &json!(first)));
    assert_eq!(core.get(&path).await.1["spec"]["icon"], json!(first));
    let (status, replaced) = core.patch(&path, json!({ "spec": { "icon": second } })).await;
    assert_eq!((status, &replaced["spec"]["icon"]), (200, &json!(second)));
    let (status, removed) = core.patch(&path, json!({ "spec": { "icon": null } })).await;
    assert_eq!((status, removed["spec"].get("icon")), (200, None));

    let (status, group) = core.patch("/api/v1/groups/visitors", json!({ "spec": { "icon": first } })).await;
    assert_eq!((status, &group["spec"]["icon"]), (200, &json!(first)));

    assert_eq!(
        summaries(&core).await[..4],
        [
            "Changed the icon of access group \"Visitors\"",
            "Gave device \"tablet\" its default icon",
            "Changed the icon of device \"tablet\"",
            "Changed the icon of device \"tablet\"",
        ]
    );
    for icon in [&first, &second] {
        assert_eq!(served_status(&core, icon).await, 200, "a revision names it: it is kept");
    }
    let rolled_back = core.post("/api/v1/revisions/2/rollback", json!({})).await;
    assert_eq!(rolled_back.0, 201);
    assert_eq!(core.get(&path).await.1["spec"]["icon"], json!(first), "a rollback brings it back");
}

#[tokio::test]
async fn a_changeset_names_an_uploaded_icon_as_a_single_write_does() {
    let core = TestCore::activated().await;
    let icon = uploaded(&core, png(32, 32)).await;
    let operations = json!([{ "op": "update_group", "id": "home", "spec": { "icon": icon } }]);

    let (status, preview) =
        core.post("/api/v1/changesets/preview", json!({ "spec": { "operations": operations } })).await;
    assert_eq!((status, &preview["status"]["summary"]), (200, &json!("Changed the icon of access group \"Home\"")));
    let (status, _) = core.post("/api/v1/changesets", json!({ "spec": preview["spec"] })).await;
    assert_eq!(status, 201);
    assert_eq!(core.get("/api/v1/groups/home").await.1["spec"]["icon"], json!(icon));
}

#[tokio::test]
async fn a_group_the_owner_creates_takes_an_uploaded_icon_only_while_it_is_kept() {
    let core = TestCore::activated().await;
    let icon = uploaded(&core, png(24, 24)).await;
    let missing = format!("upload:{}", "cd".repeat(32));

    let (status, refused) = core.post("/api/v1/groups", json!({ "spec": { "name": "Kids", "icon": missing } })).await;
    assert_eq!((status, &refused["code"]), (422, &json!("no_such_icon")));
    let (status, kids) = core.post("/api/v1/groups", json!({ "spec": { "name": "Kids", "icon": icon } })).await;
    assert_eq!((status, &kids["spec"]["icon"]), (201, &json!(icon)), "{kids}");
}

#[tokio::test]
async fn an_upload_too_large_not_an_image_that_doesnt_decode_or_of_too_many_pixels_is_refused() {
    let core = TestCore::activated().await;
    let truncated = {
        let whole = png(200, 200);
        whole[..whole.len() / 2].to_vec()
    };
    let gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;".to_vec();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#.to_vec();
    let not_an_image = json!({ "code": "not_an_image", "message": "Choose a PNG, JPEG or WebP image." });
    let unreadable = json!({ "code": "unreadable_image", "message": "This image is damaged: choose another." });
    let too_many = json!({
        "code": "too_many_pixels",
        "message": "This image has too many pixels: choose one of at most 16 megapixels."
    });
    let too_large = json!({ "code": "too_large", "message": "This image is larger than 1 MB: choose a smaller one." });

    for (what, bytes, content_type, answer) in [
        ("too large", vec![0u8; 1024 * 1024 + 1], "image/png", (413, too_large)),
        ("too large, though a PNG", [png(8, 8), vec![0u8; 1024 * 1024]].concat(), "image/png", (413, json!(null))),
        ("text", b"hello".to_vec(), "text/plain", (422, not_an_image.clone())),
        ("SVG", svg, "image/svg+xml", (422, not_an_image.clone())),
        ("GIF", gif, "image/gif", (422, not_an_image)),
        ("nothing", vec![], "image/png", (422, json!(null))),
        ("cut short", truncated, "image/png", (422, unreadable.clone())),
        ("a PNG's signature alone", png(1, 1)[..8].to_vec(), "image/png", (422, unreadable)),
        ("a bomb's header", png_claiming(20_000, 20_000), "image/png", (422, too_many.clone())),
        ("just too many", png_claiming(4097, 4096), "image/png", (422, too_many)),
    ] {
        let (status, refused) = upload_as(&core.client, bytes, content_type).await;
        match answer {
            (expected, Value::Null) => assert_eq!(status, expected, "{what}: {refused}"),
            answer => assert_eq!((status, refused), answer, "{what}"),
        }
    }
}

#[tokio::test]
async fn an_icon_named_for_an_image_not_kept_or_a_hash_of_another_form_is_refused() {
    let core = TestCore::activated().await;
    let path = tablet(&core).await;
    let missing = format!("upload:{}", "ab".repeat(32));

    let (status, refused) = core.patch(&path, json!({ "spec": { "icon": missing } })).await;
    assert_eq!(
        (status, refused),
        (422, json!({ "code": "no_such_icon", "message": "That image isn't on the router: upload it again." }))
    );
    for icon in [format!("upload:{}", "AB".repeat(32)), "upload:ab".into(), format!("upload:{}", "ab".repeat(33))] {
        let (status, refused) = core.patch(&path, json!({ "spec": { "icon": icon } })).await;
        assert_eq!((status, &refused["code"]), (422, &json!("invalid_icon")), "{icon}");
    }
    let changeset =
        json!({ "spec": { "operations": [{ "op": "update_group", "id": "home", "spec": { "icon": missing } }] } });
    let (status, refused) = core.post("/api/v1/changesets/preview", changeset).await;
    assert_eq!((status, &refused["code"]), (422, &json!("no_such_icon")));
}

#[tokio::test]
async fn an_icon_is_served_only_by_a_well_formed_hash_of_one_kept() {
    let core = TestCore::activated().await;

    let (status, gone) = core.get(&format!("{ICONS}/{}", "ab".repeat(32))).await;
    assert_eq!((status, &gone["code"]), (404, &json!("no_such_icon")));
    for hash in ["AB".repeat(32), "ab".into(), "..%2Fstore.sqlite".into(), "ab".repeat(33)] {
        let (status, refused) = core.get(&format!("{ICONS}/{hash}")).await;
        assert_eq!((status, &refused["code"]), (400, &json!("invalid_request")), "{hash}");
    }
}

#[tokio::test]
async fn uploading_and_reading_an_icon_need_a_session_once_the_admin_password_exists_as_the_rest_of_the_api() {
    let core = TestCore::start().await;
    let icon = uploaded(&core, png(16, 16)).await;
    assert_eq!(served_status(&core, &icon).await, 200, "before the password, as everything else");

    let mut core = core;
    core.client.save_password(PASSWORD).await;

    let anonymous = core.anonymous();
    assert_eq!(upload_as(&anonymous, png(16, 16), "image/png").await.0, 401);
    assert_eq!(served(&anonymous, &icon).await.status(), 401);
    let forged = core.client.request(Method::POST, ICONS).body(png(16, 16)).send().await.unwrap();
    assert_eq!(forged.status(), 403, "a write needs the anti-forgery header");
    assert_eq!(served_status(&core, &icon).await, 200);
}

#[tokio::test]
async fn an_image_no_revision_names_is_removed_at_the_next_start_and_one_any_names_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    let path = tablet(&core).await;
    // Before Activate the current state alone names one; it is no revision.
    let before_activate = uploaded(&core, png(10, 10)).await;
    core.patch(&path, json!({ "spec": { "icon": before_activate } })).await;
    assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
    let unused = uploaded(&core, png(12, 12)).await;
    let replaced = uploaded(&core, png(14, 14)).await;
    let now = uploaded(&core, png(16, 16)).await;
    core.patch(&path, json!({ "spec": { "icon": replaced } })).await;
    core.patch(&path, json!({ "spec": { "icon": now } })).await;
    drop(core);

    let mut core = TestCore::start_on(&db).await;
    core.client.sign_in(PASSWORD).await;

    assert_eq!(served_status(&core, &unused).await, 404, "no revision names it");
    for icon in [&before_activate, &replaced, &now] {
        assert_eq!(served_status(&core, icon).await, 200, "{icon}");
    }
}

#[tokio::test]
async fn an_image_nobody_used_for_an_hour_is_removed_with_the_next_upload_and_a_fresh_one_is_left_to_be_used() {
    let core = TestCore::activated().await;
    let path = tablet(&core).await;
    let old = uploaded(&core, png(10, 10)).await;
    let used = uploaded(&core, png(11, 11)).await;
    core.patch(&path, json!({ "spec": { "icon": used } })).await;

    core.mock.set_time("2030-01-01T00:59:00Z".parse().unwrap());
    let fresh = uploaded(&core, png(12, 12)).await;
    assert_eq!(served_status(&core, &old).await, 200, "within the hour it may still be used");

    core.mock.set_time("2030-01-01T01:30:00Z".parse().unwrap());
    uploaded(&core, png(13, 13)).await;

    assert_eq!(served_status(&core, &old).await, 404);
    assert_eq!(served_status(&core, &used).await, 200);
    assert_eq!(served_status(&core, &fresh).await, 200, "uploaded within the hour");
    assert_eq!(core.patch(&path, json!({ "spec": { "icon": fresh } })).await.0, 200);
}

#[tokio::test]
async fn the_configuration_file_carries_the_images_in_use_and_a_restore_brings_them_back() {
    // Made on one router...
    let made = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&made.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    core.post("/api/v1/setup/activate", json!({})).await;
    let path = tablet(&core).await;
    let icon = uploaded(&core, image(120, 90, ImageFormat::Jpeg)).await;
    core.patch(&path, json!({ "spec": { "icon": icon } })).await;
    core.patch("/api/v1/groups/home", json!({ "spec": { "icon": icon } })).await;
    let kept = served(&core.client, &icon).await.bytes().await.unwrap();
    let (status, file, _) = core.client.download(PASSWORD).await;
    assert_eq!(status, 200);
    drop(core);

    // ...restored on one with History, as a revision...
    let dir = tempfile::tempdir().unwrap();
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.save_password(PASSWORD).await;
    core.post("/api/v1/setup/activate", json!({})).await;
    assert_eq!(served_status(&core, &icon).await, 404);

    let (status, window) = core.client.restore("/api/v1/system/restore", &file, PASSWORD, None).await;

    assert_eq!(status, 201, "{window}");
    assert_eq!(core.get("/api/v1/groups/home").await.1["spec"]["icon"], json!(icon));
    assert_eq!(served(&core.client, &icon).await.bytes().await.unwrap(), kept);
    core.post("/api/v1/changesets/pending/confirm", json!({ "id": window["id"] })).await;
    drop(core);
    let mut core = TestCore::start_on(&dir.path().join("store.sqlite")).await;
    core.client.sign_in(PASSWORD).await;
    assert_eq!(served_status(&core, &icon).await, 200, "kept after a restart: the restore's revision names it");
    drop(core);

    // ...and on one at first boot, as the whole store.
    let fresh = tempfile::tempdir().unwrap();
    let core = TestCore::start_on(&fresh.path().join("store.sqlite")).await;
    let (status, _) = core.client.restore("/api/v1/system/restore", &file, PASSWORD, None).await;
    assert_eq!(status, 202);
    assert!(core.starts_again().await);
    drop(core);
    let mut core = TestCore::start_on(&fresh.path().join("store.sqlite")).await;
    core.client.sign_in(PASSWORD).await;
    assert_eq!(served(&core.client, &icon).await.bytes().await.unwrap(), kept);
}

#[test]
fn the_openapi_document_says_how_an_icon_is_uploaded_and_served() {
    let document = serde_json::to_value(wrenway_core::api::openapi()).unwrap();

    let upload = &document["paths"]["/api/v1/icons"]["post"];
    let types: Vec<&String> = upload["requestBody"]["content"].as_object().unwrap().keys().collect();
    assert_eq!(types, ["image/jpeg", "image/png", "image/webp"]);
    for status in ["200", "201", "413", "422"] {
        assert!(upload["responses"][status].is_object(), "{status}");
    }
    let serve = &document["paths"]["/api/v1/icons/{hash}"]["get"];
    assert!(serve["responses"]["200"]["content"]["image/png"].is_object());
    for patch in ["DeviceSpecPatch", "GroupSpecPatch"] {
        let icon = &document["components"]["schemas"][patch]["properties"]["icon"];
        assert_eq!(icon["pattern"], "^(tabler:[a-z0-9]+(-[a-z0-9]+)*|upload:[0-9a-f]{64})$", "{patch}");
        assert_eq!(icon["maxLength"], 71, "{patch}");
    }
}
