//! Plugins at the HTTP level (`docs/design/plugins.md`): from the list to an update whose trial fails,
//! with the example plugin's real files and real interface, on a host that does as the HAL does
//! (`wrenway-fakes`). Only the trial, the pauses and the polls are shorter than on a router
//! ([`PLUGINS_SOON`]).

use std::time::Duration;

use serde_json::{Value, json};
use wrenway_core::plugins::Timing;
use wrenway_fakes::plugins::{Listing, Program};
use wrenway_hal::{Firmware, Observation, PluginRefusal};
use wrenway_plugin_file::PluginId;

use crate::support::{PASSWORD, PLUGINS_SOON, PluginBox, TestCore};

const LIST: &str = "/api/v1/plugins";
const EXAMPLE: &str = "/api/v1/plugins/example";
const CHECK: &str = "/api/v1/plugins/check";
const INSTALL: &str = "/api/v1/plugins/example/install";
const UPDATE: &str = "/api/v1/plugins/example/update";

fn id() -> PluginId {
    "example".parse().unwrap()
}

pub(crate) fn up_to(version: &str) -> Listing {
    Listing::UpTo(version.into())
}

/// An activated router that takes plugins from `plugins`, whose list it has.
async fn with_the_list(plugins: &PluginBox) -> TestCore {
    let mut core = TestCore::activated().await;
    core.takes_plugins(plugins).await;
    let (status, list) = core.post(CHECK, json!({})).await;
    assert_eq!((status, list["offers"].as_str()), (200, Some("known")), "{list}");
    core
}

/// [`with_the_list`], with the example installed, running and answering.
async fn installed(plugins: &PluginBox) -> TestCore {
    let core = with_the_list(plugins).await;
    assert_eq!(core.post(INSTALL, json!({})).await.0, 202);
    runs(&core, "1.0.0").await;
    core
}

/// The example, once it is at `stage`.
async fn at(core: &TestCore, stage: &str) -> Value {
    core.get_until(EXAMPLE, |p| p["status"]["stage"] == stage).await["status"].clone()
}

/// The example, once `version` runs and says how it is.
pub(crate) async fn runs(core: &TestCore, version: &str) -> Value {
    let running = |p: &Value| p["status"]["stage"] == "running" && p["status"]["version"] == version;
    core.get_until(EXAMPLE, running).await["status"].clone()
}

fn code(answer: (u16, Value)) -> (u16, String) {
    (answer.0, answer.1["code"].as_str().unwrap_or_default().to_owned())
}

/// The owner confirms every change pending, which closes the window.
pub(crate) async fn confirms(core: &TestCore) {
    let (status, window) = core.get("/api/v1/changesets/pending").await;
    assert_eq!(status, 200, "a window is open: {window}");
    let last = &window["status"]["revisions"].as_array().unwrap().last().unwrap()["id"];
    let confirm = json!({ "id": window["id"], "revision": last });
    let (status, answer) = core.post("/api/v1/changesets/pending/confirm", confirm).await;
    assert_eq!(status, 204, "{answer}");
}

/// Gives the loop time to do what it shouldn't.
async fn a_while() {
    tokio::time::sleep(Duration::from_millis(100)).await;
}

/// The files fetched and not taken away yet.
fn in_the_cache(plugins: &PluginBox) -> usize {
    std::fs::read_dir(&plugins.cache).unwrap().count()
}

/// Takes the file of `version` off the server: where it was, and where it is now.
fn set_aside(plugins: &PluginBox, version: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let folder = plugins.published.folder();
    let file = std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .find(|f| f.file_name().to_str().unwrap().contains(&format!("example-{version}")));
    let (file, aside) = (file.unwrap().path(), folder.join("aside"));
    std::fs::rename(&file, &aside).unwrap();
    (file, aside)
}

#[tokio::test]
async fn a_plugin_is_installed_set_up_updated_and_removed() {
    let plugins = PluginBox::new();
    let mut core = TestCore::activated().await;
    core.takes_plugins(&plugins).await;
    // A router without plugins never asks for the list by itself.
    assert_eq!(core.get(LIST).await.1, json!({ "items": [], "offers": "unasked" }));

    let (_, list) = core.post(CHECK, json!({})).await;
    let on_offer = json!({
        "id": "example",
        "spec": { "installed": false, "settings": {} },
        "status": {
            "name": "Example",
            "summary": "Says hello, and counts how many times it has started.",
            "stage": "on_offer",
            "waits_for": null, "version": null, "to": "1.0.0", "percent": null, "update": null, "failed": null,
            "undone": null, "ruled_out": null, "says": null, "filter": null, "withdrawn": false, "version_withdrawn": false, "successor": null, "settings": []
        }
    });
    assert_eq!(list, json!({ "items": [on_offer], "offers": "known" }));

    let mut live = core.live().await;
    live.subscribe("plugins").await;
    assert_eq!(live.next().await, json!({ "topic": "plugins", "kind": "snapshot", "items": [on_offer] }));
    let (status, installing) = core.post(INSTALL, json!({})).await;
    assert_eq!((status, installing["status"]["stage"].as_str()), (202, Some("installing")), "{installing}");
    assert_eq!((&installing["status"]["to"], &installing["status"]["percent"]), (&json!("1.0.0"), &json!(0)));
    let heard = live.next_where(|m| m["item"]["status"]["stage"] == "running").await;
    let says = json!({ "health": "well", "text": "Hello. Started once.", "link": null, "steps": [] });
    assert_eq!((&heard["kind"], &heard["item"]["status"]["says"]), (&json!("changed"), &says));
    // The HAL has it, so its file is deleted.
    core.get_until(LIST, |_| in_the_cache(&plugins) == 0).await;
    let (_, revisions) = core.get("/api/v1/revisions").await;
    assert_eq!(revisions["items"][0]["status"]["summary"], "Installed plugin \"Example\"");

    // Its settings: it is sent them at once, the groups by name.
    let settings = json!({ "sign_in": true, "groups": ["visitors"] });
    let (status, changed) = core.patch(EXAMPLE, json!({ "spec": { "settings": settings } })).await;
    assert_eq!((status, &changed["spec"]["settings"]), (200, &settings));
    let asks = json!({
        "health": "attention",
        "text": "Waiting for you to sign in",
        "link": { "label": "Sign in", "url": "https://example.com/sign-in", "host": "example.com" },
        "steps": [
            {
                "text": "Those chosen are greeted",
                "done": true,
                "how": [],
                "link": { "label": "See it", "url": "https://example.com/greeted", "host": "example.com" }
            },
            { "text": "Sign in at example.com", "done": false, "how": ["Use any account.", "Press Continue."], "link": null }
        ]
    });
    core.get_until(EXAMPLE, |p| p["status"]["says"] == asks).await;
    core.patch(EXAMPLE, json!({ "spec": { "settings": { "sign_in": null } } })).await;
    core.get_until(EXAMPLE, |p| p["status"]["says"]["text"] == "Hello, Visitors. Started once.").await;

    // A newer version.
    plugins.published.lists(&up_to("1.1.0")).unwrap();
    let (_, list) = core.post(CHECK, json!({})).await;
    assert_eq!(list["items"][0]["status"]["update"], "1.1.0");
    let (_, before) = core.get("/api/v1/revisions").await;
    let (status, updating) = core.post(UPDATE, json!({})).await;
    assert_eq!((status, updating["status"]["stage"].as_str()), (202, Some("updating")), "{updating}");
    assert_eq!((&updating["status"]["version"], &updating["status"]["to"]), (&json!("1.0.0"), &json!("1.1.0")));
    assert_eq!(core.post(UPDATE, json!({})).await.0, 202, "under way already");
    let updated = runs(&core, "1.1.0").await;
    assert_eq!((&updated["update"], &updated["failed"], &updated["to"]), (&json!(null), &json!(null), &json!(null)));
    assert_eq!(core.get("/api/v1/revisions").await.1["items"][0], before["items"][0], "no change of the setup");

    // Removed: stopped, and its data erased, so another starts afresh.
    assert_eq!(core.delete(EXAMPLE).await.0, 204);
    assert_eq!(at(&core, "on_offer").await["settings"], json!([]));
    core.get_until(LIST, |_| plugins.host.states().plugins.is_empty()).await;
    core.post(INSTALL, json!({})).await;
    let fresh = runs(&core, "1.1.0").await;
    assert_eq!(fresh["says"]["text"], "Hello. Started once.");
}

#[tokio::test]
async fn a_box_takes_plugins_once_it_is_activated_and_runs_from_its_own_disk() {
    let plugins = PluginBox::new();
    let mut core = TestCore::signed_in().await;
    core.takes_plugins(&plugins).await;
    assert_eq!(code(core.post(CHECK, json!({})).await), (409, "not_activated".into()));
    assert_eq!(code(core.post(INSTALL, json!({})).await), (409, "not_activated".into()));
    assert_eq!(core.anonymous().post(INSTALL, json!({})).await.0, 401);

    let mut live = TestCore::running_live().await;
    live.client.save_password(PASSWORD).await;
    live.post("/api/v1/setup/activate", json!({})).await;
    live.takes_plugins(&plugins).await;
    assert_eq!(code(live.post(CHECK, json!({})).await), (409, "live".into()));
    assert_eq!(code(live.post(INSTALL, json!({})).await), (409, "live".into()));
}

#[tokio::test]
async fn a_small_box_takes_none_not_even_one_its_configuration_names() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let plugins = PluginBox::new();
    {
        let mut core = TestCore::start_on(&db).await;
        core.client.save_password(PASSWORD).await;
        core.post("/api/v1/setup/activate", json!({})).await;
        core.takes_plugins(&plugins).await;
        core.post(CHECK, json!({})).await;
        assert_eq!(core.post(INSTALL, json!({})).await.0, 202);
        core.stops();
    }

    // The same configuration on another box, which runs none.
    let plugins = PluginBox::new();
    let mut core = TestCore::start_on_with(&db, |hal| hal.set_plugins(false)).await;
    core.client.sign_in(PASSWORD).await;
    core.takes_plugins(&plugins).await;
    a_while().await;

    assert_eq!(core.mock.plugins(), None, "nothing is handed");
    assert_eq!(in_the_cache(&plugins), 0, "nor fetched");
    assert_eq!(code(core.post(CHECK, json!({})).await), (409, "no_plugins".into()));
    assert_eq!(code(core.post("/api/v1/plugins/another/install", json!({})).await), (409, "no_plugins".into()));
}

#[tokio::test]
async fn what_cant_be_done_is_refused_and_says_why() {
    let plugins = PluginBox::new();
    let mut core = TestCore::activated().await;
    core.takes_plugins(&plugins).await;
    assert_eq!(code(core.post(INSTALL, json!({})).await), (409, "no_list".into()));
    core.post(CHECK, json!({})).await;

    for (path, refused) in [
        ("/api/v1/plugins/another/install", (404, "no_such_plugin")),
        ("/api/v1/plugins/..%2Fexample/install", (404, "no_such_plugin")),
        (UPDATE, (409, "not_installed")),
        ("/api/v1/plugins/another/update", (404, "no_such_plugin")),
    ] {
        assert_eq!(code(core.post(path, json!({})).await), (refused.0, refused.1.into()), "{path}");
    }
    assert_eq!(code(core.delete(EXAMPLE).await), (409, "not_installed".into()));
    assert_eq!(code(core.delete("/api/v1/plugins/another").await), (404, "no_such_plugin".into()));
    assert_eq!(core.get("/api/v1/plugins/another").await.0, 404);

    plugins.host.has_free(64 << 20);
    core.get_until("/api/v1/plugins", |_| plugins.host.states().free_bytes == Some(64 << 20)).await;
    tokio::time::sleep(Duration::from_millis(20)).await;
    let refusal = core.post(INSTALL, json!({})).await;
    let ruled_out = core.get(EXAMPLE).await.1["status"]["ruled_out"].clone();
    assert_eq!(ruled_out, refusal.1["message"], "it says so before");
    assert_eq!(code(refusal), (409, "no_room".into()));
    plugins.host.has_free(1 << 30);
    core.get_until("/api/v1/plugins", |_| plugins.host.states().free_bytes == Some(1 << 30)).await;
    tokio::time::sleep(Duration::from_millis(20)).await;

    plugins.published.lists(&Listing::NewerWrenway).unwrap();
    core.post(CHECK, json!({})).await;
    assert_eq!(at(&core, "needs_newer_wrenway").await["version"], json!(null));
    assert_eq!(code(core.post(INSTALL, json!({})).await), (409, "needs_newer_wrenway".into()));

    plugins.published.lists(&up_to("1.0.0")).unwrap();
    core.post(CHECK, json!({})).await;
    core.post(INSTALL, json!({})).await;
    runs(&core, "1.0.0").await;
    assert_eq!(code(core.post(UPDATE, json!({})).await), (409, "no_update".into()));
    let set = async |settings: Value| code(core.patch(EXAMPLE, json!({ "spec": { "settings": settings } })).await);
    assert_eq!(set(json!({ "colour": "red" })).await, (422, "no_such_setting".into()));
    assert_eq!(set(json!({ "sign_in": "yes" })).await, (422, "invalid_setting".into()));
    assert_eq!(set(json!({ "ending": "?" })).await, (422, "invalid_setting".into()));
    assert_eq!(set(json!({ "groups": ["nobody"] })).await, (422, "no_such_group".into()));
}

#[tokio::test]
async fn an_update_that_never_works_is_undone_and_only_a_newer_one_is_offered() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    plugins.published.lists(&up_to("1.2.0")).unwrap();
    core.post(CHECK, json!({})).await;

    assert_eq!(core.post(UPDATE, json!({})).await.0, 202);
    let after = runs(&core, "1.0.0").await;

    assert_eq!((&after["failed"], &after["update"]), (&json!("1.2.0"), &json!(null)));
    assert_eq!(after["says"]["text"], "Hello. Started 3 times.", "with its own data");
    core.post(CHECK, json!({})).await;
    assert_eq!(code(core.post(UPDATE, json!({})).await), (409, "no_update".into()));
}

#[tokio::test]
async fn an_update_that_doesnt_answer_is_undone_after_its_trial() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    plugins.published.lists(&up_to("1.1.0")).unwrap();
    core.post(CHECK, json!({})).await;
    plugins.host.behaves(&id(), Some(Program::Hangs));

    core.post(UPDATE, json!({})).await;
    let failed = core.get_until(EXAMPLE, |p| p["status"]["failed"] == "1.1.0").await;

    assert_eq!(failed["status"]["version"], "1.0.0");
}

#[tokio::test]
async fn an_update_the_box_cant_run_is_undone_and_stays_on_offer() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    plugins.published.lists(&up_to("1.1.0")).unwrap();
    core.post(CHECK, json!({})).await;

    let fails = |fails: bool| plugins.host.refuses(&id(), fails.then_some(PluginRefusal::Failed));
    let stops_and_fails = |fails: bool| plugins.host.fails_to_start(&id(), fails);
    // It says so until the update is given up.
    let has_no_room = |fails: bool| plugins.host.refuses(&id(), fails.then_some(PluginRefusal::NoSpace));
    type Fails<'a> = &'a dyn Fn(bool);
    let boxes: [(&str, Fails, &str); 3] = [
        ("fails", &fails, "not_usable"),
        ("has no room", &has_no_room, "no_room"),
        ("stops the one before first", &stops_and_fails, "not_usable"),
    ];
    for (what, fails, why) in boxes {
        fails(true);
        assert_eq!(core.post(UPDATE, json!({})).await.1["status"]["stage"], "updating", "a box that {what}");
        let back = runs(&core, "1.0.0").await;
        assert_eq!((&back["update"], &back["failed"]), (&json!("1.1.0"), &json!(null)), "a box that {what}");
        assert_eq!(back["undone"], json!({ "version": "1.1.0", "why": why }), "a box that {what}");
        core.get_until(LIST, |_| in_the_cache(&plugins) == 0).await;
        fails(false);
    }

    assert_eq!(core.post(UPDATE, json!({})).await.0, 202);
    assert_eq!(runs(&core, "1.1.0").await["undone"], json!(null));
}

#[tokio::test]
async fn an_update_whose_download_is_damaged_ends_and_can_be_had_once_it_is_whole() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    plugins.published.lists(&up_to("1.1.0")).unwrap();
    core.post(CHECK, json!({})).await;
    plugins.published.damages("1.1.0").unwrap();

    core.post(UPDATE, json!({})).await;
    let back = runs(&core, "1.0.0").await;
    assert_eq!((&back["update"], &back["failed"]), (&json!("1.1.0"), &json!(null)), "it never ran");
    assert_eq!(back["undone"], json!({ "version": "1.1.0", "why": "not_usable" }));

    // The same byte again: it is whole.
    plugins.published.damages("1.1.0").unwrap();
    assert_eq!(core.post(UPDATE, json!({})).await.0, 202);
    runs(&core, "1.1.0").await;
}

#[tokio::test]
async fn an_update_that_cant_be_fetched_ends_and_can_be_had_once_it_is_there() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    let mut live = core.live().await;
    live.subscribe("plugins").await;
    plugins.published.lists(&up_to("1.1.0")).unwrap();
    core.post(CHECK, json!({})).await;
    // Listed, but gone from the server.
    let (file, aside) = set_aside(&plugins, "1.1.0");

    core.post(UPDATE, json!({})).await;
    let ended = live.next_where(|m| m["item"]["status"]["undone"] != json!(null)).await;
    let back = &ended["item"]["status"];
    assert_eq!((&back["stage"], &back["version"]), (&json!("running"), &json!("1.0.0")), "it ran on");
    assert_eq!((&back["update"], &back["failed"]), (&json!("1.1.0"), &json!(null)));
    assert_eq!(back["undone"], json!({ "version": "1.1.0", "why": "not_fetched" }));
    assert_eq!(back["says"]["text"], "Hello. Started once.");

    std::fs::rename(&aside, &file).unwrap();
    a_while().await;
    assert_eq!(core.get(EXAMPLE).await.1["status"]["version"], "1.0.0", "not until the owner asks again");
    core.post(UPDATE, json!({})).await;
    assert_eq!(runs(&core, "1.1.0").await["undone"], json!(null));
}

#[tokio::test]
async fn clients_hear_whether_the_list_is_there() {
    let plugins = PluginBox::new();
    let mut core = TestCore::activated().await;
    core.takes_plugins(&plugins).await;
    let mut live = core.live().await;
    let offers =
        |offers: &str| json!({ "topic": "plugin_offers", "kind": "snapshot", "items": [{ "offers": offers }] });
    live.subscribe("plugin_offers").await;
    assert_eq!(live.next().await, offers("unasked"));

    core.post(CHECK, json!({})).await;
    assert_eq!((live.next().await, live.next().await), (offers("checking"), offers("known")));

    plugins.published.lists(&Listing::Unreachable).unwrap();
    core.post(CHECK, json!({})).await;
    assert_eq!((live.next().await, live.next().await), (offers("checking"), offers("unreachable")));

    std::fs::write(plugins.published.folder().join("index.tar"), "not an index").unwrap();
    core.post(CHECK, json!({})).await;
    assert_eq!((live.next().await, live.next().await), (offers("checking"), offers("unusable")));

    let later = wrenway_plugin_file::Index { format: 2, serial: 1, plugins: vec![] };
    plugins.published.publishes_index(&later).unwrap();
    core.post(CHECK, json!({})).await;
    assert_eq!((live.next().await, live.next().await), (offers("checking"), offers("needs_newer_wrenway")));
}

#[tokio::test]
async fn a_core_that_restarts_in_the_middle_of_a_trial_returns_to_the_version_before() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let plugins = PluginBox::new();
    {
        let mut core = TestCore::start_on(&db).await;
        core.client.save_password(PASSWORD).await;
        core.post("/api/v1/setup/activate", json!({})).await;
        // A trial that never ends.
        core.takes_plugins_as(&plugins, Timing { trial: Duration::from_secs(3600), ..PLUGINS_SOON }).await;
        core.post(CHECK, json!({})).await;
        core.post(INSTALL, json!({})).await;
        runs(&core, "1.0.0").await;
        plugins.published.lists(&up_to("1.1.0")).unwrap();
        core.post(CHECK, json!({})).await;
        core.post(UPDATE, json!({})).await;
        let on_trial = || plugins.host.states().plugins[0].running.as_deref() == Some("1.1.0");
        let updating = core.get_until(EXAMPLE, |_| on_trial()).await;
        assert_eq!(updating["status"]["stage"], "updating");
        core.stops();
    }

    let mut core = TestCore::start_on(&db).await;
    core.client.sign_in(PASSWORD).await;
    core.takes_plugins(&plugins).await;

    let back = runs(&core, "1.0.0").await;
    assert_eq!(back["failed"], json!(null), "it didn't fail");
    core.post(CHECK, json!({})).await;
    assert_eq!(core.get(EXAMPLE).await.1["status"]["update"], "1.1.0", "it is offered again");
}

#[tokio::test]
async fn a_rollback_past_its_installation_costs_nothing() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;

    // Back to revision 1, before it was installed.
    assert_eq!(core.post("/api/v1/revisions/1/rollback", json!({})).await.0, 201);
    at(&core, "on_offer").await;
    confirms(&core).await;
    let stopped = |plugins: &PluginBox| plugins.host.states().plugins.first().is_some_and(|p| p.running.is_none());
    core.get_until(LIST, |_| stopped(&plugins)).await;
    a_while().await;
    assert_eq!(plugins.host.states().plugins[0].on_disk.len(), 1, "its files stay");

    // And forward again, without the internet.
    plugins.published.lists(&Listing::Unreachable).unwrap();
    assert_eq!(core.post("/api/v1/revisions/2/rollback", json!({})).await.0, 201);
    assert_eq!(runs(&core, "1.0.0").await["says"]["text"], "Hello. Started 2 times.", "and its data with them");
}

#[tokio::test]
async fn a_window_that_reverts_a_removal_brings_everything_back() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    core.patch(EXAMPLE, json!({ "spec": { "settings": { "greeting": "Hi" } } })).await;

    // A window is open, and the removal joins it.
    let tablet = core.report_lease("02:00:00:00:00:01", "tablet").await;
    let tablet = format!("/api/v1/devices/{}", tablet["id"].as_str().unwrap());
    core.patch(&tablet, json!({ "spec": { "group": "home" } })).await;
    assert_eq!(core.post("/api/v1/revisions/3/rollback", json!({})).await.0, 201);
    assert_eq!(core.delete(EXAMPLE).await.0, 204);
    let stopped = || plugins.host.states().plugins.first().is_some_and(|p| p.running.is_none());
    core.get_until(LIST, |_| stopped()).await;
    assert_eq!(plugins.host.states().plugins[0].on_disk.len(), 1, "nothing is erased while the window is open");

    // Nobody confirms.
    core.mock.jump_to("2030-01-01T00:02:00Z".parse().unwrap());
    let back = runs(&core, "1.0.0").await;
    assert_eq!(back["says"]["text"], "Hi. Started 2 times.");

    // Removed for good: erased, and only then forgotten.
    core.delete(EXAMPLE).await;
    core.get_until(LIST, |_| plugins.host.states().plugins.is_empty()).await;
}

#[tokio::test]
async fn a_removal_waits_out_a_rollback_that_reverts() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    // Wrenway is on trial since the box restarted, so nothing is erased.
    core.mock.set_firmware(Firmware { trial: true, ..Firmware::default() });
    core.mock.end_observations();
    at(&core, "starting").await;
    core.mock.report(Observation::plugins(plugins.host.states()));
    runs(&core, "1.0.0").await;
    assert_eq!(core.delete(EXAMPLE).await.0, 204);

    // Back to when it was installed, which nobody confirms.
    assert_eq!(core.post("/api/v1/revisions/2/rollback", json!({})).await.0, 201);
    runs(&core, "1.0.0").await;
    core.mock.jump_to("2030-01-01T00:02:00Z".parse().unwrap());
    at(&core, "on_offer").await;
    a_while().await;
    assert_eq!(plugins.host.states().plugins[0].on_disk.len(), 1, "Wrenway is still on trial");

    core.mock.set_firmware(Firmware::default());
    core.get_until(LIST, |_| plugins.host.states().plugins.is_empty()).await;
}

#[tokio::test]
async fn a_restored_router_fetches_its_plugins_by_itself() {
    let (first, second) = (PluginBox::new(), PluginBox::new());
    let file = {
        let core = installed(&first).await;
        core.patch(EXAMPLE, json!({ "spec": { "settings": { "greeting": "Hi" } } })).await;
        core.client.download(PASSWORD).await.1
    };
    // Another router, with a history of its own, and no internet.
    let mut core = TestCore::activated().await;
    second.published.lists(&Listing::Unreachable).unwrap();
    core.takes_plugins(&second).await;
    let (status, answer) = core.client.restore("/api/v1/system/restore", &file, PASSWORD, None).await;
    assert!(status < 300, "{status} {answer}");
    confirms(&core).await;

    let waiting = at(&core, "waiting").await;
    assert_eq!((&waiting["waits_for"], &waiting["version"]), (&json!("internet"), &json!(null)));
    assert_eq!(waiting["name"], "example", "nothing says its name yet");

    // The internet is back: it is tried again without being asked.
    second.published.lists(&up_to("1.0.0")).unwrap();
    assert_eq!(runs(&core, "1.0.0").await["says"]["text"], "Hi. Started once.");
}

#[tokio::test]
async fn a_list_that_cant_be_had_is_told_from_a_plugin_that_is_withdrawn() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;

    plugins.published.lists(&Listing::Unreachable).unwrap();
    let (_, list) = core.post(CHECK, json!({})).await;
    assert_eq!(list["offers"], "unreachable");
    assert_eq!(list["items"][0]["status"]["withdrawn"], false, "nobody said so");
    assert_eq!(list["items"][0]["status"]["stage"], "running");

    plugins.published.lists(&Listing::Withdrawn).unwrap();
    let (_, list) = core.post(CHECK, json!({})).await;
    let status = &list["items"][0]["status"];
    assert_eq!((&status["withdrawn"], &status["stage"]), (&json!(true), &json!("running")), "it runs on");
    assert_eq!(status["successor"], json!({ "id": "example-two", "name": "Example Two" }));
    assert_eq!(list["items"][1]["id"], "example-two");
}

#[tokio::test]
async fn a_file_that_cant_be_used_is_refused_and_not_fetched_over_and_over() {
    let plugins = PluginBox::new();
    plugins.published.damages("1.0.0").unwrap();
    let core = with_the_list(&plugins).await;

    core.post(INSTALL, json!({})).await;

    assert_eq!(at(&core, "refused").await["to"], json!(null));
    core.get_until(LIST, |_| in_the_cache(&plugins) == 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    at(&core, "refused").await;
    // Asked for again, it is fetched again: this time whole, by the same byte once more.
    plugins.published.damages("1.0.0").unwrap();
    a_while().await;
    at(&core, "refused").await;
    assert_eq!(core.post(INSTALL, json!({})).await.0, 202);
    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn a_download_without_the_internet_waits_and_goes_on_by_itself() {
    let plugins = PluginBox::new();
    let core = with_the_list(&plugins).await;
    let (file, aside) = set_aside(&plugins, "1.0.0");

    core.post(INSTALL, json!({})).await;
    assert_eq!(at(&core, "waiting").await["waits_for"], "internet");

    std::fs::rename(&aside, &file).unwrap();
    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn a_full_disk_stops_the_plugins_until_there_is_room() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;

    plugins.host.has_free(63 << 20);
    at(&core, "disk_full").await;
    core.get_until(LIST, |_| plugins.host.states().plugins[0].running.is_none()).await;

    plugins.host.has_free(1 << 30);
    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn a_plugin_that_stops_again_and_again_doesnt_work_and_comes_back_by_itself() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;

    plugins.host.behaves(&id(), Some(Program::Stops));
    let broken = at(&core, "not_working").await;
    assert_eq!((&broken["version"], &broken["says"]), (&json!("1.0.0"), &json!(null)));

    plugins.host.behaves(&id(), None);
    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn a_plugin_that_doesnt_answer_yet_is_starting_and_then_doesnt_work() {
    let plugins = PluginBox::new();
    let core = with_the_list(&plugins).await;
    plugins.host.behaves(&id(), Some(Program::Hangs));
    core.post(INSTALL, json!({})).await;
    core.get_until(LIST, |_| plugins.host.states().plugins.iter().any(|p| p.running.is_some())).await;

    // A call to it gives up after ten seconds.
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(15)).await;
    assert_eq!(core.get(EXAMPLE).await.1["status"]["stage"], "starting");
    tokio::time::sleep(Duration::from_secs(40)).await;
    assert_eq!(core.get(EXAMPLE).await.1["status"]["stage"], "not_working");
}

#[tokio::test]
async fn what_a_hostile_plugin_says_harms_nobody() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;

    plugins.host.behaves(&id(), Some(Program::Hostile));
    let plugin = core.get_until(EXAMPLE, |p| p["status"]["says"]["health"] == "problem").await;

    let says = &plugin["status"]["says"];
    let text = says["text"].as_str().unwrap();
    assert!(text.chars().count() <= 100 && !text.chars().any(char::is_control), "{text:?}");
    assert!(!text.contains('\u{202e}'), "{text:?}");
    assert_eq!(says["link"], json!(null), "only https");
}

#[tokio::test]
async fn while_wrenway_is_on_trial_nothing_of_the_plugins_changes() {
    let (first, second) = (PluginBox::new(), PluginBox::new());
    let file = installed(&first).await.client.download(PASSWORD).await.1;
    let mut core = TestCore::activated().await;
    core.mock.set_firmware(Firmware { trial: true, ..Firmware::default() });
    core.takes_plugins(&second).await;
    core.post(CHECK, json!({})).await;
    core.get_until(LIST, |_| core.mock.calls().contains(&wrenway_hal::mock::Call::Firmware)).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let refusal = core.post(INSTALL, json!({})).await;
    assert_eq!(core.get(EXAMPLE).await.1["status"]["ruled_out"], refusal.1["message"], "it says so before");
    assert_eq!(code(refusal), (409, "on_trial".into()));

    // A restore during the trial names one: it waits for the trial's end.
    core.client.restore("/api/v1/system/restore", &file, PASSWORD, None).await;
    confirms(&core).await;
    assert_eq!(at(&core, "waiting").await["waits_for"], "wrenway_trial");

    core.mock.set_firmware(Firmware { trial: false, ..Firmware::default() });
    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn a_hal_that_goes_away_and_comes_back_finds_the_plugins_running() {
    let plugins = PluginBox::new();
    let core = installed(&plugins).await;
    let before = plugins.host.states().serial;

    // It is starting for no longer than it takes a HAL to come back.
    let mut live = core.live().await;
    live.subscribe("plugins").await;
    live.next().await;
    core.mock.end_observations();
    live.next_where(|heard| heard["item"]["status"]["stage"] == "starting").await;
    core.mock.report(Observation::plugins(plugins.host.states()));
    let back = runs(&core, "1.0.0").await;

    assert_eq!(back["says"]["text"], "Hello. Started once.", "it ran on");
    assert!(plugins.host.states().serial > before, "a number is never used twice");
}

#[tokio::test]
async fn an_area_the_hal_fails_at_fails_no_change_and_is_handed_again() {
    let plugins = PluginBox::new();
    let core = with_the_list(&plugins).await;

    core.mock.set_failing(true);
    assert_eq!(core.post(INSTALL, json!({})).await.0, 202);
    core.get_until(LIST, |_| core.mock.plugins().is_some()).await;
    core.mock.set_failing(false);

    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn a_version_that_failed_isnt_what_a_box_without_the_files_fetches() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    let first = PluginBox::new();
    {
        let mut core = TestCore::start_on(&db).await;
        core.client.save_password(PASSWORD).await;
        core.post("/api/v1/setup/activate", json!({})).await;
        core.takes_plugins(&first).await;
        core.post(CHECK, json!({})).await;
        core.post(INSTALL, json!({})).await;
        runs(&core, "1.0.0").await;
        first.published.lists(&up_to("1.2.0")).unwrap();
        core.post(CHECK, json!({})).await;
        core.post(UPDATE, json!({})).await;
        assert_eq!(runs(&core, "1.0.0").await["failed"], "1.2.0");
        core.stops();
    }

    // The same store on a box without the files, as a restore at first boot leaves it.
    let second = PluginBox::new();
    second.published.lists(&up_to("1.2.0")).unwrap();
    let mut core = TestCore::start_on(&db).await;
    core.client.sign_in(PASSWORD).await;
    core.takes_plugins(&second).await;

    let back = core.get_until(EXAMPLE, |p| p["status"]["stage"] == "running").await["status"].clone();
    assert_eq!((&back["version"], &back["failed"]), (&json!("1.1.0"), &json!("1.2.0")));
}

#[tokio::test]
async fn what_a_former_owners_plugins_left_is_erased_before_the_router_has_another() {
    let plugins = PluginBox::new();
    installed(&plugins).await.stops();
    assert_eq!(plugins.host.states().plugins.len(), 1);

    // A new store on the same box: the factory reset didn't get at the plugins.
    let mut core = TestCore::signed_in().await;
    core.takes_plugins(&plugins).await;
    core.get_until(LIST, |_| plugins.host.states().plugins.is_empty()).await;

    core.post("/api/v1/setup/activate", json!({})).await;
    core.post(CHECK, json!({})).await;
    core.post(INSTALL, json!({})).await;
    assert_eq!(runs(&core, "1.0.0").await["says"]["text"], "Hello. Started once.");
}

/// The plugins on offer or installed, by id, each with its stage and what rules it out.
fn listed(list: &Value) -> Vec<(&str, &str, Option<&str>)> {
    let items = list["items"].as_array().unwrap().iter();
    items
        .map(|item| {
            let of = |field: &str| item["status"][field].as_str();
            (item["id"].as_str().unwrap(), of("stage").unwrap(), of("ruled_out"))
        })
        .collect()
}

#[tokio::test]
async fn a_router_with_little_memory_says_what_a_plugin_lacks_and_takes_it_once_another_is_removed() {
    const BELLS: &str = "/api/v1/plugins/bells/install";
    let plugins = PluginBox::new();
    plugins.host.has_memory(110);
    let core = installed(&plugins).await;
    plugins.published.lists(&Listing::Others).unwrap();

    // The example has 20 MiB of it, and Bells takes 100. The third is for a Raspberry Pi.
    let (_, list) = core.post(CHECK, json!({})).await;
    let lacks = "Needs 10 MB more memory.";
    assert_eq!(listed(&list), [("example", "running", None), ("bells", "on_offer", Some(lacks))]);
    let refused = core.post(BELLS, json!({})).await;
    assert_eq!(refused.1["message"], lacks);
    assert_eq!(code(refused), (409, "no_memory".into()));
    assert_eq!(code(core.post("/api/v1/plugins/fan/install", json!({})).await), (404, "no_such_plugin".into()));

    assert_eq!(core.delete(EXAMPLE).await.0, 204);
    assert_eq!(core.post(BELLS, json!({})).await.0, 202);
    core.get_until("/api/v1/plugins/bells", |p| p["status"]["stage"] == "running").await;
    let (_, list) = core.get(LIST).await;
    assert_eq!(listed(&list), [("bells", "running", None), ("example", "on_offer", Some(lacks))]);
}

#[tokio::test]
async fn an_installed_plugin_that_no_longer_fits_stays_installed_and_runs_once_it_does() {
    let plugins = PluginBox::new();
    plugins.published.lists(&Listing::Others).unwrap();
    let core = installed(&plugins).await;
    assert_eq!(core.post("/api/v1/plugins/bells/install", json!({})).await.0, 202);
    core.get_until("/api/v1/plugins/bells", |p| p["status"]["stage"] == "running").await;

    // As on a smaller router that the configuration was restored on.
    plugins.host.has_memory(110);
    let short = at(&core, "needs_memory").await;
    assert_eq!((&short["ruled_out"], &short["says"]), (&json!("Needs 10 MB more memory."), &json!(null)));
    let stopped = |p: &wrenway_hal::PluginState| p.id != "example" || p.running.is_none();
    core.get_until(LIST, |_| plugins.host.states().plugins.iter().all(stopped)).await;
    assert_eq!(core.get(EXAMPLE).await.1["spec"]["installed"], json!(true));

    plugins.host.has_memory(120);
    runs(&core, "1.0.0").await;
}

#[tokio::test]
async fn an_update_that_needs_more_memory_than_there_is_isnt_made_and_says_why() {
    let plugins = PluginBox::new();
    plugins.host.has_memory(110);
    let core = installed(&plugins).await;
    let mut index = plugins.published.offered().unwrap();
    let mut larger = index[0].versions[0].clone();
    larger.version = "1.1.0".parse().unwrap();
    larger.file = larger.file.replace("1.0.0", "1.1.0");
    larger.needs = wrenway_plugin_file::Memory { usual_mib: 150, most_mib: 150 }.into();
    index[0].versions.push(larger);
    plugins.published.publishes(index).unwrap();
    core.post(CHECK, json!({})).await;

    let shown = runs(&core, "1.0.0").await;
    assert_eq!((&shown["update"], &shown["ruled_out"]), (&json!("1.1.0"), &json!("Needs 40 MB more memory.")));
    assert_eq!(code(core.post(UPDATE, json!({})).await), (409, "no_memory".into()));
    assert_eq!(runs(&core, "1.0.0").await["says"], shown["says"], "it runs on");
}

#[tokio::test]
async fn a_plugin_for_other_hardware_is_listed_only_where_it_runs() {
    let plugins = PluginBox::new();
    plugins.host.is_hardware(&["raspberry-pi"]);
    plugins.published.lists(&Listing::Others).unwrap();
    let core = with_the_list(&plugins).await;
    let (_, list) = core.get(LIST).await;
    assert_eq!(listed(&list).iter().map(|(id, ..)| *id).collect::<Vec<_>>(), ["bells", "example", "fan"]);
}
