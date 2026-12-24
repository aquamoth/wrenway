//! The built web UI, served as static files from its directory, as an image will ship it.

use reqwest::header::{CACHE_CONTROL, CONTENT_TYPE, X_FRAME_OPTIONS};

use crate::support::{ASSET_JS, ASSET_PATH, INDEX_HTML, TestWeb};

#[tokio::test]
async fn the_built_web_ui_is_served_from_its_directory() {
    let web = TestWeb::start().await;
    let https = web.https_client(web.certificate());

    let page = https.get(web.https_url("/")).send().await.unwrap();
    let asset = https.get(web.https_url(ASSET_PATH)).send().await.unwrap();

    assert_eq!(page.headers()[CONTENT_TYPE], "text/html");
    assert_eq!(page.headers()[X_FRAME_OPTIONS], "DENY", "in no other page's frame");
    assert_eq!(page.text().await.unwrap(), INDEX_HTML);
    assert_eq!(asset.headers()[CONTENT_TYPE], "text/javascript");
    assert_eq!(asset.text().await.unwrap(), ASSET_JS);
}

#[tokio::test]
async fn the_page_is_checked_on_every_load_and_its_hashed_assets_are_kept() {
    let web = TestWeb::start().await;
    let https = web.https_client(web.certificate());

    let page = https.get(web.https_url("/")).send().await.unwrap();
    let asset = https.get(web.https_url(ASSET_PATH)).send().await.unwrap();

    // After an update, the next load gets the new page, which names the new assets.
    assert_eq!(page.headers()[CACHE_CONTROL], "no-cache");
    assert_eq!(asset.headers()[CACHE_CONTROL], "public, max-age=31536000, immutable");
}

#[tokio::test]
async fn a_file_the_web_ui_does_not_have_is_not_found_and_not_kept() {
    let web = TestWeb::start().await;
    let https = web.https_client(web.certificate());

    for path in ["/nothing.js", "/assets/index-000000.js"] {
        let response = https.get(web.https_url(path)).send().await.unwrap();

        assert_eq!(response.status(), 404, "{path}");
        assert_eq!(response.headers()[CACHE_CONTROL], "no-cache", "{path}");
    }
}
