use std::path::Path;

use crate::support::TestCore;

/// The OpenAPI document generated from the Rust code, as the web UI's client is generated from.
const COMMITTED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/src/api/openapi.json");

#[tokio::test]
async fn the_core_serves_the_openapi_document_generated_from_its_code() {
    let core = TestCore::start().await;

    let (status, served) = core.get("/api/v1/openapi.json").await;

    assert_eq!(status, 200);
    assert_eq!(served, serde_json::to_value(wrenway_core::api::openapi()).unwrap());
    assert_eq!(served["openapi"], "3.1.0");
    assert!(served["paths"]["/api/v1/devices"].is_object());
}

#[test]
fn the_web_uis_copy_of_the_openapi_document_is_up_to_date() {
    let generated = wrenway_core::api::openapi_json();
    let committed = std::fs::read_to_string(Path::new(COMMITTED)).unwrap_or_default();

    assert!(
        committed == generated,
        "web/src/api/openapi.json is out of date with the Rust code. Run `pnpm --dir web gen:api` \
         and commit what it changes."
    );
}

#[test]
fn changesets_and_every_operation_they_carry_are_in_the_openapi_document() {
    let document = serde_json::to_value(wrenway_core::api::openapi()).unwrap();

    for path in ["/api/v1/changesets", "/api/v1/changesets/preview"] {
        assert!(document["paths"][path]["post"].is_object(), "{path}");
    }
    let operations: Vec<&str> = document["components"]["schemas"]["Operation"]["oneOf"]
        .as_array()
        .expect("one schema per operation")
        .iter()
        .map(|operation| operation["properties"]["op"]["enum"][0].as_str().unwrap())
        .collect();
    assert_eq!(
        operations,
        [
            "update_device",
            "forget_device",
            "merge_devices",
            "split_device",
            "create_group",
            "update_group",
            "delete_group",
            "update_wan",
            "reserve_address",
            "release_address",
            "create_schedule",
            "update_schedule",
            "delete_schedule",
            "override_block",
            "update_infrastructure",
            "update_wifi",
            "update_anomaly",
            "install_plugin",
            "update_plugin",
            "remove_plugin",
            "update_firmware",
            "update_time_zone"
        ]
    );
}
