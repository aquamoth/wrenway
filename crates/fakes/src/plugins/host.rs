//! The HAL's side of the plugins area, in memory but for the files it unpacks.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use tokio::sync::oneshot;
use wrenway_hal::{PluginActivity, PluginOnDisk, PluginRefusal, PluginState, PluginStates, Plugins};
use wrenway_plugin::{Info, Plugin};
use wrenway_plugin_family_filter_hagezi::FamilyFilter;
use wrenway_plugin_file::{Manifest, PROGRAM, PluginId, ROOT, Refusal, Version, open, settings::to_json};
use wrenway_upgrade_file::Trust;
use wrenway_varlink::Endpoint;

use super::{
    Program,
    program::{FilterElsewhere, Running},
};

/// How much is free on the plugins' disk until a test says otherwise: 1 GiB.
pub const FREE: u64 = 1 << 30;

/// The memory the plugins may use together until a test says otherwise, in MiB: more than any test needs.
pub const MEMORY_MIB: u32 = 4096;

/// How long a plugin that stopped is left before it is started again: twice as long each time, up to the
/// second.
const AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(60));

/// Who hears of the plugins each time something changed.
type Tell = Box<dyn Fn(PluginStates) + Send>;

/// The plugins of one box, as its HAL keeps them. As the HAL does, it takes an area at once and does the
/// work beside, in a thread of its own; what comes of it goes to whom [`Host::new`] is told to tell.
pub struct Host {
    orders: Mutex<Sender<Order>>,
    told: Arc<Mutex<PluginStates>>,
}

enum Order {
    Apply(Plugins),
    Behave(PluginId, Option<Program>),
    Refuse(PluginId, Option<PluginRefusal>),
    FailToStart(PluginId, bool),
    Free(u64),
    Memory(u32),
    Hardware(Vec<String>),
    Boot,
    Erase,
    Save(PluginId, PathBuf, Sender<std::io::Result<()>>),
    Restore(PluginId, PathBuf, Sender<std::io::Result<()>>),
}

impl Host {
    /// A box without plugins, which unpacks into `folder` what `trust` signed, and tells `tell`.
    pub fn new(folder: PathBuf, trust: Trust, tell: impl Fn(PluginStates) + Send + 'static) -> Host {
        let (orders, taken) = channel();
        let told = PluginStates { free_bytes: Some(FREE), memory_mib: Some(MEMORY_MIB), ..PluginStates::default() };
        let told = Arc::new(Mutex::new(told));
        let work = Work {
            folder,
            trust,
            tell: Box::new(tell),
            told: told.clone(),
            area: None,
            free: FREE,
            memory_mib: MEMORY_MIB,
            hardware: vec![],
            plugins: BTreeMap::new(),
            behaves: BTreeMap::new(),
            refuses: BTreeMap::new(),
            fails_to_start: BTreeSet::new(),
            starts: BTreeMap::new(),
        };
        let thread = thread::Builder::new().name("plugins".into());
        thread.spawn(move || work.run(&taken)).expect("a thread");
        Host { orders: Mutex::new(orders), told }
    }

    /// The plugins, as last told.
    pub fn states(&self) -> PluginStates {
        self.told.lock().expect("the states' lock").clone()
    }

    /// The core hands over the plugins area. Refused whole, as the HAL does, for an id or a version that
    /// isn't one, and for a plugin that is named twice.
    pub fn apply(&self, area: Plugins) -> Result<(), String> {
        let mut named = BTreeSet::new();
        for id in area.run.iter().map(|run| &run.id).chain(&area.erase) {
            id.parse::<PluginId>()?;
            if !named.insert(id) {
                return Err(format!("the plugin {id} is named twice"));
            }
        }
        area.run.iter().try_for_each(|run| run.version.parse::<Version>().map(drop))?;
        self.order(Order::Apply(area));
        Ok(())
    }

    /// Plugin `id` behaves as `program` from now on, whichever version runs; `None` is as each version's
    /// own file says. It is started again to do so.
    pub fn behaves(&self, id: &PluginId, program: Option<Program>) {
        self.order(Order::Behave(id.clone(), program));
    }

    /// The next versions of plugin `id` that the box is to unpack are refused for `why`; `None` takes them
    /// again.
    pub fn refuses(&self, id: &PluginId, why: Option<PluginRefusal>) {
        self.order(Order::Refuse(id.clone(), why));
    }

    /// The box fails at each new version of plugin `id` once it has unpacked it and stopped the one that
    /// ran; or does so no more.
    pub fn fails_to_start(&self, id: &PluginId, fails: bool) {
        self.order(Order::FailToStart(id.clone(), fails));
    }

    /// `bytes` are free on the plugins' disk.
    pub fn has_free(&self, bytes: u64) {
        self.order(Order::Free(bytes));
    }

    /// The plugins may use `mib` MiB of memory together.
    pub fn has_memory(&self, mib: u32) {
        self.order(Order::Memory(mib));
    }

    /// The box is `hardware`, by the names a plugin asks for: at first it is nothing in particular.
    pub fn is_hardware(&self, hardware: &[&str]) {
        self.order(Order::Hardware(hardware.iter().map(|kind| kind.to_string()).collect()));
    }

    /// The box restarted: nothing runs until the core hands over the area, and what is on the disk stays.
    pub fn boots(&self) {
        self.order(Order::Boot);
    }

    /// A factory reset, or another disk: nothing of any plugin is left.
    pub fn is_erased(&self) {
        self.order(Order::Erase);
    }

    /// Writes what plugin `id` keeps into `file`, or leaves it empty: of the example, how many times it
    /// started.
    pub fn save_data(&self, id: &str, file: &Path) -> Result<(), String> {
        self.answered(|answer| Ok(Order::Save(id.parse()?, file.to_owned(), answer)))
    }

    /// Stops plugin `id` and gives it what [`Host::save_data`] wrote into `file`.
    pub fn restore_data(&self, id: &str, file: &Path) -> Result<(), String> {
        self.answered(|answer| Ok(Order::Restore(id.parse()?, file.to_owned(), answer)))
    }

    fn answered(&self, order: impl FnOnce(Sender<std::io::Result<()>>) -> Result<Order, String>) -> Result<(), String> {
        let (answer, answered) = channel();
        self.order(order(answer)?);
        answered.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())
    }

    fn order(&self, order: Order) {
        // The thread is there for as long as this is.
        let _ = self.orders.lock().expect("the orders' lock").send(order);
    }
}

struct Work {
    folder: PathBuf,
    trust: Trust,
    tell: Tell,
    told: Arc<Mutex<PluginStates>>,
    /// The area it was last handed, since it booted.
    area: Option<Plugins>,
    free: u64,
    memory_mib: u32,
    hardware: Vec<String>,
    plugins: BTreeMap<PluginId, Kept>,
    behaves: BTreeMap<PluginId, Program>,
    refuses: BTreeMap<PluginId, PluginRefusal>,
    fails_to_start: BTreeSet<PluginId>,
    /// How many times each has started since its data was erased: the example's data.
    starts: BTreeMap<PluginId, u32>,
}

/// One plugin on the box.
#[derive(Default)]
struct Kept {
    on_disk: BTreeMap<String, Manifest>,
    runs: Option<Runs>,
    state: Option<PluginActivity>,
    reason: Option<PluginRefusal>,
}

/// The version that runs, or is being started again.
struct Runs {
    version: Version,
    restarts: u32,
    /// Its socket, and what ends it, while it runs.
    served: Option<(Endpoint, oneshot::Sender<()>)>,
    /// When it is started again, once it stopped.
    again: Option<Instant>,
}

impl Work {
    fn run(mut self, orders: &Receiver<Order>) {
        self.say();
        loop {
            let again = self.plugins.values().filter_map(|p| p.runs.as_ref()?.again).min();
            let wait = again.map_or(Duration::MAX, |at| at.saturating_duration_since(Instant::now()));
            match orders.recv_timeout(wait.min(Duration::from_secs(3600))) {
                Ok(order) => self.take(order),
                Err(RecvTimeoutError::Timeout) => {}
                // Every plugin stops with its sender.
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let now = Instant::now();
            let due = |p: &Kept| p.runs.as_ref().and_then(|runs| runs.again).is_some_and(|at| at <= now);
            let due: Vec<PluginId> = self.plugins.iter().filter(|(_, p)| due(p)).map(|(id, _)| id.clone()).collect();
            due.iter().for_each(|id| self.start(id));
            self.say();
        }
    }

    fn take(&mut self, order: Order) {
        match order {
            Order::Apply(area) => self.apply(area),
            Order::Behave(id, program) => {
                match program {
                    Some(program) => self.behaves.insert(id.clone(), program),
                    None => self.behaves.remove(&id),
                };
                if let Some(version) = self.plugins.get(&id).and_then(|p| Some(p.runs.as_ref()?.version.clone())) {
                    self.runs(&id, version);
                }
            }
            Order::Refuse(id, Some(why)) => drop(self.refuses.insert(id, why)),
            Order::Refuse(id, None) => drop(self.refuses.remove(&id)),
            Order::FailToStart(id, true) => drop(self.fails_to_start.insert(id)),
            Order::FailToStart(id, false) => drop(self.fails_to_start.remove(&id)),
            Order::Free(bytes) => self.free = bytes,
            Order::Memory(mib) => self.memory_mib = mib,
            Order::Hardware(hardware) => self.hardware = hardware,
            Order::Boot => {
                self.area = None;
                for plugin in self.plugins.values_mut() {
                    (plugin.runs, plugin.state, plugin.reason) = (None, None, None);
                }
            }
            Order::Erase => {
                self.area = None;
                self.starts.clear();
                std::mem::take(&mut self.plugins).keys().for_each(|id| drop(fs::remove_dir_all(self.at(id))));
            }
            Order::Save(id, file, answer) => {
                let data = self.starts.get(&id).map(u32::to_string).unwrap_or_default();
                let _ = answer.send(fs::write(file, data));
            }
            Order::Restore(id, file, answer) => {
                if let Some(plugin) = self.plugins.get_mut(&id) {
                    plugin.runs = None;
                }
                let read = fs::read_to_string(file);
                match read.as_ref().ok().and_then(|data| data.parse().ok()) {
                    Some(starts) => drop(self.starts.insert(id, starts)),
                    None => drop(self.starts.remove(&id)),
                }
                let _ = answer.send(read.map(drop));
            }
        }
    }

    /// Tells how the plugins are, when that is news.
    fn say(&self) {
        let states = self.states();
        let news = {
            let mut told = self.told.lock().expect("the states' lock");
            let news = *told != states;
            *told = states.clone();
            news
        };
        if news {
            (self.tell)(states);
        }
    }

    fn states(&self) -> PluginStates {
        let state = |(id, plugin): (&PluginId, &Kept)| PluginState {
            id: id.to_string(),
            on_disk: plugin.on_disk.values().map(on_disk).collect(),
            running: plugin.runs.as_ref().map(|runs| runs.version.to_string()),
            state: plugin.state.unwrap_or(match &plugin.runs {
                None => PluginActivity::Stopped,
                Some(Runs { served: Some(_), .. }) => PluginActivity::Running,
                Some(_) => PluginActivity::Restarting,
            }),
            reason: plugin.reason,
            endpoint: plugin.runs.as_ref().and_then(|runs| Some(runs.served.as_ref()?.0.to_string())),
            restarts: plugin.runs.as_ref().map_or(0, |runs| runs.restarts),
        };
        PluginStates {
            serial: self.area.as_ref().map(|area| area.serial),
            plugins: self.plugins.iter().map(state).collect(),
            free_bytes: Some(self.free),
            memory_mib: Some(self.memory_mib),
            hardware: self.hardware.clone(),
        }
    }

    fn apply(&mut self, area: Plugins) {
        if self.area.as_ref() == Some(&area) {
            return;
        }
        self.area = Some(area.clone());
        let wanted: BTreeSet<&str> = area.run.iter().map(|run| run.id.as_str()).collect();
        for (id, plugin) in &mut self.plugins {
            (plugin.state, plugin.reason) = (None, None);
            if !wanted.contains(id.as_str()) {
                plugin.runs = None;
            }
        }
        // An erased plugin is told of for as long as it is asked, and of the rest what is on the disk.
        self.plugins.retain(|_, plugin| !plugin.on_disk.is_empty() || plugin.runs.is_some());
        for id in &area.erase {
            let Ok(id) = id.parse::<PluginId>() else { continue };
            let _ = fs::remove_dir_all(self.at(&id));
            self.starts.remove(&id);
            self.plugins.insert(id, Kept { state: Some(PluginActivity::Erased), ..Kept::default() });
        }
        for run in &area.run {
            let (Ok(id), Ok(version)) = (run.id.parse::<PluginId>(), run.version.parse::<Version>()) else { continue };
            let there = |work: &Work| work.plugins.get(&id).is_some_and(|p| p.on_disk.contains_key(version.as_str()));
            if !there(self) {
                if let Some(file) = &run.file {
                    self.plugins.entry(id.clone()).or_default().state = Some(PluginActivity::Unpacking);
                    self.say();
                    let unpacked = self.unpack(&id, &version, Path::new(file));
                    let plugin = self.plugins.entry(id.clone()).or_default();
                    plugin.state = None;
                    match unpacked {
                        Ok(manifest) => drop(plugin.on_disk.insert(version.to_string(), manifest)),
                        Err(why) => {
                            (plugin.state, plugin.reason) = (Some(PluginActivity::Refused), Some(why));
                            // The version before runs on.
                            continue;
                        }
                    }
                } else {
                    let plugin = self.plugins.entry(id.clone()).or_default();
                    plugin.runs = None;
                    continue;
                }
            }
            let runs = self.plugins.get(&id).and_then(|p| p.runs.as_ref()).is_some_and(|r| r.version == version);
            // It doesn't fail at one it ran before.
            let fails = self.fails_to_start.contains(&id) && run.file.is_some();
            match self.plugins.get_mut(&id) {
                Some(plugin) if fails => {
                    plugin.runs = None;
                    (plugin.state, plugin.reason) = (Some(PluginActivity::Refused), Some(PluginRefusal::Failed));
                }
                _ if !runs => self.runs(&id, version.clone()),
                _ => {}
            }
        }
    }

    /// Checks and unpacks `file`, as the HAL's own program does, and deletes the plugin's other versions but
    /// the one that runs.
    fn unpack(&mut self, id: &PluginId, version: &Version, file: &Path) -> Result<Manifest, PluginRefusal> {
        if let Some(why) = self.refuses.get(id) {
            return Err(*why);
        }
        let failed = |e: std::io::Error| Refusal::Failed(e.to_string());
        let unpack = || {
            let opened = open(fs::File::open(file).map_err(failed)?, id, version, &self.trust)?;
            if opened.manifest().unpacked() > self.free {
                return Err(Refusal::NoSpace);
            }
            fs::create_dir_all(self.at(id)).map_err(failed)?;
            let to = self.at(id).join(version.as_str());
            let _ = fs::remove_dir_all(&to);
            opened.unpack_into(&to)
        };
        let manifest = unpack().map_err(|why| {
            println!("the file of plugin {id} {version} is refused: it {why}");
            match why {
                Refusal::NotSigned => PluginRefusal::NotSigned,
                Refusal::AnotherPlatform => PluginRefusal::WrongPlatform,
                Refusal::NoSpace => PluginRefusal::NoSpace,
                Refusal::Failed(_) => PluginRefusal::Failed,
                _ => PluginRefusal::Damaged,
            }
        })?;
        let at = self.at(id);
        let plugin = self.plugins.entry(id.clone()).or_default();
        let running = plugin.runs.as_ref().map(|runs| runs.version.to_string());
        plugin.on_disk.retain(|there, _| {
            let stays = Some(there) == running.as_ref();
            if !stays {
                let _ = fs::remove_dir_all(at.join(there));
            }
            stays
        });
        Ok(manifest)
    }

    /// Runs `version` of plugin `id`, whatever ran before.
    fn runs(&mut self, id: &PluginId, version: Version) {
        if let Some(plugin) = self.plugins.get_mut(id) {
            plugin.runs = Some(Runs { version, restarts: 0, served: None, again: None });
            self.start(id);
        }
    }

    /// Starts the version of plugin `id` that is to run, for the first time or again.
    fn start(&mut self, id: &PluginId) {
        let folder = self.at(id);
        let behaves = self.behaves.get(id).copied();
        let Some(plugin) = self.plugins.get_mut(id) else { return };
        let Some(runs) = &mut plugin.runs else { return };
        let its_own = || {
            let program = folder.join(runs.version.as_str()).join(ROOT).join(PROGRAM);
            fs::read_to_string(program).ok().and_then(|text| text.parse().ok()).unwrap_or(Program::Stops)
        };
        let program = behaves.unwrap_or_else(its_own);
        let starts = self.starts.entry(id.clone()).or_default();
        *starts += 1;
        let starts = *starts;
        runs.again = None;
        let served = (program != Program::Stops).then(|| {
            // The family filter needs nothing of a box, so it runs itself.
            if id.as_str() == wrenway_plugin_family_filter_hagezi::ID {
                let filter = FamilyFilter::new(runs.version.as_str());
                match program {
                    Program::Works => return serve(Arc::new(filter)),
                    Program::Elsewhere => return serve(Arc::new(FilterElsewhere(filter))),
                    _ => {}
                }
            }
            let info = Info { id: id.to_string(), version: runs.version.to_string() };
            serve(Arc::new(Running { info, program, starts, configuration: Mutex::default() }))
        });
        match served {
            Some(Ok(served)) => runs.served = Some(served),
            stopped => {
                if let Some(Err(e)) = stopped {
                    println!("plugin {id} can't be served: {e}");
                }
                runs.again = Some(Instant::now() + (AGAIN.0 * 2u32.saturating_pow(runs.restarts.min(8))).min(AGAIN.1));
                runs.restarts += 1;
            }
        }
    }

    fn at(&self, id: &PluginId) -> PathBuf {
        self.folder.join(id.as_str())
    }
}

/// Serves `plugin` in a thread of its own, on a free port of the loopback, until its sender is dropped.
fn serve(plugin: Arc<dyn Plugin>) -> Result<(Endpoint, oneshot::Sender<()>), String> {
    let (stop, stopped) = oneshot::channel();
    let (say, listens) = channel();
    let serve = move || {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        let runtime = runtime.expect("a Tokio runtime");
        runtime.block_on(async {
            let listener = match Endpoint::loopback(0).bind().await {
                Ok(listener) => listener,
                Err(e) => return drop(say.send(Err(e.to_string()))),
            };
            let _ = say.send(Ok(listener.endpoint().clone()));
            // Not as what it serves until: that waits for the call in progress, which one that hangs
            // never ends.
            tokio::select! {
                _ = wrenway_plugin::serve(plugin, listener, std::future::pending()) => {}
                _ = stopped => {}
            }
        });
    };
    thread::Builder::new().name("plugin".into()).spawn(serve).map_err(|e| e.to_string())?;
    let endpoint = listens.recv().map_err(|e| e.to_string())??;
    Ok((endpoint, stop))
}

fn on_disk(manifest: &Manifest) -> PluginOnDisk {
    PluginOnDisk {
        version: manifest.version.to_string(),
        interface: manifest.interface,
        name: manifest.name.clone(),
        summary: manifest.summary.clone(),
        needs: serde_json::to_value(&manifest.needs).expect("needs always serialize"),
        settings: to_json(&manifest.settings),
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::PluginRun;
    use wrenway_plugin::Client;

    use super::{super::*, *};

    fn id() -> PluginId {
        "example".parse().unwrap()
    }

    fn until(host: &Host, what: &str, is: impl Fn(&PluginStates) -> bool) -> PluginStates {
        for _ in 0..1000 {
            let states = host.states();
            if is(&states) {
                return states;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the host never told {what}: {:?}", host.states());
    }

    fn run(published: &Published, version: &str, serial: u64) -> Plugins {
        let file =
            wrenway_plugin_file::file_name(&id(), &version.parse().unwrap(), wrenway_plugin_file::Platform::here());
        let file = Some(published.folder().join(file).display().to_string());
        Plugins { serial, run: vec![PluginRun { id: "example".into(), version: version.into(), file }], erase: vec![] }
    }

    #[test]
    fn it_runs_a_published_version_and_erases_it() {
        let folder = tempfile::tempdir().unwrap();
        let published = Published::in_folder(&folder.path().join("published")).unwrap();
        let host = Host::new(folder.path().join("box"), published.trust(), |_| {});

        host.apply(run(&published, "1.0.0", 1)).unwrap();
        let states = until(&host, "that it runs", |s| s.plugins.iter().any(|p| p.state == PluginActivity::Running));
        assert_eq!(states.serial, Some(1));
        let endpoint = states.plugins[0].endpoint.as_ref().unwrap().parse().unwrap();
        let client = Client::new(endpoint, Info { id: "example".into(), version: "1.0.0".into() }, Default::default());
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let said = runtime.block_on(client.status()).unwrap();
        assert!(said.text.unwrap().ends_with("Started once."));

        host.apply(Plugins { serial: 2, run: vec![], erase: vec!["example".into()] }).unwrap();
        let states = until(&host, "that it is erased", |s| s.serial == Some(2));
        assert_eq!(states.plugins[0].state, PluginActivity::Erased);
        assert!(!folder.path().join("box").join("example").exists());
        host.apply(Plugins { serial: 3, run: vec![], erase: vec![] }).unwrap();
        until(&host, "nothing more of it", |s| s.serial == Some(3) && s.plugins.is_empty());

        let twice = Plugins { serial: 4, run: run(&published, "1.0.0", 4).run, erase: vec!["example".into()] };
        assert!(host.apply(twice).is_err());
    }

    #[test]
    fn a_version_that_stops_is_started_again_and_a_damaged_file_is_refused_while_the_one_before_runs() {
        let folder = tempfile::tempdir().unwrap();
        let published = Published::in_folder(&folder.path().join("published")).unwrap();
        published.damages("1.1.0").unwrap();
        let host = Host::new(folder.path().join("box"), published.trust(), |_| {});
        host.apply(run(&published, "1.0.0", 1)).unwrap();
        until(&host, "that it runs", |s| s.plugins.iter().any(|p| p.state == PluginActivity::Running));

        host.apply(run(&published, "1.1.0", 2)).unwrap();
        let states = until(&host, "that it is refused", |s| {
            s.serial == Some(2) && s.plugins[0].state == PluginActivity::Refused
        });
        assert!(states.plugins[0].reason.is_some());
        assert_eq!(states.plugins[0].running.as_deref(), Some("1.0.0"));

        host.apply(run(&published, "1.2.0", 3)).unwrap();
        let states = until(&host, "that it stops", |s| s.plugins.iter().any(|p| p.restarts > 1));
        assert_eq!(states.plugins[0].state, PluginActivity::Restarting);
        assert_eq!(states.plugins[0].on_disk.len(), 2, "the version before is still there");
    }
}
