//! The project's releases of Wrenway (`docs/design/upgrades.md`): the router looks for a new one when an
//! owner opens Settings and as it updates itself, fetches it, and updates itself, its plugins and the
//! switches and access points it adopted ([`super::device_firmware`]) by itself while the owner lets it.
//!
//! **At the time of day the owner chose**, 03:00 unless they did, and for two hours from it
//! ([`crate::releases::began`]), by the clocks at home: what is called the night here, whenever it is.
//! One thing at a time, the plugins first, each on its trial before the next, then the adopted devices,
//! and the router itself last. Nothing begins while anything else is under way: a confirm window, a job,
//! a trial. What couldn't be fetched is tried again the same night. The task keeps nothing that matters,
//! so it may stop anywhere and start again.

use std::{path::PathBuf, time::Duration};

use tokio::{
    sync::{oneshot, watch},
    time::Instant,
};
use wrenway_hal::Firmware as Told;
use wrenway_upgrade_file::compare;

use super::{
    firmware::{may_upgrade, no_such_file, refused_by_hal, upgrading},
    plugins::{emptied, until},
    *,
};
use crate::{
    releases::{self, Newest, Source, Timing, Trouble},
    resources::{self, Compared, Moment},
    state::{FirmwareSpec, FirmwareSpecPatch, PluginId, PluginVersion, TimeOfDay, TimeZoneSpecPatch},
};

/// How long an owner who opens Settings waits for the list at most: it goes on being fetched after that
/// (as for the plugins').
const LIST_WITHIN: Duration = Duration::from_secs(5);

/// The longest the task sleeps: the clock at home may have moved meanwhile.
const FAR: Duration = Duration::from_secs(3600);

/// What the id of a release begins with, before its version: no file on a stick has such an id.
const RELEASE: &str = "release:";

/// The share of an upgrade's percent that fetching it takes.
const FETCHED: u32 = 50;

/// The engine's side of the releases.
pub(super) struct Releases {
    known: Mutex<Known>,
    /// Held while the list is fetched, so that whoever asks meanwhile gets the same answer.
    asking: tokio::sync::Mutex<()>,
    /// Stops the download running, while one is.
    fetching: Mutex<Option<oneshot::Sender<()>>>,
    /// Counts what may have changed something for the task: the setting, the clock.
    changed: watch::Sender<u64>,
    /// Where they come from, and how fast it all goes, once the core said ([`Engine::upgrades_from`]).
    setup: std::sync::OnceLock<Setup>,
}

struct Setup {
    source: Source,
    /// Where an upgrade file is fetched to: emptied as the task starts.
    cache: PathBuf,
    timing: Timing,
}

/// What is known of the releases since the core started.
#[derive(Default, Clone)]
struct Known {
    releases: Arc<Vec<releases::Release>>,
    /// When the list last came: by the core's own timer, and by the HAL's clock.
    came: Option<(Instant, Option<jiff::Timestamp>)>,
    /// Whether it couldn't be fetched the last time.
    unreachable: bool,
}

/// What was done this night.
#[derive(Default)]
struct Night {
    /// Which night it is, by when it began: no other's tries count.
    began: Option<Zoned>,
    /// The time of day it goes by, and the time zone that is told in, as last looked at.
    by: Option<(TimeOfDay, Option<String>)>,
    /// Whether the plugins' list was asked for.
    asked: bool,
    /// Whether the releases' list came.
    listed: bool,
    /// The plugin updates begun, each tried once a night.
    plugins: BTreeSet<(PluginId, PluginVersion)>,
    /// The adopted devices looked at (#416), each once, with the job of its upgrade, if one began.
    devices: BTreeMap<InfrastructureId, Option<JobId>>,
    /// The upgrade begun last, by its job.
    upgrade: Option<JobId>,
    /// Whether one was written, or an owner cancelled it, or they only just chose a time that is now: there
    /// is no other tonight.
    enough: bool,
    /// How long the last try waited, and when the next is.
    later: Option<(Duration, Instant)>,
}

impl Night {
    /// Something couldn't be fetched, or didn't work: it is tried again `again` later, ever later.
    fn failed(&mut self, again: (Duration, Duration)) {
        let waits = self.later.map_or(again.0, |(waited, _)| (waited * 2).min(again.1));
        self.later = Some((waits, Instant::now() + waits));
    }
}

impl Default for Releases {
    fn default() -> Self {
        Releases {
            known: Mutex::default(),
            asking: tokio::sync::Mutex::default(),
            fetching: Mutex::default(),
            changed: watch::channel(0).0,
            setup: std::sync::OnceLock::new(),
        }
    }
}

impl Engine {
    /// New versions come from `source`, by way of the folder `cache`. Only the first naming counts; an
    /// engine told nothing finds none.
    pub fn upgrades_from(&self, source: Source, cache: PathBuf, timing: Timing) {
        let _ = self.releases.setup.set(Setup { source, cache, timing });
    }

    /// Changes which releases the router follows, or whether or when it updates itself. It is saved the one way
    /// every change is ([`Engine::make`]), a revision from Activate on. Only the root account may (401
    /// `not_signed_in`, 403 `root_only`).
    pub async fn update_firmware(&self, patch: &FirmwareSpecPatch, by: Option<Author>) -> Result<Firmware, Error> {
        the_root(by.clone(), "change how the router updates")?;
        self.write(Operation::UpdateFirmware { spec: patch.clone() }, by, None, |_, _, _| Ok(())).await?;
        self.firmware().await
    }

    /// The time zone the appliance tells the time of day in, and those there are.
    pub fn time_zone(&self) -> Result<resources::TimeZone, Error> {
        let zones = state::time_zones().to_vec();
        Ok(resources::TimeZone {
            spec: self.store().state()?.time_zone_spec(),
            status: resources::TimeZoneStatus { zones },
        })
    }

    /// Changes the time zone, as [`Engine::update_firmware`] changes how the router updates: clients hear of
    /// every schedule and access group that it changes. Refused (422 `unknown_time_zone`) when the time zone
    /// database doesn't know it.
    pub async fn update_time_zone(
        &self,
        patch: &TimeZoneSpecPatch,
        by: Option<Author>,
    ) -> Result<resources::TimeZone, Error> {
        the_root(by.clone(), "change the time zone")?;
        self.write(Operation::UpdateTimeZone { spec: patch.clone() }, by, None, |_, _, _| Ok(())).await?;
        self.time_zone()
    }

    /// An owner opened Settings: the list of the releases is fetched, unless it just was. Answers once it
    /// came or didn't, or after [`LIST_WITHIN`], what [`Engine::firmware`] does.
    pub async fn check_firmware(self: &Arc<Self>) -> Result<Firmware, Error> {
        if self.told_firmware("it can't look for a new version").await?.upgradeable {
            let engine = self.clone();
            let asked = tokio::spawn(async move { engine.ask_for_releases().await });
            let _ = tokio::time::timeout(LIST_WITHIN, asked).await;
        }
        self.firmware().await
    }

    /// What is known of the releases, for a box that `told` this of itself; `None` for one that takes no
    /// upgrades.
    pub(super) fn releases_for(&self, told: &Told, spec: &FirmwareSpec) -> Option<resources::Releases> {
        if !told.upgradeable || self.releases.setup.get().is_none() {
            return None;
        }
        let known = lock(&self.releases.known).clone();
        let newest = releases::newest(&known.releases, spec.ring, &told.takes).map(|newest| resources::Release {
            id: format!("{RELEASE}{}", newest.version),
            compared: match compare(&newest.version, &told.version) {
                std::cmp::Ordering::Greater => Compared::Newer,
                std::cmp::Ordering::Equal => Compared::Running,
                std::cmp::Ordering::Less => Compared::Older,
            },
            version: newest.version,
            published_at: newest.published_at,
        });
        let checked_at = known.came.and_then(|(_, at)| at).map(|at| Moment(self.in_the_time_zone(at)));
        Some(resources::Releases { newest, checked_at, unreachable: known.unreachable })
    }

    /// Fetches the list of the releases, unless it just came.
    async fn ask_for_releases(&self) {
        let Some(setup) = self.releases.setup.get() else { return };
        let _asking = self.releases.asking.lock().await;
        if lock(&self.releases.known).came.is_some_and(|(came, _)| came.elapsed() < setup.timing.fresh) {
            return;
        }
        let listed = setup.source.list(setup.timing.stalled).await;
        let at = self.time_at_home().await.map(|now| now.timestamp());
        let mut known = lock(&self.releases.known);
        match listed {
            Ok(releases) => {
                *known = Known { releases: Arc::new(releases), came: Some((Instant::now(), at)), unreachable: false };
            }
            Err(e) => {
                tracing::warn!("the releases can't be had: {e}");
                known.unreachable = true;
            }
        }
    }

    /// The time at home now, by a fresh reading of the HAL's clock, or else the last.
    pub(super) async fn time_at_home(&self) -> Option<Zoned> {
        let fresh = {
            let conn = self.connection.lock().await;
            self.read_clock(&conn).await
        };
        fresh.map(|reading| reading.now).or_else(|| self.now())
    }

    // ---- upgrading to one ----

    /// The release that `file` names, when it names one ([`resources::Release::id`]): the newest of the ring, newer
    /// than the version running. Refused (422 `no_such_file`) when it isn't any more.
    pub(super) fn release_named(&self, told: &Told, file: &str) -> Result<Option<Newest>, Error> {
        let Some(version) = file.strip_prefix(RELEASE) else { return Ok(None) };
        let ring = self.store().state()?.firmware.ring;
        let releases = lock(&self.releases.known).releases.clone();
        let newest = releases::newest(&releases, ring, &told.takes);
        let offered = newest.filter(|newest| newest.version == version && compare(version, &told.version).is_gt());
        offered.map(Some).ok_or_else(|| no_such_file(file).into())
    }

    /// Upgrades the box to `newest`: a job, which fetches its file and then has the HAL write it, as
    /// [`Engine::upgrade`] does one on a stick. `by` is the owner who asked, or nobody.
    pub(super) async fn upgrade_to_release(
        self: &Arc<Self>,
        newest: Newest,
        told: &Told,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        may_upgrade(told)?;
        let at = self.time_at_home().await.ok_or_else(|| no_hal("it can't upgrade"))?.timestamp();
        if self.upgrading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(upgrading().into());
        }
        self.upgrade_cancelled.store(false, std::sync::atomic::Ordering::SeqCst);
        let asked = by.as_ref().map_or("by itself".into(), |by| format!("as {} asked", by.account));
        tracing::warn!("upgrading from {} to the release {}, {asked}", told.version, newest.version);
        let (stop, stopped) = oneshot::channel();
        *lock(&self.releases.fetching) = Some(stop);
        let job = self.upgrade_job(&newest.version, by, at, 0);
        tokio::spawn(self.clone().run_release_upgrade(job.id.clone(), newest, told.takes.clone(), stopped));
        Ok(job)
    }

    /// Stops the download of an upgrade; whether one was running.
    pub(super) fn stop_fetching(&self) -> bool {
        let stop = lock(&self.releases.fetching).take();
        // The upgrade that let go of its end is over.
        stop.is_some_and(|stop| stop.send(()).is_ok())
    }

    /// Fetches `newest` for job `id`, and has the HAL write it.
    async fn run_release_upgrade(
        self: Arc<Self>,
        id: JobId,
        newest: Newest,
        takes: String,
        mut stopped: oneshot::Receiver<()>,
    ) {
        let setup = self.releases.setup.get().expect("a release comes from somewhere");
        let progress = |percent: u32| {
            self.change_job(&id, |status| {
                let done = percent * FETCHED / 100;
                std::mem::replace(&mut status.progress.done, done) != done
            });
        };
        let fetched = tokio::select! {
            fetched = setup.source.file(&newest, &takes, &setup.cache, setup.timing.stalled, progress) => fetched,
            _ = &mut stopped => return self.end_fetching(setup, &id, None),
        };
        let file = match fetched {
            Ok(file) => file,
            Err(e) => {
                tracing::error!("{} couldn't be fetched: {e}", newest.version);
                let why = match e {
                    Trouble::Unreachable(_) => "The new version couldn't be fetched from the internet.",
                    Trouble::Refused(_) | Trouble::TooNew(_) => "The new version's file is damaged.",
                    Trouble::Failed(_) => "There isn't enough room on the router's disk.",
                };
                return self.end_fetching(setup, &id, Some(why.into()));
            }
        };
        tracing::info!("{} is here", newest.version);
        let hal = self.connection.lock().await.hal.clone();
        let written = match hal {
            Some(hal) => super::firmware::begins_writing(&*hal, &file.to_string_lossy()).await,
            None => Err(HalError::Unreachable("no HAL is connected".into())),
        };
        let (written, percent) = match written {
            Ok(written) => written,
            Err(e) => {
                let why = match refused_by_hal(e, "it can't upgrade") {
                    Error::Refused(refusal) => refusal.message().to_owned(),
                    e => e.to_string(),
                };
                return self.end_fetching(setup, &id, Some(why));
            }
        };
        // From here on Cancel is the HAL's to do. One that came just before is handed on.
        let cancelled = lock(&self.releases.fetching).take().is_none();
        if cancelled {
            self.upgrade_cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
            let hal = self.connection.lock().await.hal.clone();
            if let Some(hal) = hal
                && let Err(e) = hal.cancel_upgrade().await
            {
                tracing::warn!("the upgrade can't be cancelled any more: {e}");
            }
        }
        self.clone().run_upgrade(id, written, percent, FETCHED).await;
        let _ = std::fs::remove_file(file);
    }

    /// Ends the upgrade of job `id`, of which the HAL has written nothing: failed, for `why`, or cancelled.
    fn end_fetching(&self, setup: &Setup, id: &JobId, why: Option<String>) {
        lock(&self.releases.fetching).take();
        if let Err(e) = emptied(&setup.cache) {
            tracing::warn!("{}: {e}", setup.cache.display());
        }
        self.end_upgrade(id, why.map(Err).unwrap_or(Ok(JobState::Cancelled)));
    }

    // ---- by itself ----

    /// Something changed that may matter to the task: the setting, or the clock.
    pub(super) fn updates_changed(&self) {
        self.releases.changed.send_modify(|count| *count += 1);
    }

    /// Keeps the router and its plugins up to date by itself, at the time chosen, for as long as the core runs.
    pub async fn keep_up_to_date(self: Arc<Self>) {
        let Some(setup) = self.releases.setup.get() else { return std::future::pending().await };
        if !self.upgrading.load(std::sync::atomic::Ordering::SeqCst)
            && let Err(e) = emptied(&setup.cache)
        {
            tracing::error!("new versions can't be fetched: {}: {e}", setup.cache.display());
        }
        let mut changed = self.releases.changed.subscribe();
        let mut night = Night::default();
        loop {
            changed.borrow_and_update();
            let wait = self.look_at_night(setup, &mut night).await.unwrap_or_else(|e| {
                tracing::warn!("the router can't update itself now: {e}");
                setup.timing.look_every
            });
            until(&mut changed, Instant::now() + wait).await;
        }
    }

    /// Begins the next update, if it is time for one, and says when to look again at the latest.
    async fn look_at_night(self: &Arc<Self>, setup: &Setup, night: &mut Night) -> Result<Duration, Error> {
        let state = self.store().state()?;
        if !state.activated || !state.firmware.automatic || self.runs_live() {
            return Ok(FAR);
        }
        let look = setup.timing.look_every;
        let Some(now) = self.time_at_home().await else { return Ok(look) };
        let time = state.firmware.time;
        let by = Some((time, state.time_zone.clone()));
        let before = std::mem::replace(&mut night.by, by.clone());
        let Some(began) = releases::began(&now, time) else { return Ok(releases::until(&now, time).min(FAR)) };
        if night.began.as_ref() != Some(&began) {
            // The owner chose the time or the time zone just now: it counts from the next time it comes, so
            // the router doesn't restart as they choose.
            let enough = before.is_some() && before != by;
            *night = Night { began: Some(began), by, enough, ..Night::default() };
        }
        let ended = night.upgrade.take().and_then(|id| Some((self.job(&id).ok()?.status.state, id)));
        match ended {
            Some((JobState::Running, id)) => night.upgrade = Some(id),
            Some((JobState::Failed, _)) => night.failed(setup.timing.again),
            // Written, the box restarts into it.
            Some((JobState::Done | JobState::Cancelled, _)) => night.enough = true,
            None => {}
        }
        if night.enough {
            return Ok(FAR);
        }
        if let Some((_, at)) = night.later
            && at > Instant::now()
        {
            return Ok(at.duration_since(Instant::now()));
        }
        // On a phone's data only until the internet cable works again: it can wait.
        if self.is_busy()? || mobile::is_a_fallback(&state, self.ports().as_ref()) {
            return Ok(look);
        }
        let told = self.told_firmware("it can't update itself").await?;
        if told.trial {
            return Ok(look);
        }
        if !night.asked {
            night.asked = true;
            if !state.plugins.is_empty()
                && let Err(e) = self.check_plugins().await
            {
                tracing::debug!("the plugins aren't updated: {e}");
            }
        }
        if self.updates_a_plugin(&state, night)?
            || self.upgrades_a_device(&state, &mut night.devices, now.timestamp()).await?
            || !told.upgradeable
        {
            return Ok(look);
        }
        if !night.listed {
            self.ask_for_releases().await;
        }
        let known = lock(&self.releases.known).clone();
        night.listed = !known.unreachable;
        if known.unreachable {
            night.failed(setup.timing.again);
            return Ok(look);
        }
        let ring = state.firmware.ring;
        let newest = releases::newest(&known.releases, ring, &told.takes)
            .filter(|newest| releases::takes_by_itself(newest, ring, &told.version, &told.withheld, now.timestamp()));
        if let Some(newest) = newest {
            night.upgrade = Some(self.upgrade_to_release(newest, &told, None).await?.id);
        }
        Ok(look)
    }

    /// Whether anything is under way that an update would cut off, or be mixed up with: a confirm window, a
    /// job, a plugin on its way or on trial.
    fn is_busy(&self) -> Result<bool, Error> {
        let window = self.store().window()?.is_some();
        let job = self.held_jobs().list.iter().any(|job| job.status.state == JobState::Running);
        let live = self.live_plugins();
        Ok(window || job || !live.updates.is_empty() || !live.fetches.is_empty())
    }

    /// Begins the update of the next plugin that has one it didn't try tonight; whether there was one.
    fn updates_a_plugin(&self, state: &state::State, night: &mut Night) -> Result<bool, Error> {
        let known = self.known_plugins()?;
        for id in state.plugins.keys() {
            // Refused, there is nothing newer, or it isn't for now.
            let Ok(Some(version)) = known.may_update(state, id) else { continue };
            if night.plugins.insert((id.clone(), version.clone())) {
                tracing::info!("plugin {id} is updated to {version}, by itself");
                self.start_plugin_update(id, version);
                return Ok(true);
            }
        }
        Ok(false)
    }
}
