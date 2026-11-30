use serde_json::json;

use crate::support::TestCore;

#[tokio::test]
async fn the_system_names_the_installed_version_and_nothing_about_updates() {
    let core = TestCore::start().await;

    let expected = json!({ "status": { "version": env!("CARGO_PKG_VERSION") } });
    assert_eq!(core.get("/api/v1/system").await, (200, expected));
}
