//! Plugins: the core hands files it downloaded, and the HAL unpacks, checks, runs and erases them. A
//! plugin keeps what it stored through an update and back, one that crashes is started again while the
//! others run on, one that isn't what it should be never runs, and none of it touches the household's
//! internet. What a plugin can't do is tried from inside one, the probe
//! (`crates/behaviour/probe`).

use std::time::{Duration, Instant};

use wrenway_behaviour::{Core, INTERNET, Os, Testbed, everyone_at_home, plugin_files};
use wrenway_hal::{
    Dhcp, Hal, HalError, InternetOff, InternetOffGroup, Networks, PluginActivity, PluginRefusal, PluginRun,
    PluginState, PluginStates, Plugins,
};
use wrenway_plugin::{Client, Configuration, Group, Status};

use super::{
    drift::SOON,
    reachability::{LAN, at, household},
};

/// How long whatever the HAL does with a plugin takes at most here.
const SOON_ENOUGH: Duration = Duration::from_secs(30);

/// A box that runs plugins; none on a run whose boxes have OpenWrt, which take none.
async fn a_box_that_runs_plugins() -> Option<Testbed> {
    match Os::of_this_run() {
        Os::OpenWrt => None,
        Os::Debian => Some(Testbed::start().await),
    }
}

fn run(id: &str, version: &str, file: Option<&str>) -> PluginRun {
    PluginRun { id: id.into(), version: version.into(), file: file.map(Into::into) }
}

/// Hands the area `serial`, and waits until each plugin in it is `state` there; gives what the HAL then
/// tells.
async fn hand(core: &Core, serial: u64, run: Vec<PluginRun>, state: PluginActivity) -> PluginStates {
    let ids: Vec<String> = run.iter().map(|r| r.id.clone()).collect();
    core.apply_plugins(Plugins { serial, run, erase: vec![] }).await.expect("the HAL takes the area");
    told(core, serial, |states| ids.iter().all(|id| plugin(states, id).is_some_and(|p| p.state == state))).await
}

/// What the HAL tells of the plugins once it is about the area `serial` and `matches`.
async fn told(core: &Core, serial: u64, matches: impl Fn(&PluginStates) -> bool) -> PluginStates {
    let about = |states: &PluginStates| states.serial == Some(serial) && matches(states);
    let heard = core.heard(0, SOON_ENOUGH, |o| o.plugins.as_ref().is_some_and(about)).await;
    let heard = heard.unwrap_or_else(|e| panic!("{e}; the last told: {:?}", last(core)));
    heard.plugins.unwrap()
}

/// What the HAL told last.
fn last(core: &Core) -> Option<PluginStates> {
    core.heard_after(0).into_iter().rev().find_map(|o| o.plugins)
}

fn plugin<'a>(states: &'a PluginStates, id: &str) -> Option<&'a PluginState> {
    states.plugins.iter().find(|p| p.id == id)
}

fn example(states: &PluginStates) -> &PluginState {
    plugin(states, "example").expect("the example is told of")
}

fn versions(state: &PluginState) -> Vec<&str> {
    state.on_disk.iter().map(|on| on.version.as_str()).collect()
}

/// The example's settings, as the core hands them before the owner changed any.
fn greeting(greeting: &str) -> Configuration {
    let settings = [("greeting".to_string(), greeting.into()), ("ending".to_string(), "!".into())];
    Configuration { settings: settings.into(), ..Configuration::default() }
}

async fn says(plugin: &Client) -> String {
    let Status { text, .. } = plugin.status().await.expect("the plugin answers");
    text.unwrap_or_default()
}

/// What the running plugin of `states` says, on a connection of its own.
async fn example_says(bed: &Testbed, states: &PluginStates) -> String {
    says(&bed.plugin(example(states), greeting("Hello"))).await
}

#[tokio::test]
async fn a_box_says_whether_it_runs_plugins_and_takes_no_area_when_it_doesnt() {
    let bed = Testbed::start().await;
    let core = bed.core();
    let runs_plugins = Os::of_this_run() == Os::Debian;

    let handshake = core.connect().await.unwrap();
    let taken = core.apply_plugins(Plugins { serial: 1, ..Plugins::default() }).await;

    assert_eq!(handshake.plugins, runs_plugins);
    assert_eq!(taken.is_ok(), runs_plugins, "{taken:?}");
}

#[tokio::test]
async fn a_plugin_installed_from_its_file_runs_and_its_settings_reach_it() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;

    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;

    let told = example(&states);
    assert_eq!((told.running.as_deref(), versions(told), told.restarts), (Some("1.0.0"), vec!["1.0.0"], 0));
    let on_disk = &told.on_disk[0];
    assert_eq!((on_disk.interface, on_disk.name.as_str()), (2, "Example"));
    assert_eq!(on_disk.settings[0]["name"], "greeting", "its manifest's settings are told");
    assert!(states.free_bytes.is_some_and(|free| free > 0), "{states:?}");
    assert!(states.memory_mib.is_some_and(|memory| memory > 0), "{states:?}");
    assert_eq!(on_disk.needs["memory"]["most_mib"], 64, "and what it needs");
    assert_eq!(bed.memory_limit("wrenway-plugin@example.service").await, 64 << 20);
    let together = u64::from(states.memory_mib.unwrap()) << 20;
    assert_eq!(bed.memory_limit("wrenway-plugins.slice").await, together);

    let plugin = bed.plugin(told, greeting("Hello"));
    assert_eq!(says(&plugin).await, "Hello! Started once.");
    let home = Group { id: "home".into(), name: "Home".into(), subnets: vec!["192.0.2.0/24".into()] };
    let changed = Configuration { groups: [("groups".to_string(), vec![home])].into(), ..greeting("Welcome") };
    plugin.configure(changed).await.expect("the plugin takes its settings");
    assert_eq!(says(&plugin).await, "Welcome, Home! Started once.");
}

#[tokio::test]
async fn an_update_keeps_what_the_plugin_stored_and_so_does_going_back() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let old = bed.download("old", &plugin_files::example("1.0.0")).await;
    let new = bed.download("new", &plugin_files::example("1.1.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&old))], PluginActivity::Running).await;
    assert_eq!(example_says(&bed, &states).await, "Hello! Started once.");

    let states = hand(&core, 2, vec![run("example", "1.1.0", Some(&new))], PluginActivity::Running).await;
    assert_eq!(example(&states).running.as_deref(), Some("1.1.0"));
    assert_eq!(versions(example(&states)), ["1.0.0", "1.1.0"], "the version before stays, to go back to");
    assert_eq!(example_says(&bed, &states).await, "Hello! Started 2 times.");
    let unpacking = core.heard_after(0).into_iter().filter_map(|o| o.plugins).any(|states| {
        states.serial == Some(2)
            && example(&states).state == PluginActivity::Unpacking
            && example(&states).running.as_deref() == Some("1.0.0")
    });
    assert!(unpacking, "the version before runs on while the new one is unpacked");

    let states = hand(&core, 3, vec![run("example", "1.0.0", None)], PluginActivity::Running).await;
    assert_eq!(example(&states).running.as_deref(), Some("1.0.0"));
    assert_eq!(example_says(&bed, &states).await, "Hello! Started 3 times.");

    // The next version that is unpacked takes the place of the one that no longer runs.
    let next = bed.download("next", &plugin_files::example("1.2.0")).await;
    let states = hand(&core, 4, vec![run("example", "1.2.0", Some(&next))], PluginActivity::Running).await;
    assert_eq!(versions(example(&states)), ["1.0.0", "1.2.0"]);
}

#[tokio::test]
async fn a_plugin_that_crashes_is_started_again_ever_more_slowly_and_the_others_run_on() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let probe = bed.download("probe", &plugin_files::probe()).await;
    let broken = bed.download("broken", &plugin_files::broken_example("1.0.0", "crash")).await;
    let both = vec![run("probe", "1.0.0", Some(&probe)), run("example", "1.0.0", Some(&broken))];
    core.apply_plugins(Plugins { serial: 1, run: both, erase: vec![] }).await.unwrap();

    let restarts = |n| move |states: &PluginStates| plugin(states, "example").is_some_and(|p| p.restarts >= n);
    told(&core, 1, restarts(1)).await;
    let first = Instant::now();
    let states = told(&core, 1, restarts(3)).await;
    assert!(first.elapsed() > Duration::from_secs(2), "each wait is longer than the one before");
    let broken = example(&states);
    assert_eq!((broken.state, broken.running.as_deref()), (PluginActivity::Restarting, Some("1.0.0")));
    let other = plugin(&states, "probe").unwrap();
    assert_eq!((other.state, other.restarts), (PluginActivity::Running, 0));
    assert!(bed.plugin(other, Configuration::default()).status().await.is_ok());

    // A version that works takes the broken one's place.
    let fixed = bed.download("fixed", &plugin_files::example("1.0.1")).await;
    let run = vec![run("probe", "1.0.0", None), run("example", "1.0.1", Some(&fixed))];
    let states = hand(&core, 2, run, PluginActivity::Running).await;
    assert_eq!(example(&states).restarts, 0, "the count is the version's that runs");
    assert!(example_says(&bed, &states).await.starts_with("Hello! Started "));
}

#[tokio::test]
async fn a_call_to_a_plugin_that_was_killed_waits_until_it_is_back() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    let plugin = bed.plugin(example(&states), greeting("Hello"));
    assert_eq!(says(&plugin).await, "Hello! Started once.");

    bed.crash_plugin("example").await;

    assert_eq!(says(&plugin).await, "Hello! Started 2 times.", "and it has its settings again");
    told(&core, 1, |states| example(states).restarts == 1 && example(states).state == PluginActivity::Running).await;
}

#[tokio::test]
async fn a_file_that_isnt_what_it_should_be_is_refused_and_the_version_before_runs_on() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let good = bed.download("good", &plugin_files::example("1.0.0")).await;
    hand(&core, 1, vec![run("example", "1.0.0", Some(&good))], PluginActivity::Running).await;
    let mut damaged = plugin_files::example("1.1.0");
    let last = damaged.len() - 100;
    damaged[last] ^= 1;
    let files = [
        (plugin_files::example_signed_by_another("1.1.0"), PluginRefusal::NotSigned),
        (damaged, PluginRefusal::Damaged),
        (plugin_files::example("1.2.0"), PluginRefusal::Damaged),
        (plugin_files::probe(), PluginRefusal::Damaged),
    ];

    for (serial, (file, reason)) in (2..).zip(files) {
        let file = bed.download("bad", &file).await;
        let states = hand(&core, serial, vec![run("example", "1.1.0", Some(&file))], PluginActivity::Refused).await;

        let told = example(&states);
        assert_eq!((told.reason, told.running.as_deref()), (Some(reason), Some("1.0.0")), "file {serial}");
        assert_eq!(versions(told), ["1.0.0"], "nothing is left of file {serial}");
        assert_eq!(example_says(&bed, &states).await, "Hello! Started once.");
    }
    // Refused, it is tried again when the area comes with another number.
    let file = bed.download("bad", &plugin_files::example("1.1.0")).await;
    hand(&core, 9, vec![run("example", "1.1.0", Some(&file))], PluginActivity::Running).await;
}

#[tokio::test]
async fn an_area_with_an_id_that_isnt_one_or_twice_the_same_is_refused_and_the_last_stands() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;

    let area = |run, erase: &[&str]| Plugins { serial: 2, run, erase: erase.iter().map(|id| id.to_string()).collect() };
    for wrong in [
        area(vec![run("../etc", "1.0.0", None)], &[]),
        area(vec![run("example", "../..", None)], &[]),
        area(vec![run("example", "1.0.0", None), run("example", "1.1.0", None)], &[]),
        area(vec![run("example", "1.0.0", None)], &["example"]),
        area(vec![], &["Example"]),
    ] {
        assert!(core.apply_plugins(wrong.clone()).await.is_err(), "{wrong:?}");
    }

    assert_eq!(example_says(&bed, &states).await, "Hello! Started once.");
}

#[tokio::test]
async fn a_plugin_taken_off_the_list_keeps_what_it_stored_and_one_erased_doesnt() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    // It runs a moment before it has counted its start: only its answer says that it has.
    assert_eq!(example_says(&bed, &states).await, "Hello! Started once.");

    core.apply_plugins(Plugins { serial: 2, ..Plugins::default() }).await.unwrap();
    let states = told(&core, 2, |s| example(s).state == PluginActivity::Stopped).await;
    let told_of = example(&states);
    assert_eq!((versions(told_of), &told_of.running, &told_of.endpoint), (vec!["1.0.0"], &None, &None));
    let states = hand(&core, 3, vec![run("example", "1.0.0", None)], PluginActivity::Running).await;
    assert_eq!(example_says(&bed, &states).await, "Hello! Started 2 times.");

    let erase = vec!["example".to_string(), "unheard-of".to_string()];
    core.apply_plugins(Plugins { serial: 4, run: vec![], erase }).await.unwrap();
    let states = told(&core, 4, |s| s.plugins.iter().all(|p| p.state == PluginActivity::Erased)).await;
    assert_eq!((states.plugins.len(), versions(example(&states))), (2, vec![]));
    assert!(!bed.keeps_plugin("example").await);

    // Without a file there is nothing to run, and the core is told so.
    hand(&core, 5, vec![run("example", "1.0.0", None)], PluginActivity::Stopped).await;
    let states = hand(&core, 6, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    assert_eq!(example_says(&bed, &states).await, "Hello! Started once.");
}

#[tokio::test]
async fn what_a_plugin_keeps_is_saved_while_it_runs_and_goes_on_on_another_box() {
    let (Some(here), Some(there)) = tokio::join!(a_box_that_runs_plugins(), a_box_that_runs_plugins()) else { return };
    let core = here.core();
    core.connect().await.unwrap();
    let file = here.download("example", &plugin_files::example("1.0.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    let plugin = here.plugin(example(&states), greeting("Hello"));
    assert_eq!(says(&plugin).await, "Hello! Started once.");

    let (saved, none) = (here.beside_the_store("saved", b"").await, here.beside_the_store("none", b"").await);
    core.save_plugin_data("example", &saved).await.unwrap();
    core.save_plugin_data("unheard-of", &none).await.unwrap();
    assert_eq!(says(&plugin).await, "Hello! Started once.", "it ran on, on the same connection");
    let refused = core.save_plugin_data("example", &saved).await;
    assert!(refused.is_err(), "a file that holds something is never written over: {refused:?}");
    assert_eq!(here.read_cores_file(&none).await, b"", "one that keeps nothing");

    // Onto a box that never had it, before its files come; and over what it keeps there by then.
    let saved = there.beside_the_store("saved", &here.read_cores_file(&saved).await).await;
    let core = there.core();
    core.connect().await.unwrap();
    core.restore_plugin_data("example", &saved).await.unwrap();
    let file = there.download("example", &plugin_files::example("1.0.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    assert_eq!(example_says(&there, &states).await, "Hello! Started 2 times.");
    there.crash_plugin("example").await;
    let states = told(&core, 1, |s| example(s).restarts == 1 && example(s).state == PluginActivity::Running).await;
    assert_eq!(example_says(&there, &states).await, "Hello! Started 3 times.", "what it keeps is its own to write");

    core.restore_plugin_data("example", &saved).await.unwrap();
    let states = hand(&core, 2, vec![run("example", "1.0.0", None)], PluginActivity::Running).await;
    assert_eq!(example_says(&there, &states).await, "Hello! Started 2 times.");
}

#[tokio::test]
async fn a_hal_that_starts_again_leaves_the_plugins_running_and_tells_of_them() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;
    let states = hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    let plugin = bed.plugin(example(&states), greeting("Hello"));

    for crash in [false, true] {
        let since = core.heard_so_far();
        if crash {
            bed.crash_hal().await;
        } else {
            bed.restart_hal().await;
        }
        core.connect().await.unwrap();

        // No area was handed yet. The HAL before may have told of its last one since.
        let heard = core
            .heard(since, SOON_ENOUGH, |o| o.plugins.as_ref().is_some_and(|p| p.serial.is_none()))
            .await
            .unwrap()
            .plugins
            .unwrap();
        let told = example(&heard);
        assert_eq!((told.state, told.running.as_deref()), (PluginActivity::Running, Some("1.0.0")));
        assert_eq!(versions(told), ["1.0.0"]);
        let serial = if crash { 3 } else { 2 };
        hand(&core, serial, vec![run("example", "1.0.0", None)], PluginActivity::Running).await;
        assert_eq!(says(&plugin).await, "Hello! Started once.");
    }
}

#[tokio::test]
async fn a_version_damaged_on_the_disk_isnt_started_and_is_unpacked_again_from_a_file() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;
    hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    core.apply_plugins(Plugins { serial: 2, ..Plugins::default() }).await.unwrap();
    told(&core, 2, |s| example(s).state == PluginActivity::Stopped).await;

    bed.damage_plugin("example", "1.0.0").await;
    core.apply_plugins(Plugins { serial: 3, run: vec![run("example", "1.0.0", None)], erase: vec![] }).await.unwrap();
    // The core reads from it that the version is to be downloaded again.
    let gone = |s: &PluginStates| example(s).state == PluginActivity::Stopped && versions(example(s)).is_empty();
    told(&core, 3, gone).await;

    let states = hand(&core, 4, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    assert_eq!(example_says(&bed, &states).await, "Hello! Started 2 times.");
}

#[tokio::test]
async fn an_update_damaged_on_the_disk_leaves_the_version_that_runs_alone() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let old = bed.download("old", &plugin_files::example("1.0.0")).await;
    let new = bed.download("new", &plugin_files::example("1.1.0")).await;
    hand(&core, 1, vec![run("example", "1.0.0", Some(&old))], PluginActivity::Running).await;
    hand(&core, 2, vec![run("example", "1.1.0", Some(&new))], PluginActivity::Running).await;
    let states = hand(&core, 3, vec![run("example", "1.0.0", None)], PluginActivity::Running).await;
    assert_eq!(versions(example(&states)), ["1.0.0", "1.1.0"]);
    let since = core.heard_so_far();

    bed.damage_plugin("example", "1.1.0").await;
    core.apply_plugins(Plugins { serial: 4, run: vec![run("example", "1.1.0", None)], erase: vec![] }).await.unwrap();

    // The core reads from it that the new version is to be downloaded again.
    let states = told(&core, 4, |s| versions(example(s)) == ["1.0.0"]).await;
    assert_eq!(example_says(&bed, &states).await, "Hello! Started 3 times.", "it was never stopped");
    let told_since = core.heard_after(since).into_iter().filter_map(|o| o.plugins);
    let running: Vec<_> = told_since.map(|states| example(&states).running.clone()).collect();
    assert!(running.iter().all(|version| version.as_deref() == Some("1.0.0")), "{running:?}");

    let states = hand(&core, 5, vec![run("example", "1.1.0", Some(&new))], PluginActivity::Running).await;
    assert_eq!(example(&states).running.as_deref(), Some("1.1.0"));
    assert_eq!(example_says(&bed, &states).await, "Hello! Started 4 times.");
}

/// What came of `what`, tried by the probe.
async fn tries(probe: &Client, what: impl Into<String>) -> String {
    let settings = [("try".to_string(), what.into().into())];
    probe.configure(Configuration { settings: settings.into(), ..Configuration::default() }).await.expect("it is told");
    says(probe).await
}

#[tokio::test]
async fn a_plugin_reaches_the_web_ui_the_resolver_and_the_household_but_no_other_plugin_nor_the_box_s_files() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    bed.serve_as_core().await;
    let core = bed.core();
    core.connect().await.unwrap();
    let networks = Networks {
        wan: Some(1),
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    };
    core.apply_networks(networks).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", &format!("{}/24", at(10)), LAN).await;
    let probe = bed.download("probe", &plugin_files::probe()).await;
    let other = bed.download("example", &plugin_files::example("1.0.0")).await;
    let both = vec![run("probe", "1.0.0", Some(&probe)), run("example", "1.0.0", Some(&other))];
    let states = hand(&core, 1, both, PluginActivity::Running).await;
    let probe = bed.plugin(plugin(&states, "probe").unwrap(), Configuration::default());

    let me = tries(&probe, "whoami").await;
    let me: Vec<&str> = me.split(' ').collect();
    assert!(me[0] != "0" && me[1] != "0", "no root: {me:?}");
    assert_eq!(me[2], "0000000000000000", "no capabilities");

    // Of the box, only its resolver and the certificate authorities; of its own, what it keeps.
    assert_eq!(tries(&probe, "list /usr").await, "", "nothing of the image's");
    assert_eq!(tries(&probe, "list /etc").await, "resolv.conf ssl");
    assert_eq!(tries(&probe, "write /var/lib/wrenway-plugin-probe/mine").await, "yes");
    let writes = ["/plugin", "/etc/resolv.conf", "/new"];
    let hidden = ["/var/lib/wrenway-plugin-example/starts", "/var/lib/private/wrenway-plugin-example/starts"];
    let sockets = ["/run/wrenway/hal.sock", "/run/wrenway-plugins/example.sock", "/run/dbus/system_bus_socket"];
    let more = ["/run/systemd/private", "/run/systemd/journal/socket"];
    for path in writes {
        assert_ne!(tries(&probe, format!("write {path}")).await, "yes", "{path}");
    }
    for path in hidden {
        assert!(tries(&probe, format!("read {path}")).await.contains("os error"), "{path}");
    }
    for path in sockets.into_iter().chain(more) {
        assert_ne!(tries(&probe, format!("call {path}")).await, "yes", "{path}");
    }

    // The web UI and the resolver answer it, on the LAN address and on loopback: a VPN's plugin lets the
    // owner manage the box from afar.
    for to in [format!("{LAN}:443"), "127.0.0.1:443".into(), format!("{LAN}:53"), "127.0.0.1:53".into()] {
        assert_eq!(tries(&probe, format!("connect {to}")).await, "yes", "{to}");
    }
    assert_eq!(tries(&probe, "resolve router.home.arpa").await, LAN);
    let refused = tries(&probe, format!("connect {}:80", at(10))).await;
    assert!(refused.contains("refused"), "the tablet answers it: {refused}");
    let mut ui = bed.connect(&tablet, &format!("{LAN}:443")).await;
    assert_eq!(ui.exchange("hello").await.as_deref(), Ok("hello"));

    // What it logs is in the plugins' journal, whoever it says it is.
    assert_eq!(tries(&probe, "log forged").await, "yes");
    assert!(bed.plugins_logs_hold("forged").await && !bed.logs_hold("forged").await);

    // It may listen, but not on a privileged port. The router's own ports above those are kept from it by
    // a BPF program of systemd's (`SocketBindDeny=`), which a rootless container can't load.
    assert_eq!(tries(&probe, "bind udp:41641").await, "yes");
    for port in ["udp:53", "udp:67", "tcp:80"] {
        assert!(tries(&probe, format!("bind {port}")).await.contains("ermission denied"), "{port}");
    }

    // However many connections it opens, to the web UI or to a device, the box has room for the household's.
    let opened: u32 = tries(&probe, format!("hold {LAN}")).await.parse().unwrap();
    assert!((250..=256).contains(&opened), "{opened} of 1000 to the box");
    let mut ui = bed.connect(&tablet, &format!("{LAN}:443")).await;
    assert_eq!(ui.exchange("hello").await.as_deref(), Ok("hello"));
    let opened: u32 = tries(&probe, format!("flood {}", at(10))).await.parse().unwrap();
    assert!((3000..=4096).contains(&opened), "{opened} of 10000");
    let mut ui = bed.connect(&tablet, &format!("{LAN}:443")).await;
    assert_eq!(ui.exchange("hello").await.as_deref(), Ok("hello"));
}

/// Tailscale's plugin may give a device at home, which its owner took along before, the internet through
/// its tunnel to the router (docs/plugins/tailscale.md).
#[tokio::test]
async fn a_group_without_the_internet_or_with_it_off_has_no_tunnel_to_a_plugin_either() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let networks = Networks {
        wan: Some(1),
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    };
    core.apply_networks(networks).await.unwrap();
    let (tablet, camera, phone) = ("02:00:00:00:00:01", "02:00:00:00:00:02", "02:00:00:00:00:03");
    let mut groups = household(&[tablet], &[camera], &[phone], &[]);
    // A visitor's devices don't reach each other here, though the box reaches them.
    groups.groups.last_mut().unwrap().reaches.clear();
    core.apply_reachability(groups).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let tablet = bed.plug_client(2, "tablet", tablet, &format!("{}/24", at(10)), LAN).await;
    let switch = bed.plug_switch(3).await;
    let camera = bed.plug_client_into(&switch, "camera", camera, &format!("{}/24", at(11)), LAN).await;
    let phone = bed.plug_client_into(&switch, "phone", phone, &format!("{}/24", at(12)), LAN).await;
    for device in [&tablet, &camera, &phone] {
        bed.answers_datagrams(device, 41641).await;
    }
    let probe = bed.download("probe", &plugin_files::probe()).await;
    let states = hand(&core, 1, vec![run("probe", "1.0.0", Some(&probe))], PluginActivity::Running).await;
    let probe = bed.plugin(plugin(&states, "probe").unwrap(), Configuration::default());
    let tunnel = async |address| tries(&probe, format!("tunnel {address}:41641")).await;
    let off = |groups: &[&str]| InternetOff {
        groups: groups.iter().map(|id| InternetOffGroup { id: id.to_string(), until: None }).collect(),
    };

    // The second goes out on a connection the first's answer has marked with the device's group.
    for address in [at(10), at(10), at(12), at(12)] {
        assert_eq!(tunnel(address.clone()).await, "yes", "{address}");
    }
    assert_ne!(tunnel(at(11)).await, "yes", "the camera's: IoT has no internet");

    core.apply_internet_off(off(&["home"])).await.unwrap();
    assert_ne!(tunnel(at(10)).await, "yes", "the tablet's, on a connection open since before");
    assert_eq!(tunnel(at(12)).await, "yes", "a visitor's stays");

    core.apply_internet_off(off(&[])).await.unwrap();
    assert_eq!(tunnel(at(10)).await, "yes", "the tablet's is back");
}

#[tokio::test]
async fn a_plugin_stops_at_once_while_another_is_being_unpacked() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let example_file = bed.download("example", &plugin_files::example("1.0.0")).await;
    let probe = bed.download("probe", &plugin_files::probe()).await;
    hand(&core, 1, vec![run("example", "1.0.0", Some(&example_file))], PluginActivity::Running).await;
    bed.takes_long_over_plugins().await;
    let both = vec![run("example", "1.0.0", None), run("probe", "1.0.0", Some(&probe))];
    core.apply_plugins(Plugins { serial: 2, run: both, erase: vec![] }).await.unwrap();
    told(&core, 2, |s| plugin(s, "probe").is_some_and(|p| p.state == PluginActivity::Unpacking)).await;

    let removed = Instant::now();
    let probe_alone = vec![run("probe", "1.0.0", Some(&probe))];
    core.apply_plugins(Plugins { serial: 3, run: probe_alone, erase: vec![] }).await.unwrap();

    told(&core, 3, |s| example(s).running.is_none()).await;
    assert!(removed.elapsed() < Duration::from_secs(10), "after {:?}", removed.elapsed());
    let deadline = Duration::from_secs(90);
    let runs = |s: &PluginStates| plugin(s, "probe").is_some_and(|p| p.state == PluginActivity::Running);
    let heard = core.heard(0, deadline, |o| o.plugins.as_ref().is_some_and(runs)).await;
    heard.expect("the other is unpacked all the same");
}

#[tokio::test]
async fn the_household_never_notices_a_plugin_installed_updated_crashing_or_erased() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    bed.read_back_every(SOON).await;
    bed.plug_isp(1).await;
    let core = bed.core();
    core.connect().await.unwrap();
    let networks = Networks {
        wan: Some(1),
        lan_address: LAN.into(),
        lan_prefix: 24,
        groups: vec![],
        trunks: vec![],
        ..Networks::default()
    };
    core.apply_networks(networks).await.unwrap();
    core.apply_reachability(everyone_at_home()).await.unwrap();
    core.apply_dhcp(Dhcp { ports: vec![2, 3], ..Dhcp::default() }).await.unwrap();
    let on_the_wan = core.heard(0, SOON_ENOUGH, |o| o.upstream.as_ref().is_some_and(|u| u.lease.is_some())).await;
    on_the_wan.expect("the WAN's lease");
    let tablet = bed.plug_client(2, "tablet", "02:00:00:00:00:01", &format!("{}/24", at(10)), LAN).await;
    let mut open = bed.connect(&tablet, &format!("{INTERNET}:7")).await;
    let before = open.exchange("a line").await.expect("the internet answers");
    bed.keep_pinging(&tablet, INTERNET).await;

    let old = bed.download("old", &plugin_files::example("1.0.0")).await;
    hand(&core, 1, vec![run("example", "1.0.0", Some(&old))], PluginActivity::Running).await;
    let broken = bed.download("broken", &plugin_files::broken_example("1.1.0", "crash")).await;
    core.apply_plugins(Plugins { serial: 2, run: vec![run("example", "1.1.0", Some(&broken))], erase: vec![] })
        .await
        .unwrap();
    told(&core, 2, |s| example(s).restarts >= 2).await;
    core.apply_plugins(Plugins { serial: 3, run: vec![], erase: vec!["example".into()] }).await.unwrap();
    told(&core, 3, |s| example(s).state == PluginActivity::Erased).await;
    // The HAL reads everything back at least once more.
    tokio::time::sleep(Duration::from_secs(2 * SOON)).await;

    let (sent, unanswered) = bed.pings_unanswered(&tablet).await;
    assert!(sent > 0 && unanswered == 0, "{unanswered} of {sent} pings lost");
    assert_eq!(open.exchange("a line").await, Ok(before), "an open connection stays open");
    let drifts: Vec<_> = core.heard_after(0).into_iter().filter_map(|o| o.drift).collect();
    assert_eq!(drifts, vec![], "the box is as the core handed it");
}

#[tokio::test]
async fn a_factory_reset_erases_every_plugin_and_what_it_kept() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let example_file = bed.download("example", &plugin_files::example("1.0.0")).await;
    let probe = bed.download("probe", &plugin_files::probe()).await;
    let both = vec![run("example", "1.0.0", Some(&example_file)), run("probe", "1.0.0", Some(&probe))];
    let states = hand(&core, 1, both, PluginActivity::Running).await;
    // One that makes it hard: it keeps a file in a sticky folder, which only its own user may delete, and
    // doesn't stop when it is told to.
    let probe = bed.plugin(plugin(&states, "probe").unwrap(), Configuration::default());
    assert_eq!(tries(&probe, "keep /var/lib/wrenway-plugin-probe/tmp").await, "yes");
    assert_eq!(tries(&probe, "log signed in as somebody").await, "yes");
    assert!(bed.plugins_logs_hold("signed in as somebody").await);
    assert_eq!(tries(&probe, "freeze").await, "yes");
    tokio::time::sleep(Duration::from_secs(1)).await;
    let kept = bed.keeps_plugins().await;
    let since = core.heard_so_far();

    core.factory_reset().await.expect("the factory reset");

    assert!(kept);
    assert!(!bed.keeps_plugins().await, "nothing of a plugin is left");
    assert!(!bed.plugins_logs_hold("signed in as somebody").await, "nor what it logged");
    let none = |states: &PluginStates| states.serial.is_none() && states.plugins.is_empty();
    core.heard(since, SOON_ENOUGH, |o| o.plugins.as_ref().is_some_and(none)).await.expect("no plugin is told of");
    // The box goes down after it. Should it not, plugins run again once the core hands them.
    let states = hand(&core, 2, vec![run("example", "1.0.0", Some(&example_file))], PluginActivity::Running).await;
    assert_eq!(example_says(&bed, &states).await, "Hello! Started once.");
}

#[tokio::test]
async fn a_factory_reset_that_cant_delete_everything_deletes_the_rest_with_the_logs_and_says_so() {
    let Some(bed) = a_box_that_runs_plugins().await else { return };
    let core = bed.core();
    core.connect().await.unwrap();
    let file = bed.download("example", &plugin_files::example("1.0.0")).await;
    hand(&core, 1, vec![run("example", "1.0.0", Some(&file))], PluginActivity::Running).await;
    bed.log_on_the_box("the tablet asked for an address").await;
    bed.hold_on_to_plugins().await;

    let reset = core.factory_reset().await;

    assert!(matches!(reset, Err(HalError::Failed(_))), "{reset:?}");
    assert!(!bed.keeps_plugin("example").await, "neither its files nor what it kept");
    assert!(!bed.logs_hold("the tablet asked for an address").await, "the logs are erased all the same");

    bed.let_go_of_plugins().await;
    core.factory_reset().await.expect("the factory reset, once more");
    assert!(!bed.keeps_plugins().await);
}
