//! Newer firmware for the adopted switches and access points (#416, ADR 0021): looked up when an
//! owner opens one's sheet and at night, and installed when the owner says so, or at night by itself
//! while the router updates itself ([`super::releases`]).
//!
//! **An upgrade is a job** (`kind` `upgrade_device`), one at a time and never beside an adoption, nor
//! the router's own upgrade: the file is fetched and checked before anything is asked of the device,
//! the device installs it, and it has worked only once the device is back on that version, still takes
//! the password and the identity key the router kept for it, and passes its driver's check. Nothing else
//! signs in to it meanwhile, as while it is adopted ([`Adoptions::running`]).
//!
//! **What the router keeps of the device stays as it is**, its password above all, however it goes. That
//! an upgrade is being installed is kept in the store before the device is asked to, so one that a
//! restart of the router cuts off shows too ([`State::failed_upgrades`](crate::state::State)).

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use tokio::time::Instant;
use wrenway_adoption::{FirmwareTrouble, ModelSpec, firmware_token};

use super::{firmware::upgrading, plugins::emptied, *};
use crate::{
    adoption::{Credentials, Driver, DriverCheckReason, Reach, ReadAuth, Running, Work, http::Connector},
    device_firmware::{self, Found, Makers},
    fetching::Trouble,
    resources::JobStep,
    state::FailedUpgrade,
};

/// How long an owner who opens a sheet waits for what is newer at most: it goes on being looked up.
const FOUND_WITHIN: Duration = Duration::from_secs(5);

/// How long one reading of a device that restarts may take.
const READ_WITHIN: Duration = Duration::from_secs(60);

/// How many times a device back from its upgrade is asked whether it takes the password kept for it,
/// before it is taken at its word: fewer than any of them locks the router out for.
const PASSWORD_TRIES: u32 = 3;

/// The steps of an upgrade, by id and as clients show them.
const FETCH: (&str, &str) = ("fetch", "Fetch the new version");
const INSTALL: (&str, &str) = ("install", "Install it");
const RESTART: (&str, &str) = ("restart", "Wait while it restarts");
const CHECK: (&str, &str) = ("check", "Check it");
const STEPS: [(&str, &str); 4] = [FETCH, INSTALL, RESTART, CHECK];

/// How fast it all goes. Tests have it go faster.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How long what was found of a device lasts, when it is asked for again.
    pub fresh: Duration,
    /// How often a device that restarts is asked whether it is back.
    pub poll: Duration,
    /// How long it may take to be back on its new version: a GS1900 writes its flash for minutes.
    pub back_within: Duration,
    /// How long it must have kept answering on another version, after it went, to be back on that one: one
    /// that writes its flash may miss a question before it restarts.
    pub settled: Duration,
    /// How long after it refused its password it is asked again: it may still be starting.
    pub password_again: Duration,
    /// How long it may take to pass its check once it is back.
    pub check_within: Duration,
}

impl Timing {
    pub const REAL: Timing = Timing {
        fresh: Duration::from_secs(10 * 60),
        poll: Duration::from_secs(5),
        back_within: Duration::from_secs(15 * 60),
        settled: Duration::from_secs(2 * 60),
        password_again: Duration::from_secs(30),
        check_within: Duration::from_secs(2 * 60),
    };
}

/// The engine's side of the makers' firmware: nothing until the core said where it comes from
/// ([`Engine::device_firmware_from`]).
#[derive(Default)]
pub(super) struct DeviceFirmware {
    setup: std::sync::OnceLock<Setup>,
    /// Held while what is newer for a device is looked up, one at a time, so that whoever asks
    /// meanwhile gets the same answer.
    asking: tokio::sync::Mutex<()>,
}

struct Setup {
    makers: Makers,
    /// Where a file is fetched to: emptied before and after.
    cache: PathBuf,
    timing: Timing,
}

/// An adopted device, and all it takes to sign in to it.
struct Adopted {
    id: InfrastructureId,
    hardware_address: String,
    model: String,
    driver: Arc<dyn Driver>,
    spec: ModelSpec,
    reach: Reach,
    creds: Credentials,
    /// Its firmware when last read.
    running: Option<String>,
}

/// Why an upgrade didn't work.
struct Failed {
    why: String,
    /// Whether it reached the device: that version isn't installed by itself again.
    kept: bool,
    /// Whether the device no longer takes what the router kept for it.
    shut_out: Option<ShutOut>,
}

impl Failed {
    fn before(why: impl Into<String>) -> Failed {
        Failed { why: why.into(), kept: false, shut_out: None }
    }

    fn on_it(why: impl Into<String>) -> Failed {
        Failed { why: why.into(), kept: true, shut_out: None }
    }

    /// `failure`, a driver's.
    fn of(failure: &crate::adoption::Failure, kept: bool) -> Failed {
        Failed { why: failure.0.clone(), kept, shut_out: failure.was_refused().then_some(ShutOut::Refused) }
    }
}

impl Engine {
    /// The firmware of adopted devices comes from `makers`, by way of the folder `cache`. Only the first
    /// naming counts; an engine told nothing finds none.
    pub fn device_firmware_from(&self, makers: Makers, cache: PathBuf, timing: Timing) {
        let _ = self.device_firmware.setup.set(Setup { makers, cache, timing });
    }

    /// An owner opened the sheet of `id`: what its maker has newer is looked up, unless it just was, and
    /// shows on it (`status.adoption.upgrade`). Answers the item once that is known, or after
    /// [`FOUND_WITHIN`]; at once for one that isn't adopted, or is offline. Refused for one that doesn't
    /// exist (404).
    pub async fn check_device_firmware(self: &Arc<Self>, id: &InfrastructureId) -> Result<Infrastructure, Error> {
        self.infrastructure_item(id)?;
        if let Ok(device) = self.adopted_device(id)? {
            let engine = self.clone();
            let asked = tokio::spawn(async move { engine.look_up(&device).await });
            let _ = tokio::time::timeout(FOUND_WITHIN, asked).await;
        }
        self.infrastructure_item(id)
    }

    /// The adopted device `id`, online, as the router signs in to it; why not otherwise.
    fn adopted_device(&self, id: &InfrastructureId) -> Result<Result<Adopted, Refusal>, Error> {
        let (state, seen) = {
            let store = self.store();
            let state = store.state()?;
            let seen = store.seen_infrastructure_item(id)?.filter(|seen| !derive::forgot_infrastructure(&state, seen));
            (state, seen.ok_or_else(|| no_infrastructure(id))?)
        };
        let not_adopted = || Refusal::invalid("not_adopted", "The router upgrades only what it adopted.");
        let hardware_address = seen.hardware_address.to_ascii_lowercase();
        let kept = crate::adoption::kept(&state, &self.adoptions(), id, &hardware_address).cloned();
        let trusted = derive::infrastructure_spec(&state, &seen).trusted;
        let (Some(kept), true, false) = (kept, trusted, seen.over_wifi) else { return Ok(Err(not_adopted())) };
        let Some((manifest, spec, driver)) = self.driver_for(seen.model.as_deref()) else {
            return Ok(Err(not_adopted()));
        };
        if manifest.requires_pin && kept.pin.is_none() {
            return Ok(Err(not_adopted()));
        }
        let online = self.online().contains(&seen.hardware_address);
        let Some(at) = seen.address().filter(|_| online) else {
            return Ok(Err(Refusal::invalid("offline", "It is offline.")));
        };
        Ok(Ok(Adopted {
            id: id.clone(),
            model: seen.model.clone().unwrap_or_default(),
            driver,
            spec: spec.clone(),
            reach: Reach { at, connector: Connector::direct(), pin: kept.pin },
            creds: Credentials {
                trusted: true,
                at_factory: false,
                hardware_address: hardware_address.clone(),
                snmp_community: state.snmp_community.clone(),
                admin_password: Some(kept.admin_password),
                held_by_another: false,
            },
            running: self.readings().items.get(id).and_then(|reading| reading.firmware.clone()),
            hardware_address,
        }))
    }

    /// Looks up what its maker has newer for `device`, unless it just was, or the router is at work on it.
    async fn look_up(&self, device: &Adopted) {
        let Some(setup) = self.device_firmware.setup.get() else { return };
        let _asking = self.device_firmware.asking.lock().await;
        let known = {
            let adoptions = self.adoptions();
            if adoptions.running.as_ref().is_some_and(|running| running.item == device.id) {
                return;
            }
            adoptions.firmware.get(&device.id).cloned().unwrap_or_default()
        };
        let running = match &device.running {
            Some(running) => Some(running.clone()),
            // Just adopted, and not read since.
            None => {
                let read = tokio::time::timeout(READ_WITHIN, device.driver.read(&device.reach, &device.creds)).await;
                read.ok().and_then(|read| read.reading).and_then(|reading| reading.firmware)
            }
        };
        let same = running.is_none() || known.running == running;
        if same && !known.unreachable && known.came.is_some_and(|came| came.elapsed() < setup.timing.fresh) {
            return;
        }
        let (reach, creds) = (&device.reach, &device.creds);
        let found = device.driver.firmware_news(reach, creds, &device.model, running.as_deref(), &setup.makers);
        let found = match found.await {
            Ok(news) => {
                Found { running: news.running, newer: news.newer, came: Some(Instant::now()), unreachable: false }
            }
            Err(e) => {
                tracing::warn!("newer firmware for device {} can't be looked up: {e}", device.id);
                let unreachable = matches!(e, FirmwareTrouble::Internet(_));
                match same {
                    true => Found { unreachable, ..known },
                    false => Found { running, unreachable, ..Found::default() },
                }
            }
        };
        self.telling(|engine| {
            engine.adoptions().firmware.insert(device.id.clone(), found);
        })
        .await;
    }

    /// Changes what the router keeps in memory of the devices with `change`, and tells clients.
    async fn telling(&self, change: impl FnOnce(&Engine)) {
        let _conn = self.connection.lock().await;
        let before = self.shown();
        change(self);
        if let (Ok(before), Ok(now)) = (before, self.shown()) {
            self.announce_all(before.changes(now));
        }
    }

    // ---- upgrading one ----

    /// Upgrades the adopted device `id` to `version`, one of those found for it: a job of kind
    /// `upgrade_device`. Refused for one that doesn't exist (404), isn't adopted (422 `not_adopted`) or
    /// is offline (422 `offline`), for a version that isn't out for it, or that the router can't install
    /// (422 `no_such_version`), while another is adopted (409 `adopting`) or upgraded, or the router
    /// itself is (409 `upgrading`), and while no HAL is connected (422 `no_hal`).
    pub async fn upgrade_device(
        self: &Arc<Self>,
        id: &InfrastructureId,
        version: &str,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        let mut device = self.adopted_device(id)??;
        let found = self.adoptions().firmware.get(id).cloned().unwrap_or_default();
        device.running = device.running.or(found.running);
        let found = found.newer.unwrap_or_default();
        let runs = device.running.as_deref().map(firmware_token) == Some(version);
        if runs || !found.iter().any(|release| release.installs && release.version == version) {
            return Err(Refusal::invalid("no_such_version", format!("There is no {version} to install on it.")).into());
        }
        self.start_device_upgrade(device, version, by).await
    }

    async fn start_device_upgrade(
        self: &Arc<Self>,
        device: Adopted,
        version: &str,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        let at = self.time_at_home().await.ok_or_else(|| no_hal("it can't upgrade a device"))?.timestamp();
        let _conn = self.connection.lock().await;
        if self.upgrading.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(upgrading().into());
        }
        let before = self.shown()?;
        let asked = by.as_ref().map_or("by itself".into(), |by| format!("as {} asked", by.account));
        let job = {
            let mut adoptions = self.adoptions();
            if let Some(running) = adoptions.running.clone() {
                drop(adoptions);
                return Err(self.at_work(&running)?.into());
            }
            let mut jobs = self.held_jobs();
            let job = jobs.start(JobKind::UpgradeDevice, STEPS.len() as u32, by, at);
            let held = jobs.list.iter_mut().find(|j| j.id == job.id).expect("just started");
            held.status.item = Some(device.id.clone());
            held.status.version = Some(version.into());
            held.status.steps = STEPS
                .iter()
                .map(|(id, label)| JobStep { id: id.to_string(), label: label.to_string(), found_done: false })
                .collect();
            let job = held.clone();
            drop(jobs);
            adoptions.running = Some(Running { item: device.id.clone(), job: job.id.clone(), what: Work::Upgrades });
            job
        };
        let from = device.running.as_deref().map_or("an unknown version", firmware_token);
        tracing::warn!("upgrading device {} at {} from {from} to {version}, {asked}", device.id, device.reach.at);
        self.announce(Changed::Job(job.clone()));
        self.announce_all(before.changes(self.shown()?));
        tokio::spawn(self.clone().run_device_upgrade(job.id.clone(), device, version.to_string()));
        Ok(job)
    }

    async fn run_device_upgrade(self: Arc<Self>, job: JobId, device: Adopted, version: String) {
        let setup = self.device_firmware.setup.get().expect("a version comes from somewhere");
        let ended = self.upgrade_steps(setup, &job, &device, &version).await;
        if let Err(e) = emptied(&setup.cache) {
            tracing::warn!("{}: {e}", setup.cache.display());
        }
        let id = &device.id;
        let kept = match &ended {
            Ok(_) => self.keep_failed_upgrade(&device.hardware_address, None),
            Err(failed) if failed.kept => {
                let failed = FailedUpgrade { version: version.clone(), why: Some(failed.why.clone()) };
                self.keep_failed_upgrade(&device.hardware_address, Some(failed))
            }
            // Nothing was asked of it: what is kept is of a try before.
            Err(_) => Ok(()),
        };
        if let Err(e) = kept {
            tracing::error!("how the upgrade of device {id} went couldn't be kept: {e}");
        }
        let error = ended.as_ref().err().map(|failed| device_firmware::failure(&version, &failed.why));
        match &error {
            None => tracing::warn!("device {id} runs {version}, with the settings and the password it had"),
            Some(error) => tracing::error!("device {id}: {error}"),
        }
        self.telling(|engine| {
            {
                let mut adoptions = engine.adoptions();
                adoptions.running = None;
                adoptions.upgraded.insert(id.clone(), (job.clone(), error.clone()));
                if let Ok(running) = &ended {
                    if let Some(found) = adoptions.firmware.get_mut(id) {
                        found.running = Some(running.clone());
                        let newer = found.newer.iter_mut();
                        newer.for_each(|newer| {
                            let past = newer.iter().position(|r| r.version == version).map_or(0, |at| at + 1);
                            newer.drain(..past);
                        });
                    }
                    if engine.catalog().ports_support(Some(&device.model)) == wrenway_adoption::PortsSupport::Follows {
                        adoptions.follow_again.insert(id.clone());
                    }
                }
            }
            if let Ok(running) = &ended
                && let Some(reading) = engine.readings().items.get_mut(id)
            {
                reading.firmware = Some(running.clone());
            }
            if let Err(Failed { shut_out: Some(why), .. }) = &ended {
                engine.shut_out(id, &device.hardware_address, *why);
            }
        })
        .await;
        self.change_job(&job, |status| {
            status.state = if error.is_some() { JobState::Failed } else { JobState::Done };
            status.error = error;
            true
        });
        if ended.is_ok()
            && let Err(e) = self.check(id).await
        {
            tracing::warn!("device {id} couldn't be checked after its upgrade: {e}");
        }
        self.wifi_changed.notify_one();
        self.ports_changed();
        self.read_soon();
        self.updates_changed();
    }

    /// Upgrades `device` to `version`, and gives its firmware then, as it tells it.
    async fn upgrade_steps(
        &self,
        setup: &Setup,
        job: &JobId,
        device: &Adopted,
        version: &str,
    ) -> Result<String, Failed> {
        let begins = |step: (&str, &str)| {
            tracing::info!("upgrading device {}: {}", device.id, step.1.to_lowercase());
            self.change_job(job, |status| {
                status.progress.done = STEPS.iter().position(|s| *s == step).unwrap_or(0) as u32;
                status.step = Some(step.0.into());
                status.step_label = Some(step.1.into());
                true
            });
        };
        let Adopted { driver, creds, reach, .. } = device;
        begins(FETCH);
        let file = driver.firmware_file(reach, creds, &device.model, version, &setup.makers).await;
        let file = file.map_err(|e| match e {
            FirmwareTrouble::Internet(e) => {
                tracing::warn!("{version} for device {}: {e}", device.id);
                Failed::before("its file couldn't be fetched from the internet")
            }
            FirmwareTrouble::NoFile(why) => Failed::before(why),
            FirmwareTrouble::Device(why) => Failed::of(&why, false),
        })?;
        emptied(&setup.cache).map_err(|e| Failed::before(format!("the router's disk failed: {e}")))?;
        let to = setup.cache.join("firmware");
        setup.makers.file(&file, &to, |_| {}).await.map_err(|e| {
            tracing::warn!("{version} for device {}: {e}", device.id);
            Failed::before(match e {
                Trouble::Unreachable(_) => "its file couldn't be fetched from the internet",
                Trouble::Refused(_) | Trouble::TooNew(_) => "its file is damaged",
                Trouble::Failed(_) => "there isn't enough room on the router's disk",
            })
        })?;

        begins(INSTALL);
        // Whatever signed in to it before this began is let finish.
        drop(self.one_at_a_time(&device.id).lock().await);
        drop(self.following.lock().await);
        drop(self.setting_wifi.lock().await);
        let unfinished = FailedUpgrade { version: version.into(), why: None };
        self.keep_failed_upgrade(&device.hardware_address, Some(unfinished))
            .map_err(|e| Failed::before(format!("the router's settings couldn't be saved: {e}")))?;
        driver.install_firmware(reach, creds, &to).await.map_err(|e| Failed::of(&e, true))?;

        begins(RESTART);
        let (at, running) = self.back(setup, device, version).await?;

        begins(CHECK);
        let reach = Reach { at, ..reach.clone() };
        let until = Instant::now() + setup.timing.check_within;
        loop {
            let why = match driver.check(&reach, creds).await {
                Ok(()) => return Ok(running),
                Err(failed) => failed,
            };
            let shut_out = match why.reason {
                DriverCheckReason::Password => Some(ShutOut::Refused),
                DriverCheckReason::Pin => Some(ShutOut::OtherKey),
                _ => None,
            };
            if shut_out.is_some() || Instant::now() >= until {
                let why = format!("it runs it, but didn't pass its check: {}", why.why);
                return Err(Failed { shut_out, ..Failed::on_it(why) });
            }
            tokio::time::sleep(setup.timing.poll).await;
        }
    }

    /// Waits until `device` is back on `version`: where it answers, and its firmware as it tells it.
    async fn back(
        &self,
        setup: &Setup,
        device: &Adopted,
        version: &str,
    ) -> Result<(std::net::Ipv4Addr, String), Failed> {
        let until = Instant::now() + setup.timing.back_within;
        let (mut gone, mut refusals) = (false, 0);
        // Since when it has answered on another version, after it went.
        let mut other: Option<Instant> = None;
        loop {
            tokio::time::sleep(setup.timing.poll).await;
            // Its lease may have changed.
            let seen = self.store().seen_infrastructure_item(&device.id).ok().flatten();
            let at = seen.and_then(|seen| seen.address()).unwrap_or(device.reach.at);
            let reach = Reach { at, ..device.reach.clone() };
            let read = tokio::time::timeout(READ_WITHIN, device.driver.read(&reach, &device.creds)).await;
            let read = read.unwrap_or_else(|_| crate::adoption::DriverRead::no_answer("it took too long"));
            let runs = read.reading.and_then(|reading| reading.firmware);
            let shut_out = match read.auth {
                ReadAuth::Own => match runs {
                    Some(runs) if firmware_token(&runs) == version => return Ok((at, runs)),
                    Some(runs) if gone => {
                        if other.get_or_insert_with(Instant::now).elapsed() >= setup.timing.settled {
                            return Err(Failed::on_it(format!("it is back on {}", firmware_token(&runs))));
                        }
                        None
                    }
                    // Not gone down yet.
                    _ => None,
                },
                ReadAuth::NoAnswer(_) => {
                    (gone, other) = (true, None);
                    None
                }
                ReadAuth::Refused(_) | ReadAuth::Factory => Some(ShutOut::Refused),
                ReadAuth::OtherPin => Some(ShutOut::OtherKey),
            };
            if let Some(shut_out) = shut_out {
                refusals += 1;
                if refusals == PASSWORD_TRIES {
                    let why = match shut_out {
                        ShutOut::Refused => "it no longer takes the password the router gave it",
                        ShutOut::OtherKey => "it shows another identity key than before",
                    };
                    return Err(Failed { shut_out: Some(shut_out), ..Failed::on_it(why) });
                }
                tokio::time::sleep(setup.timing.password_again).await;
            }
            if Instant::now() >= until {
                return Err(Failed::on_it(if gone { "it didn't come back" } else { "it didn't restart" }));
            }
        }
    }

    /// Keeps that the last upgrade of the device at `hardware_address` failed, or none did.
    fn keep_failed_upgrade(&self, hardware_address: &str, failed: Option<FailedUpgrade>) -> Result<(), Error> {
        let mut store = self.store();
        let mut state = store.state()?;
        let before = match failed.clone() {
            Some(failed) => state.failed_upgrades.insert(hardware_address.to_string(), failed),
            None => state.failed_upgrades.remove(hardware_address),
        };
        if before != failed {
            store.save_state(&state)?;
        }
        Ok(())
    }

    // ---- by itself ----

    /// Begins the upgrade of the next adopted device that has a newer version for the router's ring, the
    /// farthest from the router first, so that none is cut off by another's on its way; whether it began
    /// one. `tried` are the ones looked at tonight: each once, and none after one that failed.
    pub(super) async fn upgrades_a_device(
        self: &Arc<Self>,
        state: &state::State,
        tried: &mut BTreeMap<InfrastructureId, Option<JobId>>,
        now: jiff::Timestamp,
    ) -> Result<bool, Error> {
        if self.device_firmware.setup.get().is_none() {
            return Ok(false);
        }
        let failed = |id: &InfrastructureId, job: &JobId| {
            self.adoptions().upgraded.get(id).is_some_and(|(ended, why)| ended == job && why.is_some())
        };
        // One that failed before the device was asked anything says nothing of the next one.
        let kept = self.store().state()?.failed_upgrades;
        if tried.iter().any(|(id, job)| {
            job.as_ref().is_some_and(|job| failed(id, job))
                && self.hardware_address_of(id).is_some_and(|a| kept.contains_key(&a))
        }) {
            return Ok(false);
        }
        for id in self.farthest_first(state)? {
            if tried.contains_key(&id) {
                continue;
            }
            tried.insert(id.clone(), None);
            let Ok(mut device) = self.adopted_device(&id)? else { continue };
            self.look_up(&device).await;
            let Some(found) = self.adoptions().firmware.get(&id).cloned() else { continue };
            let Some(newer) = found.newer else { continue };
            device.running = found.running.or(device.running);
            let failed = self.failed_on(&device.model)?;
            let (ring, spec) = (state.firmware.ring, Some(&device.spec));
            let Some(release) = device_firmware::takes_by_itself(&newer, ring, spec, &failed, now) else { continue };
            let version = release.version.clone();
            let job = self.start_device_upgrade(device, &version, None).await?;
            tried.insert(id, Some(job.id));
            return Ok(true);
        }
        Ok(false)
    }

    /// Every switch and access point the router adopted, the farthest from it first.
    fn farthest_first(&self, state: &state::State) -> Result<Vec<InfrastructureId>, Error> {
        let (devices, infrastructure) = {
            let store = self.store();
            (store.seen_devices()?, store.seen_infrastructure()?)
        };
        let wiring = self.wiring_in(state, &devices, &infrastructure);
        let known = derive::known_infrastructure(state, &infrastructure);
        let adopted = known.iter().filter(|s| crate::adoption::adopted(state, &s.id, &s.hardware_address).is_some());
        let mut ids: Vec<InfrastructureId> = adopted.map(|seen| seen.id.clone()).collect();
        ids.sort_by_key(|id| std::cmp::Reverse(super::following::depth(&wiring, id)));
        Ok(ids)
    }

    fn hardware_address_of(&self, id: &InfrastructureId) -> Option<String> {
        let seen = self.store().seen_infrastructure_item(id).ok().flatten()?;
        Some(seen.hardware_address.to_ascii_lowercase())
    }

    /// The versions that failed on a device of `model`: none of them is installed by itself again.
    fn failed_on(&self, model: &str) -> Result<Vec<String>, Error> {
        let (state, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let readings = self.readings();
        let versions = infrastructure.iter().filter(|seen| seen.model.as_deref() == Some(model)).filter_map(|seen| {
            let failed = state.failed_upgrades.get(&seen.hardware_address.to_ascii_lowercase())?;
            // One the router restarted in the middle of has worked, once it runs it.
            let runs = readings.items.get(&seen.id).and_then(|r| r.firmware.as_deref()).map(firmware_token);
            (failed.why.is_some() || runs != Some(&failed.version)).then(|| failed.version.clone())
        });
        Ok(versions.collect())
    }
}
