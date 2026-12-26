//! Names some access groups are refused (#383) at the HTTP level: the family filter itself, run as a box
//! runs it (`wrenway-fakes`), its lists fetched from a folder, and what the HAL is handed of it. Every name
//! is made up.

use std::{path::Path, time::Duration};

use serde_json::{Value, json};
use wrenway_core::plugins::Timing;
use wrenway_fakes::{
    name_lists::{ADULT, NameLists, UNSAFE_SEARCH, VPN},
    plugins::{Listing, Program, elsewhere},
};
use wrenway_hal::{NameAnswer, mock::Call};
use wrenway_plugin_family_filter_hagezi::{ID, lists};
use wrenway_plugin_file::PluginId;

use crate::support::{PASSWORD, PLUGINS_SOON, PluginBox, TestCore, eventually, lists_beside};

const FILTER: &str = "/api/v1/plugins/family-filter-hagezi";
const INSTALL: &str = "/api/v1/plugins/family-filter-hagezi/install";

/// A box with the family filter on offer, and its lists on the web: what outlives a core.
struct Home {
    folder: tempfile::TempDir,
    plugins: PluginBox,
    lists: NameLists,
}

impl Home {
    fn new() -> Home {
        let folder = tempfile::tempdir().unwrap();
        let web = lists_beside(&folder.path().join("name-lists"));
        let home = Home { plugins: PluginBox::new(), lists: NameLists::in_folder(&web).unwrap(), folder };
        home.plugins.published.lists(&Listing::FamilyFilter).unwrap();
        home.lists.family_filter(1).unwrap();
        home
    }

    fn db(&self) -> std::path::PathBuf {
        self.folder.path().join("store.sqlite")
    }

    /// An activated router with the filter installed and running.
    async fn installed(&self) -> TestCore {
        let mut core = TestCore::start_on(&self.db()).await;
        assert_eq!(core.client.save_password(PASSWORD).await.0, 201);
        assert_eq!(core.post("/api/v1/setup/activate", json!({})).await.0, 201);
        // A list a test holds back is waited for.
        core.takes_plugins_as(&self.plugins, Timing { stalled: Duration::from_secs(30), ..PLUGINS_SOON }).await;
        assert_eq!(core.post("/api/v1/plugins/check", json!({})).await.0, 200);
        assert_eq!(core.post(INSTALL, json!({})).await.0, 202);
        core.get_until(FILTER, |p| p["status"]["filter"].is_object()).await;
        core
    }
}

/// The owner sets `settings` of the filter.
async fn set(core: &TestCore, settings: Value) {
    let (status, answer) = core.patch(FILTER, json!({ "spec": { "settings": settings } })).await;
    assert_eq!(status, 200, "{answer}");
}

/// What a device in `group` is answered for `name`, by what the HAL was last handed.
fn answered(core: &TestCore, group: &str, name: &str) -> NameAnswer {
    core.mock.name_filters().expect("the area is handed at every start").answer(group, name)
}

async fn refused(core: &TestCore, group: &str, name: &str) {
    eventually(&format!("{name} to be refused in {group}"), || answered(core, group, name) == NameAnswer::Refused)
        .await;
}

/// How the filter is, once it is at `stage`.
async fn at(core: &TestCore, stage: &str) -> Value {
    core.get_until(FILTER, |p| p["status"]["filter"]["stage"] == stage).await["status"]["filter"].clone()
}

#[tokio::test]
async fn a_group_is_refused_what_the_lists_and_the_owner_say_and_no_other_group_is() {
    let home = Home::new();
    let core = home.installed().await;
    assert_eq!(at(&core, "off").await["groups"], json!([]));

    set(&core, json!({ "groups": ["visitors"] })).await;

    refused(&core, "visitors", ADULT).await;
    let on = at(&core, "on").await;
    assert_eq!((&on["groups"], &on["names"]), (&json!(["visitors"]), &json!(4)));
    assert!(on["fetched"].is_string(), "{on}");
    let search = NameAnswer::Instead("forcesafesearch.google.com".into());
    for (name, answer) in [
        ("www.adult.example.com", NameAnswer::Refused),
        (VPN, NameAnswer::Refused),
        (UNSAFE_SEARCH, NameAnswer::Refused),
        ("example.com", NameAnswer::AsEver),
        ("www.google.com", search),
    ] {
        assert_eq!(answered(&core, "visitors", name), answer, "{name}");
        assert_eq!(answered(&core, "home", name), NameAnswer::AsEver, "{name} at home");
    }

    // The owner's own sites, and safe search off.
    let own = json!({ "allowed": "adult.example", "blocked": "games.example.org", "safe_search": false });
    set(&core, own).await;
    refused(&core, "visitors", "games.example.org").await;
    for name in ["site-1.adult.example", "www.google.com", UNSAFE_SEARCH] {
        assert_eq!(answered(&core, "visitors", name), NameAnswer::AsEver, "{name}");
    }

    // Another group instead, at once: the change itself hands it over.
    set(&core, json!({ "groups": ["home"] })).await;
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::AsEver);
    assert_eq!(answered(&core, "home", ADULT), NameAnswer::Refused);
}

#[tokio::test]
async fn it_holds_while_the_plugin_doesnt_run_and_ends_when_it_is_removed() {
    let home = Home::new();
    let core = home.installed().await;
    set(&core, json!({ "groups": ["visitors"] })).await;
    refused(&core, "visitors", ADULT).await;

    let id: PluginId = ID.parse().unwrap();
    home.plugins.host.behaves(&id, Some(Program::Stops));
    core.get_until(FILTER, |p| p["status"]["stage"] == "not_working").await;
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::Refused);
    // Its groups are the router's own to know, so a change of them holds too.
    set(&core, json!({ "groups": ["home", "visitors"] })).await;
    assert_eq!(answered(&core, "home", ADULT), NameAnswer::Refused);

    assert_eq!(core.delete(FILTER).await.0, 204);
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::AsEver);
    assert_eq!(answered(&core, "home", ADULT), NameAnswer::AsEver);
    // Once it is erased, its lists are too.
    let kept = home.folder.path().join("name-lists");
    eventually("its lists to be deleted", || files_in(&kept) == 0).await;
}

fn files_in(folder: &Path) -> usize {
    std::fs::read_dir(folder).map_or(0, Iterator::count)
}

#[tokio::test]
async fn a_start_without_the_internet_refuses_the_same_before_any_device_gets_through() {
    let home = Home::new();
    {
        let core = home.installed().await;
        set(&core, json!({ "groups": ["visitors"], "blocked": "games.example.org" })).await;
        refused(&core, "visitors", "games.example.org").await;
        refused(&core, "visitors", ADULT).await;
        at(&core, "on").await;
        core.stops();
    }
    home.lists.none().unwrap();

    // The box has no word of its plugins yet.
    let core = TestCore::start_on(&home.db()).await;

    let calls = core.mock.calls();
    let (filters, reachability) = (
        calls.iter().position(|call| matches!(call, Call::ApplyNameFilters(_))).unwrap(),
        calls.iter().position(|call| matches!(call, Call::ApplyReachability(_))).unwrap(),
    );
    assert!(filters < reachability, "{filters} {reachability}");
    let Call::ApplyNameFilters(first) = &calls[filters] else { unreachable!() };
    for name in [ADULT, "games.example.org", VPN] {
        assert_eq!(first.answer("visitors", name), NameAnswer::Refused, "{name}");
    }
    assert_eq!(first.answer("home", ADULT), NameAnswer::AsEver);
}

#[tokio::test]
async fn a_list_that_hasnt_come_is_told_and_fetched_until_it_has() {
    let home = Home::new();
    home.lists.none().unwrap();
    let core = home.installed().await;
    set(&core, json!({ "groups": ["visitors"], "blocked": "games.example.org" })).await;

    let none = at(&core, "not_fetched").await;
    assert_eq!((&none["names"], &none["fetched"]), (&json!(0), &json!(null)));
    refused(&core, "visitors", "games.example.org").await;
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::AsEver);

    // Its first address answers with a page, so the next is asked.
    let [adult, ..] = lists();
    home.lists.family_filter(0).unwrap();
    home.lists.has(&adult.urls[1], &[ADULT], 0).unwrap();
    home.lists.says(&adult.urls[0], "<html>\n<p>Moved</p>\n</html>").unwrap();
    refused(&core, "visitors", ADULT).await;
    at(&core, "on").await;
}

#[tokio::test]
async fn a_list_is_fetched_again_and_one_that_cant_be_used_leaves_the_one_before() {
    let home = Home::new();
    let core = home.installed().await;
    set(&core, json!({ "groups": ["visitors"] })).await;
    refused(&core, "visitors", ADULT).await;
    at(&core, "on").await;
    let [adult, ..] = lists();

    // Days later there is a page in its place, at every address.
    adult.urls.iter().for_each(|url| home.lists.says(url, "Not found\n").unwrap());
    core.mock.jump_to("2030-01-05T12:00:00Z".parse().unwrap());
    // What wakes the lists' keeper: any change.
    set(&core, json!({ "blocked": "games.example.org" })).await;
    refused(&core, "visitors", "games.example.org").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::Refused);
    assert_eq!(at(&core, "on").await["fetched"], "2030-01-01T00:00:00Z", "the oldest of its lists");

    home.lists.has(&adult.urls[0], &["new.example.com"], 0).unwrap();
    refused(&core, "visitors", "new.example.com").await;
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::AsEver);
}

#[tokio::test]
async fn lists_an_update_has_at_other_addresses_take_the_place_of_those_before_once_all_have_come() {
    let home = Home::new();
    let id: PluginId = ID.parse().unwrap();
    {
        let core = home.installed().await;
        set(&core, json!({ "groups": ["visitors"], "blocked": "games.example.org" })).await;
        refused(&core, "visitors", "games.example.org").await;
        at(&core, "on").await;

        home.plugins.host.behaves(&id, Some(Program::Elsewhere));
        assert_eq!(at(&core, "not_fetched").await["names"], 4, "those before hold");
        assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::Refused);
        // What the owner changes meanwhile holds at once.
        set(&core, json!({ "blocked": "chat.example.org" })).await;
        refused(&core, "visitors", "chat.example.org").await;
        assert_eq!(answered(&core, "visitors", "games.example.org"), NameAnswer::AsEver);
        // One of the new ones came: it adds to them.
        home.lists.has(&elsewhere(&lists()[1].urls[0]), &["new-vpn.example.com"], 0).unwrap();
        refused(&core, "visitors", "new-vpn.example.com").await;
        assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::Refused);
        core.stops();
    }

    // A router that starts in the middle of it goes on as it was.
    let mut core = TestCore::start_on(&home.db()).await;
    for name in [ADULT, VPN, "new-vpn.example.com"] {
        assert_eq!(answered(&core, "visitors", name), NameAnswer::Refused, "{name}");
    }
    core.takes_plugins(&home.plugins).await;
    home.lists.has(&elsewhere(&lists()[0].urls[0]), &["new.example.com"], 0).unwrap();
    home.lists.has(&elsewhere(&lists()[2].urls[0]), &["new-search.example.com"], 0).unwrap();

    eventually("the new ones alone to hold", || answered(&core, "visitors", ADULT) == NameAnswer::AsEver).await;
    for name in ["new.example.com", "new-vpn.example.com", "new-search.example.com"] {
        assert_eq!(answered(&core, "visitors", name), NameAnswer::Refused, "{name}");
    }
    let kept = home.folder.path().join("name-lists");
    eventually("the ones before to be deleted", || files_in(&kept) == 3).await;
}

#[tokio::test]
async fn a_filter_is_on_only_once_the_hal_has_taken_it() {
    let home = Home::new();
    let core = home.installed().await;
    // Every area fails, so the hand-over never comes to the filters.
    core.mock.set_failing(true);
    core.report_lease("02:00:00:00:00:01", "tablet").await;

    set(&core, json!({ "groups": ["visitors"] })).await;
    let waits = at(&core, "taking_effect").await;
    assert_eq!((&waits["groups"], &waits["names"]), (&json!(["visitors"]), &json!(0)));
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::AsEver);

    core.mock.set_failing(false);
    core.report_lease("02:00:00:00:00:02", "phone").await;
    assert_eq!(at(&core, "on").await["names"], 4);
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::Refused);
}

#[tokio::test]
async fn the_newer_lists_of_a_night_are_handed_over_together() {
    let home = Home::new();
    let core = home.installed().await;
    set(&core, json!({ "groups": ["visitors"] })).await;
    refused(&core, "visitors", UNSAFE_SEARCH).await;
    at(&core, "on").await;
    let handed = || core.mock.calls().iter().filter(|call| matches!(call, Call::ApplyNameFilters(_))).count();
    let before = handed();
    for (list, name) in lists().iter().zip(["a.example.com", "b.example.com", "c.example.com"]) {
        home.lists.has(&list.urls[0], &[name], 0).unwrap();
    }

    // The second is slow to come: it is held until the test lets it go.
    let second = home.folder.path().join("lists-on-the-web").join(wrenway_fakes::makers::file_of(&lists()[1].urls[0]));
    std::fs::remove_file(&second).unwrap();
    rustix::fs::mkfifoat(rustix::fs::CWD, &second, rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR).unwrap();
    let mut held = std::fs::File::options().read(true).write(true).open(&second).unwrap();

    core.mock.jump_to("2030-01-05T12:00:00Z".parse().unwrap());
    core.post("/api/v1/plugins/check", json!({})).await;
    let kept = home.folder.path().join("name-lists");
    let first_came = || {
        let files = std::fs::read_dir(&kept).unwrap().flatten();
        files.filter_map(|file| std::fs::read_to_string(file.path()).ok()).any(|list| list.contains("a.example.com"))
    };
    eventually("the first to be fetched", first_came).await;
    // Whatever else wakes the hand-over meanwhile hands over none of it alone.
    for _ in 0..3 {
        core.post("/api/v1/plugins/check", json!({})).await;
    }
    assert_eq!(handed(), before, "the others are still to come");
    std::io::Write::write_all(&mut held, b"b.example.com\n").unwrap();
    // Let go only once it was read: a pipe opened after that would wait for good.
    eventually("the second to be read", || rustix::io::ioctl_fionread(&held).unwrap() == 0).await;
    drop(held);

    refused(&core, "visitors", "a.example.com").await;
    for name in ["b.example.com", "c.example.com"] {
        assert_eq!(answered(&core, "visitors", name), NameAnswer::Refused, "{name}");
    }
    assert_eq!(handed(), before + 1, "the resolver starts again each time");
}

#[tokio::test]
async fn filters_the_hal_cant_take_are_told_and_tried_again_and_hold_up_nothing_else() {
    let home = Home::new();
    let core = home.installed().await;
    core.mock.set_refusing_name_filters(Some("the resolver didn't start"));
    let reachability =
        |core: &TestCore| core.mock.calls().iter().filter(|call| matches!(call, Call::ApplyReachability(_))).count();
    let before = reachability(&core);

    set(&core, json!({ "groups": ["visitors"] })).await;
    at(&core, "not_taken").await;
    // Another change is handed over as ever.
    core.report_lease("02:00:00:00:00:01", "tablet").await;
    eventually("the reachability to be handed", || reachability(&core) > before).await;

    core.mock.set_refusing_name_filters(None);
    at(&core, "on").await;
    assert_eq!(answered(&core, "visitors", ADULT), NameAnswer::Refused);
}
