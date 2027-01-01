//! The plugins area ([`crate::plugins`]): a task of its own ([`DebianHal::keep_plugins`]), which the
//! call that hands the area only wakes. It never takes the areas' lock, so a plugin that takes its time
//! to unpack or to stop holds up neither the core, the drift loop nor another area.
//!
//! What is wanted is the area, what is there is the store and the links, and what runs is systemd's to
//! say: it brings the one to the other in a fixed order ([`DebianHal::converge_plugins`]), and starts
//! again from them after any failure or restart. Meanwhile it looks at the plugins that run every
//! [`LOOK_EVERY`], and tells the core whatever changed.

use std::{
    io,
    path::{Path, PathBuf},
    sync::{MutexGuard, PoisonError},
    time::Duration,
};

use wrenway_hal::{HalError, PluginRefusal};
use wrenway_plugin_file::{PluginId, Trust, Version};

use super::DebianHal;
use crate::{
    box_id::BOARD_MODEL,
    interfaces::SYSFS,
    plugin_store,
    plugins::{
        self, LINKS, Now, PRIVATE, REQUEST, Request, Run, SLICE, STORE, UNIT, Wanted, link, linked, service, socket,
    },
    tools,
};

/// How often the HAL looks at what the plugins do, and at the room on their disk.
const LOOK_EVERY: Duration = Duration::from_secs(2);

/// How soon the HAL goes over the area again, for what failed at the box, or was stopped behind its back.
const AGAIN_AFTER: Duration = Duration::from_secs(30);

/// Where the store and what the plugins keep are, there before the first plugin makes either.
const DISK: &str = "/var/lib";

impl DebianHal {
    /// Keeps the plugins as the core last handed them, for as long as the HAL runs. It changes nothing
    /// before the core hands the area: the plugins that run, run on over a restart of the HAL.
    pub async fn keep_plugins(&self) {
        if !std::fs::read_to_string("/sys/fs/cgroup/cgroup.controllers").is_ok_and(|all| all.contains("memory")) {
            tracing::warn!("the kernel's memory controller is off: nothing limits a plugin's memory");
        }
        *self.plugins() = fresh();
        // One the HAL froze before it stopped, in the middle of a save.
        for id in links().keys() {
            let _ = tools::run("systemctl", &["thaw", &service(id)]).await;
        }
        self.list_plugins().await;
        let looking = async {
            loop {
                self.look_at_plugins().await;
                self.tell_of_plugins();
                tokio::time::sleep(LOOK_EVERY).await;
            }
        };
        tokio::join!(looking, self.converge_plugins_as_handed());
    }

    /// Converges the plugins each time the core hands the area, and again every [`AGAIN_AFTER`]. A newer
    /// area, or none as a factory reset takes it back, drops whatever is under way, a plugin being
    /// unpacked too: what is to stop stops at once, and the rest is begun again. The first area has all the
    /// plugins together held to their memory, before any of them starts.
    async fn converge_plugins_as_handed(&self) {
        let mut handed = self.plugins_handed.subscribe();
        let mut held = false;
        loop {
            let wanted = handed.borrow_and_update().clone();
            let work = async {
                if let Some(wanted) = wanted {
                    let _at_work = self.plugins_at_work.lock().await;
                    let memory = self.plugins().memory_mib.filter(|_| !held);
                    if let Some(memory) = memory {
                        hold_to_memory(SLICE, memory).await;
                        held = true;
                    }
                    self.converge_plugins(&wanted).await;
                }
                tokio::time::sleep(AGAIN_AFTER).await;
            };
            tokio::select! {
                () = work => {}
                _ = handed.changed() => {}
            }
        }
    }

    /// Brings the plugins to `wanted`: stops those it doesn't name, erases those it says, then runs each
    /// of the others at its version. One that can't be run is told as refused, and the next goes on.
    async fn converge_plugins(&self, wanted: &Wanted) {
        self.look_at_plugins().await;
        self.plugins().take(wanted);
        self.tell_of_plugins();
        let to_stop = self.plugins().to_stop();
        for id in to_stop {
            tracing::info!("stopping the plugin {id}: it isn't to run");
            if let Err(e) = self.stop_plugin(&id).await {
                tracing::error!("{e}");
            }
            self.tell_of_plugins();
        }
        for id in &wanted.erase {
            let erased = self.plugins().erased.contains(id);
            if !erased && self.erase_plugin(id).await.is_ok() {
                self.plugins().erased.insert(id.clone());
                tracing::info!("the plugin {id} is erased, its files and what it kept");
            }
            self.tell_of_plugins();
        }
        let on_the_way = self.plugins().on_the_way.clone();
        for id in on_the_way {
            let Some(run) = wanted.run.get(&id) else { continue };
            let refused = self.run_plugin(&id, run).await.err();
            {
                let mut now = self.plugins();
                now.on_the_way.remove(&id);
                if let Some(reason) = refused {
                    now.refused.insert(id.clone(), reason);
                }
            }
            self.look_at_plugins().await;
            self.tell_of_plugins();
        }
    }

    /// Runs the plugin `id` at `run`'s version: unpacks it first when the store hasn't got it and has
    /// every file of it checked, all while the version before runs on, then stops that one, points the
    /// link at the new one and starts it. A version in the store found damaged is unpacked again, when
    /// there is a file, and otherwise left out of what the core is told is there, so that it hands one:
    /// whatever is wrong with a version, the one before runs on.
    async fn run_plugin(&self, id: &PluginId, run: &Run) -> Result<(), PluginRefusal> {
        let version = &run.version;
        let mut unpacked = false;
        loop {
            if !self.plugins().has(id, version) {
                let Some(file) = &run.file else { return Ok(()) };
                let keep = self.plugins().running(id).cloned();
                tracing::info!("unpacking the plugin {id} {version}");
                let request = Request::Unpack { id: id.clone(), version: version.clone(), file: file.clone(), keep };
                self.ask_program(&request).await?;
                unpacked = true;
                self.plugins().damaged.remove(&(id.clone(), version.clone()));
                self.list_plugins().await;
                self.tell_of_plugins();
            }
            let request = Request::Check { id: id.clone(), version: version.clone() };
            let Err(reason) = self.ask_program(&request).await else { break };
            // One that was stopped behind the HAL's back still has its link, and maybe its socket, a call
            // to which would start it.
            let linked = self.plugins().links.get(id) == Some(version);
            if linked {
                self.stop_plugin(id).await.map_err(failed)?;
            }
            match reason {
                PluginRefusal::Failed => return Err(reason),
                // It was whole a moment ago: the disk doesn't keep what is written to it.
                _ if unpacked => return Err(PluginRefusal::Failed),
                _ => self.plugins().damaged.insert((id.clone(), version.clone())),
            };
        }
        self.stop_plugin(id).await.map_err(failed)?;
        self.point_link(id, version).map_err(|e| failed(format!("{LINKS}/{id}: {e}")))?;
        let most = self.plugins().most_mib(id, version);
        hold_to_memory(&service(id), most).await;
        tracing::info!("starting the plugin {id} {version}");
        // One that can't be started is systemd's to try again, as one that stops: told as restarting.
        if let Err(e) = tools::run("systemctl", &["start", &service(id)]).await {
            tracing::warn!("the plugin {id} {version} doesn't start: {e}");
        }
        Ok(())
    }

    /// Stops the plugin `id`, its socket with it, and removes its link, so that nothing starts it but the
    /// HAL. What systemd remembers of its failures goes too: a unit that failed refuses to be cleaned.
    async fn stop_plugin(&self, id: &PluginId) -> Result<(), String> {
        let units = [socket(id), service(id)];
        tools::run("systemctl", &["stop", &units[0], &units[1]]).await?;
        // It fails for a unit systemd has forgotten already, and then there is nothing to forget.
        let _ = tools::run("systemctl", &["reset-failed", &units[0], &units[1]]).await;
        self.remove_link(id).map_err(|e| format!("{LINKS}/{id}: {e}"))
    }

    /// Stops the plugin `id` and erases it: what it kept, which PID 1 deletes, then its files.
    async fn erase_plugin(&self, id: &PluginId) -> Result<(), PluginRefusal> {
        self.stop_plugin(id).await.map_err(failed)?;
        tools::run("systemctl", &["clean", "--what=state", &service(id)]).await.map_err(failed)?;
        self.ask_program(&Request::Erase { id: id.clone() }).await?;
        self.list_plugins().await;
        Ok(())
    }

    /// Writes what the plugin `id` keeps into `file` ([`wrenway_hal::Hal::save_plugin_data`]). It is frozen
    /// meanwhile rather than stopped: an owner who reaches the router through it keeps their connection.
    pub(super) async fn save_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        let (id, to) = data_of(id, file)?;
        let _at_work = self.plugins_at_work.lock().await;
        self.look_at_plugins().await;
        let runs = self.plugins().running(&id).is_some();
        let still = match runs {
            true => Some(Frozen::freeze(service(&id)).await?),
            false => None,
        };
        let saved = self.ask_program(&Request::Save { id: id.clone(), to }).await;
        if let Some(still) = still {
            still.thaw().await;
        }
        saved.map_err(|why| HalError::Failed(format!("what the plugin {id} keeps isn't saved: {why:?}")))
    }

    /// Stops the plugin `id` and puts back what `file` has ([`wrenway_hal::Hal::restore_plugin_data`]).
    pub(super) async fn restore_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        let (id, from) = data_of(id, file)?;
        let _at_work = self.plugins_at_work.lock().await;
        self.stop_plugin(&id).await.map_err(HalError::Failed)?;
        let restored = self.ask_program(&Request::Restore { id: id.clone(), from }).await;
        self.list_plugins().await;
        restored.map_err(|why| HalError::Failed(format!("what the plugin {id} kept isn't put back: {why:?}")))?;
        tracing::info!("what the plugin {id} kept is put back");
        Ok(())
    }

    /// Has the HAL's program do `request`, and waits for it. Its unit is restarted, not started: a run
    /// left over from before a restart of the HAL would otherwise be taken for this one's.
    async fn ask_program(&self, request: &Request) -> Result<(), PluginRefusal> {
        let text = serde_json::to_string(request).map_err(|e| failed(e.to_string()))?;
        std::fs::write(REQUEST, text).map_err(|e| failed(format!("{REQUEST}: {e}")))?;
        let Err(e) = tools::run("systemctl", &["restart", UNIT]).await else { return Ok(()) };
        let (_, _, status) = tools::unit_state(UNIT).await.map_err(failed)?;
        let reason = plugins::why(&status);
        tracing::warn!("{UNIT} refused {request:?}: {}", if status.is_empty() { e } else { status });
        Err(reason)
    }

    /// Points the link of the plugin `id` at `version`.
    fn point_link(&self, id: &PluginId, version: &Version) -> io::Result<()> {
        self.remove_link(id)?;
        std::fs::create_dir_all(LINKS)?;
        std::os::unix::fs::symlink(link(id, version), Path::new(LINKS).join(id.as_str()))?;
        self.plugins().links.insert(id.clone(), version.clone());
        Ok(())
    }

    fn remove_link(&self, id: &PluginId) -> io::Result<()> {
        match std::fs::remove_file(Path::new(LINKS).join(id.as_str())) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        self.plugins().links.remove(id);
        Ok(())
    }

    /// Reads which versions the store has, and that their signatures stand, and which plugins kept
    /// something, with the room they leave: the core must not take a version for unpacked and the room for
    /// what it was before.
    async fn list_plugins(&self) {
        let listed = tokio::task::spawn_blocking(|| {
            let on_disk = plugin_store::on_disk(Path::new(STORE), &Trust::of_the_image());
            (on_disk, plugin_store::with_data(&[DISK, PRIVATE].map(Path::new)))
        });
        if let Ok((on_disk, with_data)) = listed.await {
            let mut now = self.plugins();
            (now.on_disk, now.with_data) = (on_disk, with_data);
            now.free_bytes = plugin_store::free_bytes(Path::new(DISK));
        }
    }

    /// Looks at what each plugin does, which version its link names, and the room on the disk.
    async fn look_at_plugins(&self) {
        let ids = {
            let mut now = self.plugins();
            now.free_bytes = plugin_store::free_bytes(Path::new(DISK));
            now.links = links();
            now.ids()
        };
        let services: Vec<String> = ids.iter().map(service).collect();
        if services.is_empty() {
            return;
        }
        let args: Vec<&str> =
            ["show", plugins::PROPERTIES].into_iter().chain(services.iter().map(String::as_str)).collect();
        match tools::run("systemctl", &args).await {
            Ok(shown) => self.plugins().units = plugins::units(&shown),
            Err(e) => tracing::warn!("can't see what the plugins do: {e}"),
        }
    }

    fn tell_of_plugins(&self) {
        let before = self.observations.plugins_told();
        self.observations.plugins(self.plugins().states(before.as_ref()));
    }

    /// Takes the area back and stops whatever the HAL does with the plugins, while `reset` erases them:
    /// a plugin started meanwhile would stop it. None runs again before the core hands the area.
    pub(super) async fn without_plugins<T>(&self, reset: impl Future<Output = T>) -> T {
        self.plugins_handed.send_replace(None);
        let _none_at_work = self.plugins_at_work.lock().await;
        let done = reset.await;
        for id in links().keys() {
            if let Err(e) = self.remove_link(id) {
                tracing::warn!("{LINKS}/{id}: {e}");
            }
        }
        *self.plugins() = fresh();
        self.list_plugins().await;
        done
    }

    fn plugins(&self) -> MutexGuard<'_, Now> {
        self.plugins.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Nothing known of the plugins yet, but the box they run on.
fn fresh() -> Now {
    let meminfo = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let board = std::fs::read_to_string(Path::new(SYSFS).join(BOARD_MODEL)).ok();
    Now { memory_mib: plugins::memory_mib(&meminfo), hardware: plugins::hardware(board.as_deref()), ..Now::default() }
}

/// Has PID 1 hold the unit `unit` to `mib` MiB of memory, until the next boot. A plugin whose limit can't be
/// set runs with the one of its template.
async fn hold_to_memory(unit: &str, mib: u32) {
    let limit = format!("MemoryMax={mib}M");
    if let Err(e) = tools::run("systemctl", &["set-property", "--runtime", unit, &limit]).await {
        tracing::warn!("{unit} isn't held to {mib} MiB of memory: {e}");
    }
}

/// The plugin and the file of a call about what it keeps, checked.
fn data_of(id: &str, file: &str) -> Result<(PluginId, PathBuf), HalError> {
    let file = PathBuf::from(file);
    if !file.is_absolute() {
        return Err(HalError::Failed(format!("{file:?} isn't an absolute path")));
    }
    Ok((id.parse().map_err(HalError::Failed)?, file))
}

/// A plugin's service that is frozen: thawed when this goes, should whoever asked for it go away.
struct Frozen(Option<String>);

impl Frozen {
    async fn freeze(service: String) -> Result<Self, HalError> {
        let frozen = Frozen(Some(service.clone()));
        match tools::run("systemctl", &["freeze", &service]).await {
            Ok(_) => Ok(frozen),
            Err(e) => {
                frozen.thaw().await;
                Err(HalError::Failed(format!("{service} can't be held still: {e}")))
            }
        }
    }

    async fn thaw(mut self) {
        if let Some(service) = self.0.take() {
            thaw(&service).await;
        }
    }
}

impl Drop for Frozen {
    fn drop(&mut self) {
        if let Some(service) = self.0.take() {
            tokio::spawn(async move { thaw(&service).await });
        }
    }
}

async fn thaw(service: &str) {
    if let Err(e) = tools::run("systemctl", &["thaw", service]).await {
        tracing::error!("{service} isn't thawed: {e}");
    }
}

/// Each link there is, and the version it names.
fn links() -> std::collections::BTreeMap<PluginId, Version> {
    let entries = std::fs::read_dir(LINKS).into_iter().flatten().flatten();
    entries
        .filter_map(|entry| {
            let id: PluginId = entry.file_name().to_str()?.parse().ok()?;
            let version = linked(&id, &std::fs::read_link(entry.path()).ok()?)?;
            Some((id, version))
        })
        .collect()
}

/// The box failed at it: logged.
fn failed(e: String) -> PluginRefusal {
    tracing::error!("{e}");
    PluginRefusal::Failed
}
