//! Run the real engine against the testbed's recorded HAL connection.
use std::sync::Arc;
use wrenway_behaviour::Testbed;
use wrenway_core::{
    engine::{Engine, Error},
    resources::{Author, Via},
    state::{AccountId, GroupId, GroupSpecPatch},
    store::SqliteStore,
};

fn owner() -> Option<Author> {
    Some(Author { account: AccountId::root(), via: Via::Web })
}

async fn activated(bed: &Testbed) -> Arc<Engine> {
    let hal = Arc::new(bed.core());
    let ports = hal.connect().await.unwrap().ports;
    let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
    engine.connected(hal, ports).await.unwrap();
    engine.save_password(&wrenway_core::credentials::new_session().0, None, None).await.unwrap();
    engine.activate(owner()).await.unwrap();
    engine
}

/// Turns the management access of a group on or off: Visitors', since Home's is the last there is.
async fn management(engine: &Engine, on: bool) {
    let patch = GroupSpecPatch { management: Some(on), ..Default::default() };
    engine.update_group(&GroupId::visitors(), &patch, owner(), None).await.unwrap();
}

#[tokio::test]
async fn the_hal_can_tell_time_but_cannot_apply_the_new_management_rule() {
    let bed = Testbed::start().await;
    let engine = activated(&bed).await;
    bed.firewall_tool_available(false).await;
    management(&engine, true).await;
    bed.firewall_tool_available(true).await;
    let window = engine.confirm_window().unwrap().unwrap();
    let result = engine.confirm(window.id, window.id, owner()).await;
    assert!(matches!(result, Err(Error::Refused(ref r)) if r.code() == "applying"), "{result:?}");
    assert_eq!(engine.confirm_window().unwrap(), Some(window));
    let hal = Arc::new(bed.core());
    let ports = hal.connect().await.unwrap().ports;
    engine.connected(hal, ports).await.unwrap();
    let ready = engine.window_for_probe().await.unwrap().unwrap();
    engine.confirm(ready.id, ready.id, owner()).await.unwrap();
}

#[tokio::test]
async fn a_join_needs_a_fresh_probe_even_when_both_changes_reached_the_hal() {
    let bed = Testbed::start().await;
    let engine = activated(&bed).await;
    management(&engine, true).await;
    let window = engine.confirm_window().unwrap().unwrap();
    management(&engine, false).await;
    let result = engine.confirm(window.id, window.id, owner()).await;
    assert!(matches!(result, Err(Error::Refused(ref r)) if r.code() == "stale_revision"), "{result:?}");
    let ready = engine.window_for_probe().await.unwrap().unwrap();
    assert_eq!(ready.status.revisions.len(), 2);
    engine.confirm(ready.id, ready.status.revisions[1].id, owner()).await.unwrap();
}
