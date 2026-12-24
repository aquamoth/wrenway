//! Who may install, update and remove plugins, and which index is taken. The rest is tested over the API
//! (`crates/core/tests/api/plugins.rs`), where there is no other account than root yet.

use super::*;
use crate::{
    plugins::{
        Source,
        tests::{id, index, listed, told},
    },
    state::PluginSpecPatch,
};

/// An activated router on which the example runs at 1.0.0 when it is `installed`, and 1.1.0 is on offer.
async fn with_the_example(installed: bool) -> Arc<Engine> {
    let (engine, _mock, _) = activated_with_a_tablet().await;
    {
        let mut live = engine.live_plugins();
        live.index = index(vec![listed("1.1.0", 1)]);
        let on_disk: &[&str] = if installed { &["1.0.0"] } else { &[] };
        live.hears(told(on_disk, None, wrenway_hal::PluginActivity::Stopped));
    }
    if installed {
        engine.install_plugin(&id("example"), root()).await.unwrap();
    }
    engine
}

#[tokio::test]
pub(super) async fn only_the_root_account_installs_updates_and_removes_plugins() {
    let example = id("example");
    let someone = || Some(Author { account: AccountId("someone".into()), via: Via::Web });
    let new = with_the_example(false).await;
    let there = with_the_example(true).await;
    let (before_new, before_there) = (summaries(&new), summaries(&there));
    let install = changeset(serde_json::json!([{ "op": "install_plugin", "id": "example" }]));
    let remove = changeset(serde_json::json!([{ "op": "remove_plugin", "id": "example" }]));

    for refusal in [
        refused(new.install_plugin(&example, someone()).await),
        refused(new.apply(&install, someone(), None).await),
        refused(there.install_plugin(&example, someone()).await),
        refused(there.upgrade_plugin(&example, someone())),
        refused(there.remove_plugin(&example, someone()).await),
        refused(there.apply(&remove, someone(), None).await),
    ] {
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Forbidden, "root_only"));
    }
    assert_eq!((summaries(&new), summaries(&there)), (before_new, before_there), "nothing was saved");
    assert!(there.live_plugins().updates.is_empty());

    // The others change its settings, and root does all of it.
    there.update_plugin(&example, &PluginSpecPatch::default(), someone()).await.unwrap();
    assert!(new.apply(&install, root(), None).await.unwrap().status.revision.is_some());
    there.upgrade_plugin(&example, root()).unwrap();
    assert_eq!(there.live_plugins().updates.len(), 1);
    assert!(there.apply(&remove, root(), None).await.unwrap().status.revision.is_some());
}

#[tokio::test]
pub(super) async fn only_the_webs_index_is_refused_once_a_newer_one_was_seen() {
    let engine = with_the_example(false).await;
    let trust = wrenway_upgrade_file::Trust::default;
    let web = Source::named("https://plugins.example.com/", trust()).unwrap();
    let folder = Source::named("/plugins", trust()).unwrap();
    let numbered =
        |serial| wrenway_plugin_file::Index { serial, ..(*index(vec![listed("1.0.0", 1)]).unwrap()).clone() };

    // A folder's numbers are its own, and leave the web's alone.
    engine.take_index(numbered(900), &folder).unwrap();
    engine.take_index(numbered(5), &web).unwrap();
    engine.take_index(numbered(5), &web).unwrap();
    assert!(engine.take_index(numbered(4), &web).unwrap_err().to_string().contains("has seen number 5"));
    assert_eq!(engine.live_plugins().index.as_ref().unwrap().serial, 5, "what was on offer still is");
    engine.take_index(numbered(4), &folder).unwrap();
}
