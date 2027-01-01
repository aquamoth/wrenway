//! The plugins, as the HAL, its program `wrenway-plugins` (`src/bin/`) and the image's units agree on
//! them, and the HAL's decisions about them (pure). See `docs/design/plugins.md`, "How it runs".
//!
//! - **The store** ([`STORE`]), on `/var`, holds each unpacked version (`<id>/<version>/`). Only the
//!   program writes it ([`crate::plugin_store`]), since the HAL can write nothing on `/var`: the HAL
//!   leaves it a [`Request`] at [`REQUEST`], starts its unit ([`UNIT`]) through PID 1, waits for it,
//!   and reads from the unit's status why it failed ([`refused`], [`why`]).
//! - **The link** `<LINKS>/<id>` ([`link`]) names the root folder of the version that runs, and is on
//!   `/run`: after a boot no plugin starts before the HAL has checked it, and after a restart of the HAL
//!   the link tells which version runs.
//! - **A plugin runs** in the image's template `wrenway-plugin@.service`, on `wrenway-plugin@.socket`.
//!   Starting the service starts both, and stopping the socket stops both.
//!
//! What the HAL knows of it all is [`Now`], and what it tells the core of it [`Now::states`].

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use wrenway_hal::{PluginActivity, PluginOnDisk, PluginRefusal, PluginState, PluginStates, Plugins};
use wrenway_plugin_file::{Needs, PluginId, ROOT, Refusal, Version};

/// The unpacked plugins, on `/var`: `wrenway-plugins.service`'s state directory.
pub const STORE: &str = "/var/lib/wrenway-plugins";
/// What each plugin keeps is in a folder beside the store, of this name and its id: the state directory of
/// `wrenway-plugin@.service`.
pub const DATA: &str = "wrenway-plugin-";
/// Where systemd keeps the state directories of units whose user is dynamic, as the plugins' are, and the
/// core's: nobody but root looks into it.
pub const PRIVATE: &str = "/var/lib/private";
/// The links to the versions that run, in the HAL's runtime directory: `wrenway-plugin@.service` has its
/// root folder there.
pub const LINKS: &str = "/run/wrenway-hal/plugins";
/// The HAL's request to its program.
pub const REQUEST: &str = "/run/wrenway-hal/plugins.json";
/// The unit that runs the program.
pub const UNIT: &str = "wrenway-plugins.service";
/// The slice every plugin runs in, which holds them all to the memory they may use together.
pub const SLICE: &str = "wrenway-plugins.slice";
/// The memory kept from the plugins, in MiB, for Wrenway and the household's connections. Wrenway used 423
/// on a Raspberry Pi with three devices (`docs/development/image.md`); more devices and connections take
/// more.
const KEPT_MIB: u64 = 640;
/// The group every plugin runs in, in the image's `sysusers.d`: the firewall tells a plugin's
/// connections by it ([`crate::render::nftables`]).
pub const GROUP: &str = "wrenway-plugins";

/// Whether the box runs plugins, as the handshake says: not under OpenWrt, which has no systemd to run
/// them, on a home router's own hardware, too small for them (#373).
pub fn run_here() -> bool {
    !crate::platform::openwrt()
}

/// The memory the plugins may use together, in MiB, on a box whose `/proc/meminfo` is `meminfo`. `None` when
/// it doesn't say what there is.
pub fn memory_mib(meminfo: &str) -> Option<u32> {
    let total = meminfo.lines().find_map(|line| line.strip_prefix("MemTotal:"))?;
    let kib: u64 = total.trim().strip_suffix("kB")?.trim().parse().ok()?;
    u32::try_from((kib / 1024).saturating_sub(KEPT_MIB)).ok()
}

/// What the box is, by the names a plugin may ask for: few, and each a family of boxes. `board` is the
/// board's name for itself, from its device tree ([`crate::box_id::BOARD_MODEL`]). A name is added with the
/// first plugin that asks for it.
pub fn hardware(board: Option<&str>) -> Vec<String> {
    let pi = board.is_some_and(|board| board.starts_with("Raspberry Pi"));
    pi.then(|| "raspberry-pi".to_string()).into_iter().collect()
}

/// The unit that runs the plugin `id`.
pub fn service(id: &PluginId) -> String {
    format!("wrenway-plugin@{id}.service")
}

/// The unit that holds its socket.
pub fn socket(id: &PluginId) -> String {
    format!("wrenway-plugin@{id}.socket")
}

/// Where the core reaches the plugin `id`, as `wrenway_varlink::Endpoint` writes it: what its socket's
/// unit listens on.
pub fn endpoint(id: &PluginId) -> String {
    format!("unix:/run/wrenway-plugins/{id}.sock")
}

/// The folder of `version` of the plugin `id` in the store `store`.
pub fn folder(store: &Path, id: &PluginId, version: &Version) -> PathBuf {
    store.join(id.as_str()).join(version.as_str())
}

/// What the link of the plugin `id` names while `version` runs.
pub fn link(id: &PluginId, version: &Version) -> PathBuf {
    folder(Path::new(STORE), id, version).join(ROOT)
}

/// The version the link of the plugin `id` names, when it is one the HAL made.
pub fn linked(id: &PluginId, to: &Path) -> Option<Version> {
    let version = to.parent()?.file_name()?.to_str()?.parse().ok()?;
    (link(id, &version) == to).then_some(version)
}

/// The plugins area, checked.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wanted {
    pub serial: u64,
    pub run: BTreeMap<PluginId, Run>,
    pub erase: BTreeSet<PluginId>,
}

/// The version of a plugin that runs, and the file it is unpacked from while it isn't in the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub version: Version,
    pub file: Option<PathBuf>,
}

impl Wanted {
    /// The area as the core handed it. Refused for an id or a version that isn't one, a plugin named
    /// twice, and a file without an absolute path.
    pub fn of(area: &Plugins) -> Result<Self, String> {
        let mut wanted = Wanted { serial: area.serial, ..Wanted::default() };
        for plugin in &area.run {
            let id: PluginId = plugin.id.parse()?;
            let file = plugin.file.as_ref().map(PathBuf::from);
            if let Some(file) = file.as_ref().filter(|file| !file.has_root()) {
                return Err(format!("{id}'s file {file:?} isn't an absolute path"));
            }
            let run = Run { version: plugin.version.parse()?, file };
            if wanted.run.insert(id, run).is_some() {
                return Err(format!("the plugin {:?} is named twice", plugin.id));
            }
        }
        for id in &area.erase {
            let id: PluginId = id.parse()?;
            if wanted.run.contains_key(&id) || !wanted.erase.insert(id.clone()) {
                return Err(format!("the plugin {:?} is named twice", id.as_str()));
            }
        }
        Ok(wanted)
    }
}

/// What the HAL asks its program, one thing at a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Request {
    /// Unpack `version` of the plugin `id` from the plugin file `file`, then delete its other versions,
    /// except `keep`, the one that runs.
    Unpack { id: PluginId, version: Version, file: PathBuf, keep: Option<Version> },
    /// Check every file of `version` against its signed manifest.
    Check { id: PluginId, version: Version },
    /// Delete every version.
    Erase { id: PluginId },
    /// Write all that the plugin `id` keeps into the empty file `to`, as a tar.
    Save { id: PluginId, to: PathBuf },
    /// Put what [`Request::Save`] wrote into `from` in place of all that the plugin `id` keeps.
    Restore { id: PluginId, from: PathBuf },
}

/// Why the program refuses, as the core is told it.
pub fn reason(refusal: &Refusal) -> PluginRefusal {
    match refusal {
        Refusal::NotSigned => PluginRefusal::NotSigned,
        Refusal::AnotherPlatform => PluginRefusal::WrongPlatform,
        Refusal::NoSpace => PluginRefusal::NoSpace,
        Refusal::Failed(_) => PluginRefusal::Failed,
        Refusal::Unreadable(_)
        | Refusal::AnotherFormat(_)
        | Refusal::Invalid(_)
        | Refusal::AnotherPlugin(_)
        | Refusal::Damaged(_) => PluginRefusal::Damaged,
    }
}

/// The status of the program's unit once it refused: the reason, then what it says of it.
pub fn refused(refusal: &Refusal) -> String {
    let reason = serde_json::to_value(reason(refusal)).expect("a reason always serializes");
    let says = refusal.to_string();
    format!("{}: {}", reason.as_str().unwrap_or_default(), says.lines().next().unwrap_or_default())
}

/// The reason in the status of the program's unit after it failed. One that says none didn't get that
/// far: the box failed at it.
pub fn why(status: &str) -> PluginRefusal {
    let reason = status.split(": ").next().unwrap_or_default();
    serde_json::from_value(reason.into()).unwrap_or(PluginRefusal::Failed)
}

/// What `systemctl show` tells of each plugin's service ([`units`]).
pub const PROPERTIES: &str = "--property=Id,ActiveState,SubState,NRestarts";

/// A plugin's service, as systemd has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Unit {
    pub doing: Doing,
    /// How many times it stopped by itself since the HAL started it.
    pub restarts: u32,
}

/// What a plugin's service does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Doing {
    #[default]
    Stopped,
    Running,
    /// It stopped by itself, and systemd waits to start it again, or does.
    Restarting,
}

/// Each plugin's service in `systemctl show` ([`PROPERTIES`]): one paragraph per unit.
pub fn units(shown: &str) -> BTreeMap<PluginId, Unit> {
    shown.split("\n\n").filter_map(unit).collect()
}

fn unit(paragraph: &str) -> Option<(PluginId, Unit)> {
    let value = |key: &str| paragraph.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='));
    let id = value("Id")?.strip_prefix("wrenway-plugin@")?.strip_suffix(".service")?.parse().ok()?;
    let doing = match value("ActiveState")? {
        "active" | "reloading" => Doing::Running,
        "activating" | "deactivating" => Doing::Restarting,
        _ => Doing::Stopped,
    };
    // systemd counts a restart as it starts it, after the wait.
    let waits = value("SubState").is_some_and(|sub| sub.starts_with("auto-restart"));
    let restarts = value("NRestarts").and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
    Some((id, Unit { doing, restarts: restarts.saturating_add(waits.into()) }))
}

/// How much the room on the plugins' disk changes before the core is told of it alone.
pub const ROOM_STEP: u64 = 4 * 1024 * 1024;

/// What the HAL knows of the plugins now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Now {
    /// The area the HAL works on, or has; none before the first.
    pub wanted: Option<Wanted>,
    /// The versions in the store whose signature stands.
    pub on_disk: BTreeMap<PluginId, Vec<PluginOnDisk>>,
    /// The plugins that kept something.
    pub with_data: BTreeSet<PluginId>,
    /// The versions found to be other than their manifest says, until they are unpacked again.
    pub damaged: BTreeSet<(PluginId, Version)>,
    /// The version each link names.
    pub links: BTreeMap<PluginId, Version>,
    pub units: BTreeMap<PluginId, Unit>,
    /// Those of the area that are to be unpacked, checked and started, until that is done.
    pub on_the_way: BTreeSet<PluginId>,
    /// Those of the area that can't be run.
    pub refused: BTreeMap<PluginId, PluginRefusal>,
    /// Those of the area that are erased.
    pub erased: BTreeSet<PluginId>,
    /// The bytes free on the store's disk.
    pub free_bytes: Option<u64>,
    /// The memory the plugins may use together, in MiB ([`memory_mib`]), and what the box is ([`hardware`]).
    pub memory_mib: Option<u32>,
    pub hardware: Vec<String>,
}

impl Now {
    /// Takes up the area `wanted`. What came of the one before is forgotten, so whatever was refused is
    /// tried again; the same area again changes nothing.
    pub fn take(&mut self, wanted: &Wanted) {
        if self.wanted.as_ref() != Some(wanted) {
            self.wanted = Some(wanted.clone());
            self.refused.clear();
            self.erased.clear();
        }
        self.on_the_way = wanted.run.keys().filter(|id| self.is_to_start(id)).cloned().collect();
    }

    /// Whether the area's version of the plugin `id` doesn't run yet, and there is something to be done
    /// about it: it is in the store or has a file, and wasn't refused.
    fn is_to_start(&self, id: &PluginId) -> bool {
        let Some(run) = self.wanted.as_ref().and_then(|wanted| wanted.run.get(id)) else { return false };
        self.running(id) != Some(&run.version)
            && !self.refused.contains_key(id)
            && (run.file.is_some() || self.has(id, &run.version))
    }

    /// Whether the store has `version` of the plugin `id`, whole as far as is known.
    pub fn has(&self, id: &PluginId, version: &Version) -> bool {
        self.on_disk.get(id).is_some_and(|versions| versions.iter().any(|on| on.version == version.as_str()))
            && !self.damaged.contains(&(id.clone(), version.clone()))
    }

    /// The most memory `version` of the plugin `id` may use, in MiB, as its manifest says.
    pub fn most_mib(&self, id: &PluginId, version: &Version) -> u32 {
        let on_disk = self.on_disk.get(id).into_iter().flatten().find(|on| on.version == version.as_str());
        let needs = on_disk.and_then(|on| serde_json::from_value::<Needs>(on.needs.clone()).ok());
        needs.unwrap_or_default().memory().most_mib
    }

    /// The version of the plugin `id` that runs, or is started again by systemd.
    pub fn running(&self, id: &PluginId) -> Option<&Version> {
        self.links.get(id).filter(|_| self.unit(id).doing != Doing::Stopped)
    }

    /// The plugins that run and that the area doesn't name to run.
    pub fn to_stop(&self) -> Vec<PluginId> {
        let Some(wanted) = &self.wanted else { return vec![] };
        self.links.keys().filter(|id| !wanted.run.contains_key(id)).cloned().collect()
    }

    fn unit(&self, id: &PluginId) -> Unit {
        self.units.get(id).copied().unwrap_or_default()
    }

    /// Every plugin the HAL has or was handed.
    pub fn ids(&self) -> BTreeSet<PluginId> {
        let wanted = self.wanted.iter().flat_map(|wanted| wanted.run.keys().chain(&wanted.erase));
        self.on_disk.keys().chain(&self.with_data).chain(self.links.keys()).chain(wanted).cloned().collect()
    }

    /// What the core is told, after `before`: room that changed by less than [`ROOM_STEP`] is no news.
    pub fn states(&self, before: Option<&PluginStates>) -> PluginStates {
        let told = before.and_then(|before| before.free_bytes);
        let free_bytes = match (told, self.free_bytes) {
            (Some(told), Some(now)) if told.abs_diff(now) < ROOM_STEP => Some(told),
            (_, now) => now,
        };
        PluginStates {
            serial: self.wanted.as_ref().map(|wanted| wanted.serial),
            plugins: self.ids().iter().map(|id| self.state(id)).collect(),
            free_bytes,
            memory_mib: self.memory_mib,
            hardware: self.hardware.clone(),
        }
    }

    fn state(&self, id: &PluginId) -> PluginState {
        let running = self.running(id);
        let reason = self.refused.get(id).copied();
        let wanted = self.wanted.as_ref().is_none_or(|wanted| wanted.run.contains_key(id));
        let state = match self.unit(id).doing {
            _ if self.erased.contains(id) => PluginActivity::Erased,
            _ if reason.is_some() => PluginActivity::Refused,
            _ if self.on_the_way.contains(id) => PluginActivity::Unpacking,
            _ if running.is_none() => PluginActivity::Stopped,
            // One that the HAL stops isn't started again.
            Doing::Restarting if wanted => PluginActivity::Restarting,
            _ => PluginActivity::Running,
        };
        let whole = |on: &&PluginOnDisk| on.version.parse().is_ok_and(|version| self.has(id, &version));
        PluginState {
            id: id.to_string(),
            on_disk: self.on_disk.get(id).into_iter().flatten().filter(whole).cloned().collect(),
            running: running.map(Version::to_string),
            state,
            reason,
            endpoint: running.map(|_| endpoint(id)),
            restarts: running.map_or(0, |_| self.unit(id).restarts),
        }
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::PluginRun;

    use super::*;

    fn id(id: &str) -> PluginId {
        id.parse().unwrap()
    }

    fn version(version: &str) -> Version {
        version.parse().unwrap()
    }

    fn run(id: &str, version: &str, file: Option<&str>) -> PluginRun {
        PluginRun { id: id.into(), version: version.into(), file: file.map(Into::into) }
    }

    fn area(serial: u64, run: &[PluginRun], erase: &[&str]) -> Plugins {
        Plugins { serial, run: run.into(), erase: erase.iter().map(|id| id.to_string()).collect() }
    }

    fn on_disk(version: &str) -> PluginOnDisk {
        PluginOnDisk {
            version: version.into(),
            interface: 1,
            name: "Example".into(),
            summary: "Says hello.".into(),
            needs: serde_json::Value::Null,
            settings: vec![],
        }
    }

    /// The HAL with `example` running at 1.0.0, the area with `serial` handed, and nothing on the way.
    fn running(serial: u64) -> Now {
        let mut now = Now {
            on_disk: [(id("example"), vec![on_disk("1.0.0")])].into(),
            links: [(id("example"), version("1.0.0"))].into(),
            units: [(id("example"), Unit { doing: Doing::Running, restarts: 0 })].into(),
            free_bytes: Some(1 << 30),
            ..Now::default()
        };
        now.take(&Wanted::of(&area(serial, &[run("example", "1.0.0", None)], &[])).unwrap());
        now
    }

    /// The state of `example`, and which version runs.
    fn example(now: &Now) -> (PluginActivity, Option<String>) {
        let state = now.states(None).plugins.into_iter().find(|p| p.id == "example").unwrap();
        (state.state, state.running)
    }

    #[test]
    fn an_area_is_refused_whole_for_what_isnt_an_id_or_a_version_and_for_a_plugin_named_twice() {
        let refused = |area: Plugins| Wanted::of(&area).unwrap_err();
        for bad in ["", "../etc", "Example", "a/b", "example\n", "-x", "a.b"] {
            assert!(refused(area(1, &[run(bad, "1.0.0", None)], &[])).contains("no plugin id"), "{bad:?}");
            assert!(refused(area(1, &[], &[bad])).contains("no plugin id"), "{bad:?}");
        }
        for bad in ["", "1.0", "..", "1.0.0/../..", "latest"] {
            assert!(refused(area(1, &[run("example", bad, None)], &[])).contains("no version"), "{bad:?}");
        }
        let one = || run("example", "1.0.0", None);
        assert!(refused(area(1, &[one(), one()], &[])).contains("named twice"));
        assert!(refused(area(1, &[one()], &["example"])).contains("named twice"));
        assert!(refused(area(1, &[], &["example", "example"])).contains("named twice"));
        assert!(refused(area(1, &[run("example", "1.0.0", Some("a.file"))], &[])).contains("absolute"));
        assert!(Wanted::of(&area(1, &[one()], &["other"])).is_ok());
    }

    #[test]
    fn a_link_names_its_version_and_one_the_hal_didnt_make_none() {
        assert_eq!(link(&id("example"), &version("1.0.0-rc.1")).parent().unwrap().file_name().unwrap(), "1.0.0-rc.1");
        assert_eq!(linked(&id("example"), &link(&id("example"), &version("1.0.0"))), Some(version("1.0.0")));
        assert_eq!(linked(&id("other"), &link(&id("example"), &version("1.0.0"))), None);
        assert_eq!(linked(&id("example"), Path::new("/var/lib/elsewhere/1.0.0/root")), None);
        assert_eq!(linked(&id("example"), Path::new("/")), None);
    }

    #[test]
    fn the_reason_the_program_gives_as_its_status_is_the_one_the_core_is_told() {
        for (refusal, reason) in [
            (Refusal::NotSigned, PluginRefusal::NotSigned),
            (Refusal::AnotherPlatform, PluginRefusal::WrongPlatform),
            (Refusal::NoSpace, PluginRefusal::NoSpace),
            (Refusal::Damaged("a file: it has\nanother: SHA-256".into()), PluginRefusal::Damaged),
            (Refusal::AnotherPlugin("other 1.0.0".into()), PluginRefusal::Damaged),
            (Refusal::Failed("I/O error".into()), PluginRefusal::Failed),
        ] {
            let status = refused(&refusal);
            assert_eq!(why(&status), reason, "{status}");
            assert_eq!(status.lines().count(), 1, "{status}");
        }
        assert_eq!(why(""), PluginRefusal::Failed, "it was killed before it said anything");
    }

    #[test]
    fn the_plugins_have_the_memory_that_is_left_once_the_routers_own_is_kept() {
        let memory = |kib: u64| memory_mib(&format!("MemTotal:       {kib} kB\nMemFree:          500 kB\n"));
        assert_eq!(memory(8 * 1024 * 1024), Some(8192 - 640));
        assert_eq!(memory(512 * 1024), Some(0), "none on a box too small");
        assert_eq!(memory_mib(""), None);
    }

    #[test]
    fn a_box_is_named_by_its_board() {
        assert_eq!(hardware(Some("Raspberry Pi 5 Model B Rev 1.0\0")), ["raspberry-pi"]);
        assert!(hardware(Some("Another board")).is_empty());
        assert!(hardware(None).is_empty());
    }

    #[test]
    fn a_plugin_may_use_the_memory_its_manifest_says_and_256_mib_when_it_says_none() {
        let mut now = running(1);
        assert_eq!(now.most_mib(&id("example"), &version("1.0.0")), 256);
        let needs = serde_json::json!({ "memory": { "usual_mib": 20, "most_mib": 80 } });
        now.on_disk.insert(id("example"), vec![PluginOnDisk { needs, ..on_disk("1.0.0") }]);
        assert_eq!(now.most_mib(&id("example"), &version("1.0.0")), 80);
    }

    #[test]
    fn units_read_as_what_each_plugin_does_and_how_often_it_stopped_by_itself() {
        let shown = "NRestarts=0\nId=wrenway-plugin@never.service\nActiveState=inactive\nSubState=dead\n\n\
                     NRestarts=2\nId=wrenway-plugin@example.service\nActiveState=active\nSubState=running\n\n\
                     NRestarts=2\nId=wrenway-plugin@broken.service\nActiveState=activating\nSubState=auto-restart\n\n\
                     NRestarts=0\nId=another.service\nActiveState=active\nSubState=running\n";

        let expected = |doing, restarts| Unit { doing, restarts };
        assert_eq!(
            units(shown),
            BTreeMap::from([
                (id("never"), expected(Doing::Stopped, 0)),
                (id("example"), expected(Doing::Running, 2)),
                (id("broken"), expected(Doing::Restarting, 3)),
            ])
        );
        assert_eq!(units(""), BTreeMap::new());
    }

    #[test]
    fn a_plugin_that_runs_at_its_version_is_left_alone_and_told_as_running() {
        let now = running(7);

        assert!(now.on_the_way.is_empty() && now.to_stop().is_empty(), "as after a restart of the HAL");
        let states = now.states(None);
        assert_eq!((states.serial, states.free_bytes), (Some(7), Some(1 << 30)));
        let [state] = &states.plugins[..] else { panic!("{states:?}") };
        assert_eq!(state.state, PluginActivity::Running);
        assert_eq!(state.endpoint.as_deref(), Some("unix:/run/wrenway-plugins/example.sock"));
        assert_eq!(state.on_disk, [on_disk("1.0.0")]);
    }

    #[test]
    fn the_version_before_runs_on_while_a_new_one_is_on_its_way_and_after_it_was_refused() {
        let mut now = running(1);
        let update = |serial| Wanted::of(&area(serial, &[run("example", "1.1.0", Some("/a"))], &[])).unwrap();

        now.take(&update(2));
        assert_eq!(example(&now), (PluginActivity::Unpacking, Some("1.0.0".into())));

        now.refused.insert(id("example"), PluginRefusal::Damaged);
        now.take(&update(2));
        assert!(now.on_the_way.is_empty(), "the same area doesn't try it again");
        assert_eq!(example(&now), (PluginActivity::Refused, Some("1.0.0".into())));

        now.take(&update(3));
        assert_eq!(example(&now), (PluginActivity::Unpacking, Some("1.0.0".into())), "another number does");
    }

    #[test]
    fn a_version_neither_in_the_store_nor_with_a_file_is_told_as_stopped() {
        let mut now = Now::default();
        now.take(&Wanted::of(&area(1, &[run("example", "1.0.0", None)], &[])).unwrap());
        assert_eq!(example(&now), (PluginActivity::Stopped, None));

        // One found damaged is as good as gone.
        let mut now = running(1);
        now.links.clear();
        now.damaged.insert((id("example"), version("1.0.0")));
        now.take(&now.wanted.clone().unwrap());
        assert_eq!(example(&now), (PluginActivity::Stopped, None));
        assert_eq!(now.states(None).plugins[0].on_disk, []);
    }

    #[test]
    fn a_plugin_no_longer_named_is_stopped_and_one_erased_is_told_so_for_as_long_as_it_is_asked() {
        let mut now = running(1);
        now.take(&Wanted::of(&area(2, &[], &[])).unwrap());
        assert_eq!(now.to_stop(), [id("example")]);
        now.links.clear();
        assert_eq!(example(&now), (PluginActivity::Stopped, None));

        now.take(&Wanted::of(&area(3, &[], &["example"])).unwrap());
        assert_eq!(example(&now), (PluginActivity::Stopped, None), "not yet");
        now.on_disk.clear();
        now.erased.insert(id("example"));
        assert_eq!(example(&now), (PluginActivity::Erased, None));

        now.take(&Wanted::of(&area(4, &[], &[])).unwrap());
        assert_eq!(now.states(None).plugins, []);

        now.with_data.insert(id("example"));
        assert_eq!(example(&now), (PluginActivity::Stopped, None), "what it kept is there without its files");
    }

    #[test]
    fn one_that_stopped_by_itself_is_told_as_restarting_at_its_version() {
        let mut now = running(1);
        now.units.insert(id("example"), Unit { doing: Doing::Restarting, restarts: 3 });

        assert_eq!(example(&now), (PluginActivity::Restarting, Some("1.0.0".into())));
        assert_eq!(now.states(None).plugins[0].restarts, 3);

        // systemd gave it up, or someone stopped it: the HAL starts it again.
        now.units.insert(id("example"), Unit::default());
        now.take(&now.wanted.clone().unwrap());
        assert_eq!(now.on_the_way, [id("example")].into());
    }

    #[test]
    fn a_little_more_or_less_room_is_no_news() {
        let mut now = running(1);
        let told = now.states(None);

        now.free_bytes = Some((1 << 30) - ROOM_STEP + 1);
        assert_eq!(now.states(Some(&told)), told);
        now.free_bytes = Some((1 << 30) - ROOM_STEP);
        assert_eq!(now.states(Some(&told)).free_bytes, Some((1 << 30) - ROOM_STEP));
    }
}
