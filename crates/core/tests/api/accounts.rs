use reqwest::Method;
use serde_json::json;

use crate::support::{PASSWORD, TestCore, session_cookie, set_cookie};

const ROOT: &str = r#"{ "id": "root", "spec": { "role": "owner" }, "status": {} }"#;

fn root() -> serde_json::Value {
    serde_json::from_str(ROOT).unwrap()
}

#[tokio::test]
async fn saving_the_password_creates_the_root_account_and_signs_this_browser_in() {
    let core = TestCore::start().await;

    let response = core
        .client
        .write(Method::POST, "/api/v1/accounts")
        .json(&json!({ "spec": { "password": PASSWORD } }))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), 201);
    let cookie = set_cookie(&response).expect("a session cookie");
    let token = session_cookie(&response).unwrap();
    assert!(token.len() >= 32, "a long random token: {cookie}");
    assert_eq!(
        cookie,
        format!("__Host-wrenway-session={token}; Path=/; Max-Age=34560000; HttpOnly; Secure; SameSite=Strict")
    );
    assert_eq!(response.json::<serde_json::Value>().await.unwrap(), root());
    let mut browser = core.anonymous();
    browser.session = Some(token);
    assert_eq!(browser.get("/api/v1/setup").await.1["status"]["password_saved"], true);
    assert_eq!(browser.get("/api/v1/accounts").await, (200, json!({ "items": [root()] })));
}

#[tokio::test]
async fn before_the_password_is_saved_there_is_no_account() {
    let core = TestCore::start().await;

    assert_eq!(core.get("/api/v1/accounts").await, (200, json!({ "items": [] })));
}

#[tokio::test]
async fn a_password_shorter_than_12_characters_is_refused_and_nothing_is_saved() {
    let mut core = TestCore::start().await;

    let answer = core.client.save_password("otter-maple").await;

    let expected = json!({ "code": "password_too_short", "message": "A password needs at least 12 characters." });
    assert_eq!(answer, (422, expected));
    assert_eq!(core.client.session, None, "nobody was signed in");
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["password_saved"], false);
    assert_eq!(core.client.save_password("otter-maple1").await.0, 201, "12 characters is enough");
}

#[tokio::test]
async fn the_browsers_time_zone_saved_with_the_password_is_the_one_schedules_are_told_in() {
    let mut core = TestCore::start().await;

    let response = core
        .client
        .write(Method::POST, "/api/v1/accounts")
        .json(&json!({ "spec": { "password": PASSWORD, "time_zone": "America/New_York" } }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    core.client.session = session_cookie(&response);

    // The mock HAL's clock stands at 2030-01-01T00:00:00Z: 19:00 the evening before in New York.
    let days = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];
    let spec = json!({ "name": "Bedtime", "groups": ["home"], "blocks": [{ "days": days, "start": "21:00", "end": "07:00" }] });
    let (status, created) = core.post("/api/v1/schedules", json!({ "spec": spec })).await;
    assert_eq!(status, 201);
    assert_eq!(created["status"]["next"]["start"], "2029-12-31T21:00:00-05:00");
}

#[tokio::test]
async fn a_time_zone_the_appliance_does_not_know_is_refused_and_nothing_is_saved() {
    let core = TestCore::start().await;

    let answer =
        core.post("/api/v1/accounts", json!({ "spec": { "password": PASSWORD, "time_zone": "Atlantis/Lost" } })).await;

    let expected =
        json!({ "code": "unknown_time_zone", "message": "\"Atlantis/Lost\" isn't a time zone the appliance knows." });
    assert_eq!(answer, (422, expected));
    assert_eq!(core.get("/api/v1/setup").await.1["status"]["password_saved"], false);
}

#[tokio::test]
async fn the_password_is_saved_once() {
    let mut core = TestCore::signed_in().await;

    let answer = core.client.save_password("another-password-entirely").await;

    assert_eq!(answer.0, 409);
    assert_eq!(answer.1["code"], "password_saved");
    assert_eq!(core.anonymous().sign_in(PASSWORD).await.0, 204, "the first password still signs in");
}

#[tokio::test]
async fn the_store_keeps_only_a_hash_of_the_password_and_of_each_session() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let mut core = TestCore::start_on(&db).await;
    core.client.save_password(PASSWORD).await;
    let session = core.client.session.clone().unwrap();
    drop(core);

    let file = crate::support::store_on_disk(&db);

    assert!(!file.contains(PASSWORD), "the password is in the store");
    assert!(!file.contains(&session), "a session's token is in the store");
    assert!(file.contains("$argon2id$"), "an Argon2id hash is");
}

#[tokio::test]
async fn the_password_is_never_served() {
    let core = TestCore::signed_in().await;

    let (_, accounts) = core.get("/api/v1/accounts").await;

    assert_eq!(accounts, json!({ "items": [root()] }));
}

#[tokio::test]
async fn a_new_password_replaces_the_old_one_and_signs_out_every_browser_but_this_one() {
    let core = TestCore::signed_in().await;
    let mut lost = core.anonymous();
    assert_eq!(lost.sign_in(PASSWORD).await.0, 204);

    let answer =
        core.patch("/api/v1/accounts/root", json!({ "spec": { "password": "harbor-violet-quartz-meadow-208" } })).await;

    assert_eq!(answer, (200, root()));
    assert_eq!(core.anonymous().sign_in(PASSWORD).await.0, 401, "the old password no longer signs in");
    assert_eq!(core.anonymous().sign_in("harbor-violet-quartz-meadow-208").await.0, 204);
    assert_eq!(core.get("/api/v1/setup").await.0, 200, "still signed in");
    assert_eq!(lost.get("/api/v1/setup").await.0, 401, "signed out");
}

#[tokio::test]
async fn a_new_password_follows_the_same_rule() {
    let core = TestCore::signed_in().await;

    let (status, error) = core.patch("/api/v1/accounts/root", json!({ "spec": { "password": "short" } })).await;

    assert_eq!((status, error["code"].as_str()), (422, Some("password_too_short")));
    assert_eq!(core.anonymous().sign_in(PASSWORD).await.0, 204, "the password is unchanged");
}

#[tokio::test]
async fn an_account_that_does_not_exist_has_no_password_to_change() {
    let core = TestCore::signed_in().await;

    let answer = core.patch("/api/v1/accounts/nobody", json!({ "spec": { "password": PASSWORD } })).await;

    assert_eq!(answer, (404, json!({ "code": "no_such_account", "message": "There is no account nobody." })));
}

#[tokio::test]
async fn a_patch_that_sets_nothing_changes_nothing() {
    let core = TestCore::signed_in().await;

    assert_eq!(core.patch("/api/v1/accounts/root", json!({ "spec": {} })).await, (200, root()));
    assert_eq!(core.anonymous().sign_in(PASSWORD).await.0, 204, "the password is unchanged");
    assert_eq!(core.patch("/api/v1/accounts/nobody", json!({ "spec": {} })).await.0, 404);
}

#[tokio::test]
async fn once_activated_the_signed_in_owner_still_changes_the_password_with_the_current_one() {
    let core = TestCore::activated().await;
    let new = json!({ "password": "harbor-violet-quartz-meadow-208" });
    let refused = async |body| {
        let (status, refusal) = core.patch("/api/v1/accounts/root", body).await;
        (status, refusal["code"].as_str().unwrap().to_owned())
    };

    // Else whoever finds a browser signed in could shut the owner out.
    assert_eq!(refused(json!({ "spec": new })).await, (422, "current_password_needed".into()));
    let guess = json!({ "spec": new, "current_password": "otter-maple-canyon-ember-418" });
    for _ in 0..5 {
        assert_eq!(refused(guess.clone()).await, (401, "wrong_password".into()));
    }
    assert_eq!(refused(guess).await, (429, "too_many_passwords".into()));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;

    let answer = core.patch("/api/v1/accounts/root", json!({ "spec": new, "current_password": PASSWORD })).await;

    assert_eq!(answer, (200, root()));
    assert_eq!(core.anonymous().sign_in("harbor-violet-quartz-meadow-208").await.0, 204);
}

#[tokio::test]
async fn a_page_open_elsewhere_hears_that_a_new_password_signed_it_out() {
    let core = TestCore::activated().await;
    let mut lost = core.anonymous();
    assert_eq!(lost.sign_in(PASSWORD).await.0, 204);
    // It follows nothing the change touches, so only the heartbeat reaches it.
    let mut open = lost.live().await;
    let mut own = core.live().await;

    let new = json!({ "spec": { "password": "harbor-violet-quartz-meadow-208" }, "current_password": PASSWORD });
    assert_eq!(core.patch("/api/v1/accounts/root", new).await.0, 200);

    assert_eq!(open.closed().await, Some(4001), "its session ended");
    own.subscribe("setup").await;
    assert_eq!(own.next().await["topic"], "setup", "the one that changed it goes on");
}
