//! Plugins (`docs/design/plugins.md`): the owner installs, updates and removes them, and one task keeps
//! the box as the owner wants it ([`Engine::keep_plugins`]).
//!
//! **The task has six parts, which wait for each other nowhere**: one hands the HAL the plugins area and
//! follows what comes of it, one fetches the index, one fetches the files, one at a time, one asks
//! each plugin that runs how it is, and two see to what a plugin has refused some access groups
//! ([`super::name_filters`]). Each looks at how things are, does what is left to do, and waits
//! until something changed ([`Engine::plugins_changed`]) or the time has come. None keeps anything of its
//! own that matters, so the task may stop anywhere and start again.
//!
//! **No plugin holds up the router, nor fails it**: the HAL is handed the area here, not with the others
//! ([`super::hand_over`]), and never while a lock is held; whatever goes wrong is logged and tried again,
//! and is an error of nothing else.

use std::{path::PathBuf, time::Duration};

use futures_util::stream::FuturesUnordered;
use tokio::{sync::watch, time::Instant};
use wrenway_hal::{PluginActivity, PluginStates, Plugins as Area};
use wrenway_plugin::{CallError, Client, Configuration, Info};
use wrenway_plugin_file::ListedVersion;

use super::*;
use crate::{
    backup,
    name_lists::{Kept, KeptFilter, ListId},
    plugins::{
        Answer, Fetch, Known, Later, Live, Offer, Offers, Source, Timing, Trouble, Update,
        reconcile::{self, Plan, Trial},
        source,
    },
    resources::{Plugin, PluginUndoneWhy},
    state::{PluginId, PluginSpecPatch, PluginVersion, no_plugin},
    store::{KeptPlugin, Store, StoreError},
};

/// How long an owner who opens the list waits for it at most: it goes on being fetched after that. Well
/// within the 8 seconds the web UI gives a request (`REQUEST_WITHIN` in `web/src/api/client.ts`), so that
/// a slow internet connection doesn't look like a router that is gone.
const LIST_WITHIN: Duration = Duration::from_secs(5);

/// How long a plugin that just started, or whose settings just changed, is asked eagerly how it is.
const EAGERLY_FOR: Duration = Duration::from_secs(30);

/// How long the task sleeps when nothing is planned.
const FAR: Duration = Duration::from_secs(3600);

/// The engine's side of plugins.
pub(super) struct Plugins {
    /// What is known of them since the core started. When the store is needed too, it is taken first; it
    /// is never held with another lock, nor while anything is waited for.
    live: Mutex<Live>,
    /// Counts what may have changed something for them, which wakes each part of the task.
    pub(super) changed: watch::Sender<u64>,
    /// Counts the times the index was asked for and came, or didn't.
    checked: watch::Sender<u64>,
    /// The plugins as clients last heard of them, and whether the router has the list of those on offer.
    shown: Mutex<(Vec<Plugin>, Offers)>,
    /// Where they come from, and how fast it all goes, once the core said ([`Engine::plugins_from`]).
    setup: std::sync::OnceLock<Setup>,
}

struct Setup {
    source: Source,
    /// Where files are fetched to: emptied as the task starts.
    cache: PathBuf,
    timing: Timing,
}

impl Default for Plugins {
    fn default() -> Self {
        Plugins {
            live: Mutex::default(),
            changed: watch::channel(0).0,
            checked: watch::channel(0).0,
            shown: Mutex::default(),
            setup: std::sync::OnceLock::new(),
        }
    }
}

impl Engine {
    /// Plugins come from `source`, their files by way of the folder `cache`. Only the first naming
    /// counts; an engine told nothing offers and fetches none.
    pub fn plugins_from(&self, source: Source, cache: PathBuf, timing: Timing) {
        let _ = self.plugins.setup.set(Setup { source, cache, timing });
    }

    // ---- what clients read and change ----

    /// Every plugin: the installed ones, then those on offer.
    pub fn plugins(&self) -> Result<Vec<Plugin>, Error> {
        let store = self.store();
        let (state, kept) = (store.state()?, store.kept_plugins()?);
        let live = self.live_plugins();
        Ok(derive::plugins(&state, &kept, &live))
    }

    pub fn plugin(&self, id: &PluginId) -> Result<Plugin, Error> {
        let state = self.store().state()?;
        self.plugin_in(&state, id)
    }

    fn plugin_in(&self, state: &state::State, id: &PluginId) -> Result<Plugin, Error> {
        let known = self.known_plugins()?;
        Ok(derive::plugin(state, &known.kept, &known.live, id).ok_or_else(|| no_plugin(id.as_str()))?)
    }

    /// Whether the router has the list of what is on offer.
    pub fn plugin_offers(&self) -> Offers {
        self.live_plugins().offers
    }

    /// An owner opened the list: it is asked for again, and whatever waited for the internet is tried
    /// now. Answers once it came or didn't, or after [`LIST_WITHIN`]. Refused before
    /// Activate (409 `not_activated`) and on a router that takes no plugins ([`Engine::no_plugins`]).
    pub async fn check_plugins(&self) -> Result<(), Error> {
        if !self.store().state()?.activated {
            return Err(Refusal::conflict("not_activated", "Finish setting up the router first.").into());
        }
        if let Some(why) = self.no_plugins() {
            return Err(why.refusal().into());
        }
        if self.plugins.setup.get().is_none() {
            return Ok(());
        }
        let mut checked = self.plugins.checked.subscribe();
        {
            let mut live = self.live_plugins();
            let now = Instant::now();
            live.index_asked = true;
            let live = &mut *live;
            let waiting = live.later.values_mut().filter(|later| later.why == Trouble::Internet);
            waiting.chain(live.lists_later.values_mut()).for_each(|later| later.at = now);
        }
        self.plugins_changed();
        let _ = tokio::time::timeout(LIST_WITHIN, checked.changed()).await;
        Ok(())
    }

    /// Installs plugin `id`: a change like any other, after which the task fetches it. Installed already,
    /// it stays so, and what couldn't be fetched or used is tried again. Only the root account may (403
    /// `root_only`); what else refuses it is [`Known::may_install`]'s to say.
    pub async fn install_plugin(&self, id: &PluginId, by: Option<Author>) -> Result<Plugin, Error> {
        the_root(by.clone(), "install plugins")?;
        // Asked for anew: what went wrong before is tried again at once, a file that couldn't be used too.
        {
            let mut live = self.live_plugins();
            live.later.remove(id);
            live.refused.remove(id);
        }
        let install = Operation::InstallPlugin { id: id.clone() };
        let plugin = self.write(install, by, None, |engine, _, now| engine.plugin_in(now, id)).await;
        // One installed already is no change, so nothing else wakes the task.
        self.plugins_changed();
        plugin
    }

    /// Changes settings of plugin `id`: it is sent them at once.
    pub async fn update_plugin(
        &self,
        id: &PluginId,
        patch: &PluginSpecPatch,
        by: Option<Author>,
    ) -> Result<Plugin, Error> {
        let update = Operation::UpdatePlugin { id: id.clone(), spec: patch.clone() };
        self.write(update, by, None, |engine, _, now| engine.plugin_in(now, id)).await
    }

    /// Removes plugin `id`. It is stopped at once, and its data erased once no confirm window is open:
    /// a Remove that reverts loses nothing. Only the root account may.
    pub async fn remove_plugin(&self, id: &PluginId, by: Option<Author>) -> Result<(), Error> {
        the_root(by.clone(), "remove plugins")?;
        self.write(Operation::RemovePlugin { id: id.clone() }, by, None, |_, _, _| Ok(())).await
    }

    /// Updates plugin `id` to the newest version on offer that fits: it is fetched, and is on trial for a
    /// minute. It is no revision: the version is no part of the configuration. Asked for again while it
    /// is under way, nothing changes. Only the root account may; what else refuses it is
    /// [`Known::may_update`]'s to say.
    pub fn upgrade_plugin(&self, id: &PluginId, by: Option<Author>) -> Result<Plugin, Error> {
        let by = the_root(by, "update plugins")?;
        let state = self.store().state()?;
        if let Some(version) = self.known_plugins()?.may_update(&state, id)? {
            tracing::info!("plugin {id} is updated to {version}, as {} asked", by.account);
            self.start_plugin_update(id, version);
        }
        self.plugins_changed();
        self.plugin_in(&state, id)
    }

    /// Has the task update plugin `id` to `version`, which it may ([`Known::may_update`]).
    pub(super) fn start_plugin_update(&self, id: &PluginId, version: PluginVersion) {
        {
            let mut live = self.live_plugins();
            live.later.remove(id);
            live.refused.remove(id);
            live.undone.remove(id);
            live.updates.insert(id.clone(), Update::to(version));
        }
        self.plugins_changed();
    }

    /// Refuses `operations` that only the root account may make, made by another.
    pub(super) fn only_the_root(operations: &[Operation], by: Option<&Author>) -> Result<(), Refusal> {
        for operation in operations {
            match operation {
                Operation::InstallPlugin { .. } => the_root(by.cloned(), "install plugins")?,
                Operation::RemovePlugin { .. } => the_root(by.cloned(), "remove plugins")?,
                Operation::UpdateFirmware { .. } => the_root(by.cloned(), "change how the router updates")?,
                Operation::UpdateTimeZone { .. } => the_root(by.cloned(), "change the time zone")?,
                _ => continue,
            };
        }
        Ok(())
    }

    // ---- what the rest of the engine tells it ----

    /// Something changed that may matter to the plugins: the state, the confirm window, what the HAL
    /// says, or what is on its way.
    pub(super) fn plugins_changed(&self) {
        self.plugins.changed.send_modify(|count| *count += 1);
    }

    /// The HAL reported what it has of plugins.
    pub(super) fn plugins_told(&self, told: PluginStates) {
        self.live_plugins().hears(told);
        self.plugins_changed();
    }

    /// The HAL went away.
    pub(super) fn plugins_hal_gone(&self) {
        self.live_plugins().hal_gone();
        self.plugins_changed();
    }

    /// What a change to the plugins is worked out on.
    pub(super) fn known_plugins(&self) -> Result<Known, Error> {
        let kept = self.store().kept_plugins()?;
        Ok(Known { kept, live: self.live_plugins().clone(), none: self.no_plugins() })
    }

    pub(super) fn live_plugins(&self) -> MutexGuard<'_, Live> {
        lock(&self.plugins.live)
    }

    // ---- the task ----

    /// Keeps the plugins as the owner wants them, for as long as the core runs. A version on trial, and a
    /// file fetched, are of the task that began them: it starts without either.
    pub async fn keep_plugins(self: Arc<Self>) {
        let Some(setup) = self.plugins.setup.get() else { return std::future::pending().await };
        if let Err(e) = emptied(&setup.cache) {
            tracing::error!("plugins can't be fetched: {}: {e}", setup.cache.display());
        }
        {
            let mut live = self.live_plugins();
            live.updates.clear();
            live.fetches.clear();
        }
        tokio::join!(
            self.keep_handing_plugins(setup),
            self.keep_the_index(setup),
            self.keep_fetching_plugins(setup),
            self.keep_asking_plugins(setup),
            self.keep_handing_name_filters(),
            self.keep_fetching_name_lists(&setup.timing),
        );
    }

    /// How fast it all goes.
    pub(super) fn plugin_timing(&self) -> Timing {
        self.plugins.setup.get().map_or(Timing::REAL, |setup| setup.timing)
    }

    /// Hands the HAL the plugins area whenever it isn't what the HAL has, and follows what comes of it.
    async fn keep_handing_plugins(&self, setup: &Setup) {
        let mut changed = self.plugins.changed.subscribe();
        loop {
            changed.borrow_and_update();
            let next = match self.hand_over_plugins(setup).await {
                Ok(next) => next,
                Err(e) => {
                    tracing::warn!("the plugins couldn't be brought up to date: {e}");
                    Instant::now() + setup.timing.again.0
                }
            };
            self.announce_plugins();
            until(&mut changed, next).await;
        }
    }

    /// Does whatever can be done now, and says when to look again at the latest.
    async fn hand_over_plugins(&self, setup: &Setup) -> Result<Instant, Error> {
        let far = Instant::now() + FAR;
        let Some(hal) = self.connection.lock().await.hal.clone() else { return Ok(far) };
        let asks = {
            let live = self.live_plugins();
            // A HAL that never reports runs none, and nothing is known of what it has.
            if live.told.is_none() {
                return Ok(far);
            }
            live.wrenway_on_trial != Some(false)
        };
        // A trial begins with a boot, so once it is over it stays so for as long as this HAL is there.
        if asks {
            let on_trial = match hal.firmware().await {
                Ok(firmware) => firmware.trial,
                Err(HalError::Failed(_)) => false,
                Err(e) => return Err(e.into()),
            };
            let before = self.live_plugins().wrenway_on_trial.replace(on_trial);
            if before != Some(on_trial) {
                // What waited for that may be fetched.
                self.plugins_changed();
            }
        }
        let (held, again) = self.put_back_what_plugins_kept(&hal, setup).await?;
        let (area, next) = self.next_area(setup, &held)?;
        let next = next.min(again);
        let Some(area) = area else { return Ok(next) };
        tracing::info!("handing the HAL the plugins area {}: {}", area.serial, said(&area));
        if let Err(e) = hal.apply_plugins(area).await {
            // Handed again whole.
            self.live_plugins().handed = None;
            return Err(e.into());
        }
        // Its report may have come before it was handed whole here.
        self.plugins_changed();
        Ok(next)
    }

    /// Has the HAL put back what a restore brought of each plugin ([`crate::backup`]). Gives those that don't
    /// run yet, since they would start as another one, and when to look again: what the HAL fails at is
    /// tried again later, as an area is. What a restore brought of a plugin that isn't installed any more goes.
    async fn put_back_what_plugins_kept(
        &self,
        hal: &Arc<dyn Hal>,
        setup: &Setup,
    ) -> Result<(BTreeSet<PluginId>, Instant), Error> {
        let (mut held, mut next) = (BTreeSet::new(), Instant::now() + FAR);
        let Some(files) = self.files.get() else { return Ok((held, next)) };
        let (state, window) = {
            let store = self.store();
            (store.state()?, store.window()?)
        };
        if !state.activated || self.no_plugins().is_some() {
            return Ok((held, next));
        }
        if let Some(window) = &window
            && snapshot::holds(files)
        {
            // Those that ran before the restore run on as they were until it is confirmed.
            let before = self.store().revision_state(window.reverts_to)?;
            let ran = |id: &PluginId| before.as_ref().is_some_and(|before| before.plugins.contains_key(id));
            held.extend(snapshot::held_plugins(files).into_iter().filter(|id| !ran(id)));
        }
        for (id, file) in backup::plugins_in(files.dir()) {
            if !state.plugins.contains_key(&id) {
                if window.is_none() {
                    std::fs::remove_file(&file).map_err(gone_wrong)?;
                }
                continue;
            }
            let waits = self.live_plugins().later.get(&id).map(|later| later.at).filter(|at| *at > Instant::now());
            if let Some(at) = waits {
                next = next.min(at);
                held.insert(id);
                continue;
            }
            // It is stopped for that, so the area is handed again whole.
            self.live_plugins().handed = None;
            let path = std::path::absolute(&file).map_err(gone_wrong)?;
            match hal.restore_plugin_data(id.as_str(), &path.to_string_lossy()).await {
                Ok(()) => {
                    tracing::info!("what plugin {id} kept is back, as the restore brought it");
                    std::fs::remove_file(&file).and_then(|()| files.sync_dir()).map_err(gone_wrong)?;
                    self.live_plugins().later.remove(&id);
                }
                Err(e @ HalError::Unreachable(_)) => return Err(e.into()),
                Err(e) => {
                    let mut live = self.live_plugins();
                    let later = Later::after(live.later.get(&id), Trouble::Failed, Instant::now(), setup.timing.again);
                    tracing::error!("what plugin {id} kept can't be put back, and is tried again: {e}");
                    next = next.min(later.at);
                    live.later.insert(id.clone(), later);
                    held.insert(id);
                }
            }
        }
        Ok((held, next))
    }

    /// The area to hand the HAL now, if it is another than it has, once everything that came of the last
    /// is noted; and when to look again. Those `held` aren't to run yet.
    fn next_area(&self, setup: &Setup, held: &BTreeSet<PluginId>) -> Result<(Option<Area>, Instant), Error> {
        let now = Instant::now();
        let mut store = self.store();
        let state = store.state()?;
        let installed = self.installed_plugins(&state);
        let settled = store.window()?.is_none();
        let mut live = self.live_plugins();
        let settled = settled && live.wrenway_on_trial == Some(false);

        // What was going on with a plugin that is gone is over.
        let known: BTreeSet<PluginId> = [
            live.updates.keys().cloned().collect::<Vec<_>>(),
            live.fetches.keys().cloned().collect(),
            live.refused.keys().cloned().collect(),
            live.undone.keys().cloned().collect(),
            live.later.keys().cloned().collect(),
            live.answers.keys().cloned().collect(),
        ]
        .concat()
        .into_iter()
        .collect();
        let gone: Vec<&PluginId> = known.iter().filter(|id| !installed.contains(id)).collect();
        gone.iter().for_each(|id| live.drop_plugin(id));
        if live.full {
            live.updates.clear();
            live.fetches.clear();
        }
        let running: Vec<PluginId> = live.answers.keys().cloned().collect();
        for id in running {
            if live.running(&id) != live.answers.get(&id).map(|answer| answer.version.clone()) {
                live.answers.remove(&id);
            }
        }

        // A file the HAL has unpacked, or that nobody waits for any more, is of no more use.
        let unpacked =
            |live: &Live, id: &PluginId, version: &PluginVersion| live.on_disk(id).iter().any(|(v, _)| v == version);

        // How each trial goes.
        let mut over = BTreeSet::new();
        for id in live.updates.keys().cloned().collect::<Vec<_>>() {
            let runs = live.running(&id);
            let is_here = live.updates.get(&id).is_some_and(|update| {
                let fetched = live.fetches.get(&id).is_some_and(|f| f.file.is_some() && f.version == update.version);
                fetched || unpacked(&live, &id, &update.version)
            });
            let Some(update) = live.updates.get_mut(&id) else { continue };
            update.here = is_here.then(|| update.here.unwrap_or(now));
            if update.since.is_none() && runs.as_ref() == Some(&update.version) {
                update.since = Some(now);
            }
            if let Some(since) = update.since {
                let over = now.duration_since(since).as_millis() * 100 / setup.timing.trial.as_millis().max(1);
                update.tried = u32::try_from(over).unwrap_or(100).min(100);
            }
            let version = update.version.clone();
            let mut kept = store.kept_plugins()?.remove(&id).unwrap_or_default();
            // Kept before the trial is over: a store that fails leaves it on.
            match reconcile::trial(&id, &live, now, &setup.timing) {
                Trial::On => continue,
                Trial::Passed => {
                    tracing::info!("plugin {id} {version} passed its trial");
                    kept = KeptPlugin { version: Some(version), failed: None, ..kept };
                    store.keep_plugin(&id, &kept)?;
                }
                Trial::Failed(why) => {
                    tracing::warn!("plugin {id} {version} failed its trial: {why}. The version before runs again");
                    kept.failed = Some(version);
                    store.keep_plugin(&id, &kept)?;
                }
                Trial::Undone(why) => {
                    tracing::warn!("plugin {id} isn't updated to {version}: {why}. The version before runs on");
                    let no_room = live.refusal(&id) == Some(wrenway_hal::PluginRefusal::NoSpace);
                    let why = if no_room { PluginUndoneWhy::NoRoom } else { PluginUndoneWhy::NotUsable };
                    live.undo_update(&id, why);
                }
            }
            live.updates.remove(&id);
            live.later.remove(&id);
            over.insert(id);
        }

        let again = self.note_refusals(&mut live, &installed, &over, now, setup.timing.again);
        let used: Vec<PluginId> = live
            .fetches
            .iter()
            .filter(|(id, fetch)| fetch.file.is_some() && (unpacked(&live, id, &fetch.version) || over.contains(*id)))
            .map(|(id, _)| id.clone())
            .collect();
        used.iter().for_each(|id| drop(live.fetches.remove(id)));

        let mut kept = store.kept_plugins()?;
        if !state.activated {
            // This router has no owner yet, so what is here is a former one's: the factory reset couldn't
            // erase it, or was of a Wrenway that knew no plugins.
            let here = live.told.iter().flat_map(|told| &told.plugins);
            let here = here.filter(|plugin| plugin.state != PluginActivity::Erased);
            here.filter_map(|plugin| plugin.id.parse().ok())
                .for_each(|id: PluginId| kept.entry(id).or_default().erase = true);
        }
        let Plan { mut run, erase, keep, forget, .. } = reconcile::plan(&installed, &kept, &live, settled);
        run.retain(|run| !held.iter().any(|id| id.as_str() == run.id));
        for (id, kept) in &keep {
            store.keep_plugin(id, kept)?;
        }
        for id in &forget {
            tracing::info!("plugin {id} is erased");
            store.forget_plugin(id)?;
        }
        let next = self.look_again(&live, now, &setup.timing);
        let told = live.told.as_ref();
        let differs = match &live.handed {
            Some(handed) => handed.run != run || handed.erase != erase,
            // A HAL that runs what nobody wants any more is told so.
            None => {
                let runs = told.is_some_and(|told| told.plugins.iter().any(|p| p.running.is_some()));
                runs || !run.is_empty() || !erase.is_empty()
            }
        };
        if !differs && !again {
            return Ok((None, next));
        }
        let serial = store.next_plugin_area(told.and_then(|told| told.serial).unwrap_or(0))?;
        let area = Area { serial, run, erase };
        live.handed = Some(area.clone());
        Ok((Some(area), next))
    }

    /// Notes what the HAL refused of the area it has: a file that can't be used isn't fetched again, and
    /// what the box failed at is tried again later, but for an update whose trial is `over`. Whether the time
    /// to try something again has come.
    fn note_refusals(
        &self,
        live: &mut Live,
        installed: &BTreeSet<PluginId>,
        over: &BTreeSet<PluginId>,
        now: Instant,
        again: (Duration, Duration),
    ) -> bool {
        use wrenway_hal::PluginRefusal::{Failed, NoSpace};
        let mut try_again = false;
        for id in installed {
            let handed = live.handed.as_ref().map(|area| area.serial);
            let Some(why) = live.refusal(id) else {
                let runs = live.told_of(id).is_some_and(|told| told.state == PluginActivity::Running);
                if runs && live.later.get(id).is_some_and(|later| later.area.is_some()) {
                    live.later.remove(id);
                }
                continue;
            };
            let fetched = live.fetches.get(id).filter(|fetch| fetch.file.is_some()).map(|f| f.version.clone());
            if !matches!(why, Failed | NoSpace) {
                if let Some(version) = fetched {
                    tracing::warn!("the HAL doesn't take the file of plugin {id} {version}: {why:?}");
                    live.fetches.remove(id);
                    live.refused.insert(id.clone(), version);
                    live.index_asked = true;
                }
                // One that was damaged on the disk isn't there any more: it is fetched again.
                if live.preferred(id, None).is_none() {
                    continue;
                }
            }
            // The next area names the version before.
            if over.contains(id) {
                continue;
            }
            // A file that is gone from the cache is fetched again.
            if live.fetches.get(id).and_then(|fetch| fetch.file.as_ref()).is_some_and(|file| !file.exists()) {
                live.fetches.remove(id);
            }
            match live.later.get(id) {
                Some(later) if later.area == handed => try_again |= later.at <= now,
                before => {
                    let trouble = if why == NoSpace { Trouble::Room } else { Trouble::Failed };
                    let later = Later { area: handed, ..Later::after(before, trouble, now, again) };
                    tracing::warn!("the HAL can't run plugin {id}: {why:?}. It is tried again in {:?}", later.waited);
                    live.later.insert(id.clone(), later);
                }
            }
        }
        try_again
    }

    /// When the area is looked at again, should nothing change before.
    fn look_again(&self, live: &Live, now: Instant, timing: &Timing) -> Instant {
        let mut next = now + FAR;
        if live.updates.values().any(|update| update.since.is_some()) {
            next = next.min(now + (timing.trial / 50).max(Duration::from_millis(20)));
        }
        let starting = live.updates.values().filter(|update| update.since.is_none()).filter_map(|update| update.here);
        next = starting.map(|here| here + timing.starts_within).fold(next, Instant::min);
        if live.wrenway_on_trial == Some(true) {
            next = next.min(now + timing.ask_every);
        }
        let later = live.later.values().filter(|later| later.area.is_some()).map(|later| later.at);
        later.filter(|at| *at > now).fold(next, Instant::min)
    }

    /// Deletes each file in the cache that no fetch names, while none is on its way: it would be deleted as
    /// it came.
    fn sweep(setup: &Setup, live: &Live) {
        let used: BTreeSet<&PathBuf> = live.fetches.values().filter_map(|fetch| fetch.file.as_ref()).collect();
        for entry in std::fs::read_dir(&setup.cache).into_iter().flatten().flatten() {
            let path = entry.path();
            if !used.contains(&path) {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    /// The plugins that are to run in `state`: none before Activate, nor on a router that takes none.
    pub(super) fn installed_plugins(&self, state: &state::State) -> BTreeSet<PluginId> {
        match state.activated && self.no_plugins().is_none() {
            true => state.plugins.keys().cloned().collect(),
            false => BTreeSet::new(),
        }
    }

    /// Fetches the index when an owner asks, and every day while any plugin is installed: after a failure
    /// sooner, but ever later.
    async fn keep_the_index(&self, setup: &Setup) {
        let mut changed = self.plugins.changed.subscribe();
        loop {
            changed.borrow_and_update();
            let next = match self.index_due(&setup.timing) {
                Ok(next) => next,
                Err(e) => {
                    tracing::warn!("whether the plugin index is due can't be told: {e}");
                    Instant::now() + setup.timing.again.0
                }
            };
            if next > Instant::now() {
                until(&mut changed, next).await;
                continue;
            }
            self.live_plugins().offers = Offers::Checking;
            self.announce_plugins();
            let came = setup.source.index(setup.timing.stalled).await;
            // Whoever asked meanwhile is answered by this one too.
            self.live_plugins().index_asked = false;
            if let Err(e) = came.and_then(|index| self.take_index(index, &setup.source)) {
                tracing::warn!("the plugin index can't be had: {e}");
                let mut live = self.live_plugins();
                let later =
                    Later::after(live.index_later.as_ref(), Trouble::Internet, Instant::now(), setup.timing.again);
                live.index_later = Some(later);
                live.offers = match e {
                    source::Trouble::Unreachable(_) => Offers::Unreachable,
                    source::Trouble::TooNew(_) => Offers::NeedsNewerWrenway,
                    source::Trouble::Refused(_) | source::Trouble::Failed(_) => Offers::Unusable,
                };
            }
            self.announce_plugins();
            self.plugins.checked.send_modify(|count| *count += 1);
            self.plugins_changed();
        }
    }

    /// When the index is to be asked for next.
    fn index_due(&self, timing: &Timing) -> Result<Instant, Error> {
        let installed = !self.installed_plugins(&self.store().state()?).is_empty();
        let (live, now) = (self.live_plugins(), Instant::now());
        if live.index_asked {
            return Ok(now);
        }
        if !installed {
            return Ok(now + FAR);
        }
        let later = live.index_later.as_ref().map(|later| later.at);
        Ok(later.or(live.index_came.map(|at| at + timing.index_every)).unwrap_or(now))
    }

    /// Takes `index`, which came from `source`, unless it is older than one this router took from the web
    /// before: that one may offer again what was withdrawn since. A folder's isn't counted: its numbers
    /// are of its own, and the project's would be refused after them.
    pub(super) fn take_index(&self, index: wrenway_plugin_file::Index, source: &Source) -> Result<(), source::Trouble> {
        let failed = |e: crate::store::StoreError| source::Trouble::Failed(e.to_string());
        let mut store = self.store();
        if source.is_web() {
            let newest = store.plugin_index_serial().map_err(failed)?;
            if index.serial < newest {
                let why = format!("it is number {}, and this router has seen number {newest}", index.serial);
                return Err(source::Trouble::Refused(why));
            }
            if index.serial > newest {
                store.save_plugin_index_serial(index.serial).map_err(failed)?;
            }
        }
        let mut live = self.live_plugins();
        if live.index.as_ref().is_none_or(|had| had.serial != index.serial) {
            tracing::info!("the plugin index is number {}, with {} plugins", index.serial, index.plugins.len());
            // Another index may list another file.
            live.refused.clear();
        }
        live.index = Some(Arc::new(index));
        live.offers = Offers::Known;
        live.index_came = Some(Instant::now());
        live.index_later = None;
        Ok(())
    }

    /// Fetches the file of each plugin that needs one, one at a time.
    async fn keep_fetching_plugins(&self, setup: &Setup) {
        let mut changed = self.plugins.changed.subscribe();
        loop {
            changed.borrow_and_update();
            let (id, listed) = match self.next_fetch(setup) {
                Ok(Ok(fetch)) => fetch,
                Ok(Err(next)) => {
                    until(&mut changed, next).await;
                    continue;
                }
                Err(e) => {
                    tracing::warn!("which plugin to fetch can't be told: {e}");
                    until(&mut changed, Instant::now() + setup.timing.again.0).await;
                    continue;
                }
            };
            tracing::info!("fetching {}", listed.file);
            let version = &listed.version;
            let progress = |percent| {
                let news = {
                    let mut live = self.live_plugins();
                    let fetch = live.fetches.get_mut(&id).filter(|fetch| fetch.percent != percent);
                    fetch.map(|fetch| fetch.percent = percent).is_some()
                };
                if news {
                    self.announce_plugins();
                }
            };
            self.announce_plugins();
            let fetched = tokio::select! {
                fetched = setup.source.file(&id, &listed, &setup.cache, setup.timing.stalled, progress) => Some(fetched),
                () = self.no_longer_fetched(&id, version, &mut changed) => None,
            };
            self.note_fetched(setup, &id, &listed, fetched);
            self.plugins_changed();
        }
    }

    /// The next file to fetch, which is then on its way; or when to look again. Nothing is fetched while
    /// Wrenway is on trial, or without room for the file and what it unpacks to.
    fn next_fetch(&self, setup: &Setup) -> Result<Result<(PluginId, ListedVersion), Instant>, Error> {
        let now = Instant::now();
        let far = now + FAR;
        let store = self.store();
        let installed = self.installed_plugins(&store.state()?);
        let kept = store.kept_plugins()?;
        let mut live = self.live_plugins();
        Self::sweep(setup, &live);
        if live.told.is_none() || live.wrenway_on_trial != Some(false) || live.full {
            return Ok(Err(far));
        }
        let mut next = far;
        for id in reconcile::plan(&installed, &kept, &live, false).fetch {
            if live.fetches.contains_key(&id) {
                continue;
            }
            if live.updates.contains_key(&id) {
                let shares = live.shares(&installed, &kept);
                if live.update_to_newest(&id, kept.get(&id), &shares) {
                    // Clients hear of it.
                    self.plugins_changed();
                }
                if !live.updates.contains_key(&id) {
                    continue;
                }
            }
            if let Some(later) = live.later.get(&id).filter(|later| later.at > now) {
                next = next.min(later.at);
                continue;
            }
            let updated = live.updates.contains_key(&id);
            let listed = match live.offer(&id, kept.get(&id)) {
                Offer::Version(listed) if updated || live.refused.get(&id) != Some(&listed.version) => listed.clone(),
                _ => continue,
            };
            if live.lacks_room(&listed) > 0 {
                if live.undo_update(&id, PluginUndoneWhy::NoRoom) {
                    tracing::warn!("there is no room for {}: the version before runs on", listed.file);
                    self.plugins_changed();
                    continue;
                }
                let later = Later::after(live.later.get(&id), Trouble::Room, now, setup.timing.again);
                tracing::warn!("there is no room for {}: it is tried again in {:?}", listed.file, later.waited);
                next = next.min(later.at);
                live.later.insert(id, later);
                continue;
            }
            live.fetches.insert(id.clone(), Fetch::of(&listed));
            return Ok(Ok((id, listed)));
        }
        Ok(Err(next))
    }

    /// Resolves once nobody waits any more for the file of `version` of plugin `id`: it was removed, say.
    async fn no_longer_fetched(&self, id: &PluginId, version: &PluginVersion, changed: &mut watch::Receiver<u64>) {
        loop {
            let waited_for = self.live_plugins().fetches.get(id).is_some_and(|fetch| fetch.version == *version);
            if !waited_for {
                return;
            }
            until(changed, Instant::now() + FAR).await;
        }
    }

    /// Notes how fetching `listed`, of plugin `id`, went; `None` when it was given up.
    fn note_fetched(
        &self,
        setup: &Setup,
        id: &PluginId,
        listed: &ListedVersion,
        fetched: Option<Result<PathBuf, source::Trouble>>,
    ) {
        let mut live = self.live_plugins();
        let version = &listed.version;
        let waited_for = live.fetches.get(id).is_some_and(|fetch| fetch.version == *version);
        let why = match fetched {
            Some(Ok(file)) if waited_for => {
                tracing::info!("{} is here", listed.file);
                live.fetches.insert(id.clone(), Fetch::here(listed, file));
                // Had the HAL failed at it, the next try waits as long as if it hadn't been fetched again.
                if live.later.get(id).is_some_and(|later| later.why == Trouble::Internet) {
                    live.later.remove(id);
                }
                return;
            }
            Some(Err(why)) if waited_for => why,
            _ => {
                tracing::info!("{} is no longer wanted", listed.file);
                let _ = std::fs::remove_file(setup.cache.join(format!("{}.part", listed.file)));
                return;
            }
        };
        live.fetches.remove(id);
        let trouble = match why {
            source::Trouble::Refused(why) | source::Trouble::TooNew(why) => {
                tracing::error!("plugin {id} {version} can't be used: {why}");
                live.refused.insert(id.clone(), version.clone());
                // Another file may be listed since: with a newer index it is tried again.
                live.index_asked = true;
                // The version itself never ran, so one damaged download, whoever damaged it, doesn't keep the
                // owner from the update.
                live.undo_update(id, PluginUndoneWhy::NotUsable);
                return;
            }
            source::Trouble::Unreachable(why) => (Trouble::Internet, why),
            source::Trouble::Failed(why) => (Trouble::Failed, why),
        };
        // The version before runs on meanwhile, so an update waits for nothing: the owner asks again.
        if live.undo_update(id, PluginUndoneWhy::NotFetched) {
            tracing::warn!("plugin {id} {version} couldn't be fetched: {}. The version before runs on", trouble.1);
            return;
        }
        let later = Later::after(live.later.get(id), trouble.0, Instant::now(), setup.timing.again);
        tracing::warn!(
            "plugin {id} {version} couldn't be fetched: {}. It is tried again in {:?}",
            trouble.1,
            later.waited
        );
        live.later.insert(id.clone(), later);
    }

    /// Asks each plugin that runs how it is, every few seconds, and sends it its settings when they
    /// changed. Each is asked beside the others, so one that hangs keeps none waiting.
    async fn keep_asking_plugins(&self, setup: &Setup) {
        let mut changed = self.plugins.changed.subscribe();
        let mut asked: BTreeMap<PluginId, Asked> = BTreeMap::new();
        let mut calls = FuturesUnordered::new();
        loop {
            changed.borrow_and_update();
            match self.plugins_to_ask() {
                Ok(run) => {
                    asked.retain(|id, _| run.contains_key(id));
                    for (id, runs) in run {
                        match asked.get_mut(&id) {
                            Some(asked) if asked.runs.is_the_same(&runs) => asked.runs_with(runs),
                            _ => drop(asked.insert(id, Asked::new(runs))),
                        }
                    }
                }
                Err(e) => tracing::warn!("which plugins to ask can't be told: {e}"),
            }
            let now = Instant::now();
            for (id, asked) in asked.iter_mut().filter(|(_, asked)| !asked.calling && asked.due <= now) {
                asked.calling = true;
                calls.push(call(id.clone(), asked.client.clone(), asked.unsent.take()));
            }
            let next = asked.values().filter(|asked| !asked.calling).map(|asked| asked.due).min();
            tokio::select! {
                Some((id, client, said)) = calls.next(), if !calls.is_empty() => {
                    let Some(asked) = asked.get_mut(&id).filter(|asked| Arc::ptr_eq(&asked.client, &client)) else {
                        continue;
                    };
                    asked.calling = false;
                    let now = Instant::now();
                    let eager = now < asked.eagerly_until || self.live_plugins().updates.contains_key(&id);
                    let wait = if eager { setup.timing.ask_eagerly } else { setup.timing.ask_every };
                    asked.due = if asked.unsent.is_some() { now } else { now + wait };
                    // One that hasn't answered yet, and only just started, is starting still.
                    let starts = said.is_err() && now < asked.eagerly_until;
                    if !starts || self.live_plugins().answers.contains_key(&id) {
                        self.note_answer(&id, &asked.runs.version, said);
                    }
                }
                () = until(&mut changed, next.unwrap_or(now + FAR)) => {}
            }
        }
    }

    /// Each plugin that runs and is to, where to call it, and what it is to run with.
    fn plugins_to_ask(&self) -> Result<BTreeMap<PluginId, Runs>, Error> {
        let state = self.store().state()?;
        let installed = self.installed_plugins(&state);
        let live = self.live_plugins();
        let runs = |id: &PluginId| {
            let told = live.told_of(id).filter(|told| told.state != PluginActivity::Restarting)?;
            let version = live.running(id)?;
            let on_disk = live.on_disk(id);
            let (_, manifest) = on_disk.iter().find(|(there, _)| *there == version)?;
            let declared = derive::declared_settings(&manifest.settings);
            let configuration = derive::plugin_configuration(&state, &declared, state.plugins.get(id)?);
            let endpoint = told.endpoint.as_ref()?;
            let endpoint = endpoint.parse().inspect_err(|e| tracing::warn!("{endpoint}: {e}")).ok()?;
            Some(Runs { id: id.clone(), version, endpoint, restarts: told.restarts, configuration })
        };
        Ok(installed.iter().filter_map(|id| Some((id.clone(), runs(id)?))).collect())
    }

    /// Notes what `version` of plugin `id` said when it was asked how it is. What another version says is
    /// nobody's: the HAL is about to report that one.
    fn note_answer(&self, id: &PluginId, version: &PluginVersion, said: Result<wrenway_plugin::Status, CallError>) {
        let said = match said {
            Ok(status) => Some(status),
            Err(CallError::Another(_)) => return,
            Err(e) => {
                let news = self.live_plugins().answers.get(id).is_none_or(|before| before.said.is_some());
                if news {
                    tracing::warn!("plugin {id} {version}: {e}");
                }
                None
            }
        };
        let answer = Answer { version: version.clone(), said };
        let news = {
            let mut store = self.store();
            let mut live = self.live_plugins();
            let runs = live.running(id).as_ref() == Some(version);
            if let Some(said) = answer.said.as_ref().filter(|_| runs)
                && let Err(e) = keep_filter(&mut **store, id, said, &live.lists)
            {
                tracing::warn!("what plugin {id} has refused can't be kept: {e}");
            }
            runs && live.answers.insert(id.clone(), answer.clone()) != Some(answer)
        };
        if news {
            // What it has refused may be another.
            self.plugins_changed();
            self.announce_plugins();
        }
    }

    /// Tells clients each plugin that isn't as they last heard of it: every one, when one is gone. And
    /// then whether the router has the list of those on offer, once that changed.
    pub(super) fn announce_plugins(&self) {
        let now = match self.plugins() {
            Ok(now) => now,
            Err(e) => return tracing::warn!("clients don't hear of the plugins: {e}"),
        };
        let offers = self.plugin_offers();
        let mut shown = lock(&self.plugins.shown);
        let (was, were_offers) = &*shown;
        let mut changed = match was.iter().any(|gone| !now.iter().any(|plugin| plugin.id == gone.id)) {
            true => vec![Changed::Plugins(now.clone())],
            false => now.iter().filter(|plugin| !was.contains(plugin)).cloned().map(Changed::Plugin).collect(),
        };
        if *were_offers != offers {
            changed.push(Changed::PluginOffers(offers));
        }
        *shown = (now, offers);
        drop(shown);
        self.announce_all(changed);
    }
}

/// Keeps the filter plugin `id` just said, unless it is the one it said before, on a router that has the lists
/// `have`.
fn keep_filter(
    store: &mut dyn Store,
    id: &PluginId,
    said: &wrenway_plugin::Status,
    have: &BTreeMap<ListId, Kept>,
) -> Result<(), StoreError> {
    let kept = store.kept_plugins()?.remove(id).unwrap_or_default();
    if kept.filter.as_ref().map(|filter| &filter.said) == said.filter.as_ref() {
        return Ok(());
    }
    let filter = said.filter.as_ref().map(|said| KeptFilter::after(kept.filter.as_ref(), said, have));
    store.keep_plugin(id, &KeptPlugin { filter, ..kept })
}

/// One version of a plugin that runs, and what it is to run with.
struct Runs {
    id: PluginId,
    version: PluginVersion,
    endpoint: wrenway_varlink::Endpoint,
    restarts: u32,
    configuration: Configuration,
}

impl Runs {
    /// Whether `other` is this same run of it.
    fn is_the_same(&self, other: &Runs) -> bool {
        (&self.version, &self.endpoint, self.restarts) == (&other.version, &other.endpoint, other.restarts)
    }
}

/// A plugin that is asked how it is.
struct Asked {
    runs: Runs,
    client: Arc<Client>,
    /// Settings it wasn't sent yet: they changed since the last call.
    unsent: Option<Configuration>,
    /// When it is asked next, and whether it is being asked now.
    due: Instant,
    calling: bool,
    eagerly_until: Instant,
}

impl Asked {
    fn new(runs: Runs) -> Self {
        let info = Info { id: runs.id.to_string(), version: runs.version.to_string() };
        let client = Arc::new(Client::new(runs.endpoint.clone(), info, runs.configuration.clone()));
        let now = Instant::now();
        Asked { runs, client, unsent: None, due: now, calling: false, eagerly_until: now + EAGERLY_FOR }
    }

    /// The same run of it, with the settings it is to have now.
    fn runs_with(&mut self, runs: Runs) {
        if self.runs.configuration != runs.configuration {
            self.unsent = Some(runs.configuration.clone());
            self.due = Instant::now();
            self.eagerly_until = self.due + EAGERLY_FOR;
        }
        self.runs = runs;
    }
}

/// Asks plugin `id` how it is, once it has the settings it wasn't sent yet.
async fn call(
    id: PluginId,
    client: Arc<Client>,
    unsent: Option<Configuration>,
) -> (PluginId, Arc<Client>, Result<wrenway_plugin::Status, CallError>) {
    let configured = match unsent {
        Some(configuration) => client.configure(configuration).await,
        None => Ok(()),
    };
    let said = match configured {
        Ok(()) => client.status().await,
        Err(e) => Err(e),
    };
    (id, client, said)
}

/// Waits until something changed, or it is `next`.
pub(super) async fn until(changed: &mut watch::Receiver<u64>, next: Instant) {
    tokio::select! {
        // The engine holds the sender, so it never ends.
        _ = changed.changed() => {}
        () = tokio::time::sleep_until(next) => {}
    }
}

/// Makes `folder` when it isn't there, and empties it: what was being fetched when the core stopped is
/// fetched again.
pub(super) fn emptied(folder: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        match entry.file_type()?.is_dir() {
            true => std::fs::remove_dir_all(entry.path())?,
            false => std::fs::remove_file(entry.path())?,
        }
    }
    Ok(())
}

/// A file beside the store that can't be read or deleted.
fn gone_wrong(e: std::io::Error) -> Error {
    StoreError::new(format!("what a restore brought of the plugins: {e}")).into()
}

/// The plugins area, as the log tells it.
fn said(area: &Area) -> String {
    let run = area.run.iter().map(|run| format!("{} {}", run.id, run.version));
    let erase = area.erase.iter().map(|id| format!("{id} erased"));
    let all: Vec<String> = run.chain(erase).collect();
    if all.is_empty() { "none".into() } else { all.join(", ") }
}
