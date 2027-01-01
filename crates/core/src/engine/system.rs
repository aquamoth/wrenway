//! The appliance itself: restarting, the factory reset, the recovery, installing from the stick, and
//! the configuration file downloaded and restored.

use super::*;
use crate::backup::{self, Scratch};

impl Engine {
    /// Restarts the box, keeping everything: the HAL reboots it, which stops the core too, and the
    /// box starts again with all that is in the store. It is no change to the state, so it is no
    /// revision: History doesn't list it. Refused from nobody signed in, and while no HAL is
    /// connected.
    pub async fn restart(&self, by: Option<Author>) -> Result<(), Error> {
        let by = by.ok_or_else(Refusal::not_signed_in)?;
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't restart"))?;
        tracing::warn!("restarting the box, as {} asked", by.account);
        hal.reboot().await?;
        Ok(())
    }

    /// Starts a factory reset, once `password` is the admin password, typed again: from now on it is
    /// under way, even across a power cut (see [`crate::factory_reset`]), and the core stops serving to
    /// finish it ([`Engine::factory_reset_asked`]). A wrong password is refused, as at sign-in, and
    /// so is any before the admin password is saved. It is no revision: History is erased with
    /// everything else.
    pub async fn factory_reset(&self, password: &str) -> Result<(), Error> {
        let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
        let Some(hash) = hash else {
            return Err(Refusal::wrong_password().into());
        };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        self.begin_factory_reset("with the admin password")
    }

    /// Starts a factory reset without the password, the last resort for an owner who forgot it, once
    /// the recovery is open to `caller`, the device asking ([`Engine::recovery_open`]): it is alone
    /// with the box, soon after the box booted. From then on it goes as with the password: under
    /// way even across a power cut, and the box powers off once it is done. Refused (422
    /// `not_alone`) while the recovery isn't open to that device. It is no revision either.
    pub async fn factory_reset_alone(&self, caller: Option<&DeviceId>) -> Result<(), Error> {
        if !self.recovery_open(caller).await? {
            return Err(Refusal::invalid(
                "not_alone",
                "A factory reset without the password needs this device alone with the router, within 10 minutes \
                 of starting it: unplug everything else, restart the router, and connect only this device by \
                 cable.",
            )
            .into());
        }
        self.begin_factory_reset("without the password, from the one device alone with the box")
    }

    /// Begins the factory reset: its marker is written, so it is finished even after a power cut, and
    /// the core stops serving to finish it ([`Engine::factory_reset_asked`]). `how` says how it was
    /// asked for, in the journal.
    pub(super) fn begin_factory_reset(&self, how: &str) -> Result<(), Error> {
        if let Some(files) = self.files.get() {
            files.begin().map_err(|e| StoreError::new(format!("the factory reset couldn't begin: {e}")))?;
        }
        tracing::warn!("a factory reset was asked for, {how}");
        self.factory_reset.send_replace(true);
        Ok(())
    }

    /// Whether the recovery is open to `caller`, the device a request comes from: the box booted
    /// less than 10 minutes ago, and the HAL has heard that device, and nothing else, for a minute at
    /// least, on its ports
    /// ([`recovery::alone`]). The HAL's clock is read afresh, so the ten minutes
    /// are the box's own, to the moment. `false` from no device the core can tell, while no HAL is
    /// connected, and when its clock can't be read: the recovery opens only on proof.
    pub async fn recovery_open(&self, caller: Option<&DeviceId>) -> Result<bool, Error> {
        let Some(caller) = caller else { return Ok(false) };
        let Some(hal) = self.connection.lock().await.hal.clone() else { return Ok(false) };
        let since_boot = match hal.now().await {
            Ok(reading) => reading.since_boot(),
            Err(e) => {
                tracing::warn!("the HAL's clock couldn't be read, so the recovery stays closed: {e}");
                return Ok(false);
            }
        };
        let store = self.store();
        let state = store.state()?;
        let ports = self.ports().clone().unwrap_or_default();
        let Some(admitted) = recovery::alone(&state, &ports, Some(since_boot)) else { return Ok(false) };
        let device = derive::known_device(&state, &store.seen_devices()?, caller);
        Ok(device.is_some_and(|device| device.hardware_addresses.contains(&admitted)))
    }

    /// Resolves once a factory reset was asked for ([`Engine::factory_reset`]).
    pub async fn factory_reset_asked(&self) {
        let mut asked = self.factory_reset.subscribe();
        let _ = asked.wait_for(|asked| *asked).await;
    }

    // ---- installing onto the box's disk, from the install stick ----

    /// The appliance itself, as `GET /system` answers it: the version it runs, as the HAL tells it
    /// ([`Engine::running_version`]), whether the box runs live, and then the
    /// disks it may be installed onto, named ([`crate::disks`]), as the HAL lists them now: none
    /// while no HAL is connected, or while it can't list them. And whether it takes plugins.
    pub async fn system(&self) -> System {
        let live = self.runs_live();
        let disks = if live { self.install_disks().await.unwrap_or_default() } else { vec![] };
        let plugins = self.no_plugins().is_none();
        System::now(self.running_version().await, live, disks, self.card_problem(), plugins, self.wifi_unusable())
    }

    /// The disks an install may use, named, as the HAL lists them now.
    pub(super) async fn install_disks(&self) -> Result<Vec<InstallDisk>, Error> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't list its disks"))?;
        match hal.disks().await {
            Ok(listed) => Ok(disks::offered(&listed)),
            Err(e) => {
                tracing::warn!("the HAL couldn't list the disks: {e}");
                Err(e.into())
            }
        }
    }

    /// Installs the system onto `disk` (an id of [`Engine::system`]'s disks), from the install stick
    /// the box runs live from, carrying everything the router has now, its traffic history and what a
    /// restore brought of the plugins too, or the configuration file
    /// `brought`: the HAL erases the disk, copies the system onto it and puts the carried snapshot
    /// ([`Snapshot::carry`]) on its new `/var`, so the installed router starts on that setup, with the
    /// live box's certificate (a file holds none). It is a job: it answers at once, and clients follow
    /// its phases on the `jobs` topic, up to "remove the stick", once the disk is ready. Then the box
    /// restarts from its disk as soon as the stick is out, and the job is done. A failure fails the
    /// job, and the live router goes on as it was.
    ///
    /// What the router has now is carried with the wizard past its first page, should it be there:
    /// installing was the welcome's choice, so the installed router goes on at the check. A file brought
    /// is carried as it is, and opens as a restore's does: before the admin password is saved,
    /// `password` is the file's; once it is, `password` is the admin password, which opens the file too
    /// unless `file_password` is needed ([`Engine::restore`]).
    ///
    /// Refused while the box doesn't run live (409 `not_live`), while an install runs (409
    /// `installing`), with a wrong admin password once there is one (401 `wrong_password`), a file
    /// that doesn't open or is from another box as a restore refuses it, and for a disk that isn't
    /// offered (422 `no_such_disk`). It is no revision: it changes nothing of the live router's setup.
    pub async fn install(
        self: &Arc<Self>,
        disk: &str,
        password: &str,
        brought: Option<Brought>,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        if !self.runs_live() {
            return Err(Refusal::conflict(
                "not_live",
                "The router runs from its own disk already, not from the USB stick: there is nothing to install.",
            )
            .into());
        }
        let snapshot = match brought {
            Some(brought) => {
                let imported = self.open(brought, password).await?;
                readable_state(&imported.store)?;
                Some(imported)
            }
            None => {
                let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
                if let Some(hash) = hash
                    && !self.password_matches(password, &hash).await
                {
                    return Err(Refusal::wrong_password().into());
                }
                None
            }
        };
        if self.installing.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(Refusal::conflict("installing", "The router is installing already.").into());
        }
        let started = self.start_install(disk, snapshot, by).await;
        if started.is_err() {
            self.installing.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        started
    }

    pub(super) async fn start_install(
        self: &Arc<Self>,
        disk: &str,
        brought: Option<Opened>,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        let (hal, at) = {
            let conn = self.connection.lock().await;
            let hal = conn.hal.clone().ok_or_else(|| no_hal("it can't install"))?;
            // A fresh reading: the last one may be minutes old.
            let at = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
            (hal, at.ok_or_else(|| no_hal("it can't install"))?.timestamp())
        };
        let offered = disks::offered(&hal.disks().await?);
        let named = offered.into_iter().find(|d| d.id == disk).ok_or_else(|| {
            Refusal::invalid(
                "no_such_disk",
                format!("There is no disk {disk:?} to install onto: choose one the router offers."),
            )
        })?;
        let files = self.files.get().ok_or_else(|| StoreError::new("this core keeps no files to carry"))?;
        let what = if brought.is_some() { "the configuration file brought" } else { "the setup" };
        // Either way with the live box's certificate: a file holds none, and the box keeps its own.
        let (store, beside) = match brought {
            Some(Opened { store, beside }) => (store, beside),
            None => (self.carried_image()?, Some(self.gather().await?)),
        };
        let carry = Snapshot::of(files, store, beside)
            .and_then(|snapshot| snapshot.carry(files))
            .map_err(|e| StoreError::new(format!("the setup couldn't be written to carry onto the disk: {e}")))?;
        let stream = match hal.install(disk, &carry.to_string_lossy()).await {
            Ok(stream) => stream,
            Err(e) => {
                discard_carried(files);
                return Err(e.into());
            }
        };
        let job = self.held_jobs().start(JobKind::Install, INSTALL_PHASES, by, at);
        tracing::warn!("installing onto {} ({}), carrying {what}", named.name, named.technical);
        self.announce(Changed::Job(job.clone()));
        tokio::spawn(self.clone().run_install(job.id.clone(), stream));
        Ok(job)
    }

    /// The store as an install carries it: as it is, but with the wizard past its first page, the
    /// welcome, should it be there, since installing was the welcome's choice. The live router's own
    /// wizard stays where it is.
    pub(super) fn carried_image(&self) -> Result<Vec<u8>, Error> {
        let mut store = self.store();
        let place = store.wizard_place()?;
        if place.step != state::Step::Welcome {
            return Ok(store.image()?);
        }
        store.save_wizard_place(&place.started_again())?;
        let image = store.image();
        store.save_wizard_place(&place)?;
        Ok(image?)
    }

    /// Follows the install of job `id`, phase by phase, to its end: done once the disk is ready and
    /// the HAL goes away as the box restarts, failed otherwise. A failed install's carried snapshot
    /// goes from the live box. Once done, the core stops to start again ([`Engine::restore_asked`]) on
    /// what it carried, left in place: on a box the reboot is under way and the core never starts
    /// again on the stick; the simulator's box keeps its core, which then starts as the installed
    /// box's does.
    pub(super) async fn run_install(
        self: Arc<Self>,
        id: JobId,
        mut phases: BoxStream<'static, Result<HalPhase, HalError>>,
    ) {
        let mut ready = false;
        let mut failed = None;
        while let Some(phase) = phases.next().await {
            let phase = match phase {
                Ok(phase) => phase,
                Err(e) => {
                    failed = Some(format!("The install failed: {e}"));
                    break;
                }
            };
            let (phase, done) = match phase {
                HalPhase::Erasing => (InstallPhase::Erasing, 1),
                HalPhase::Copying => (InstallPhase::Copying, 2),
                HalPhase::Finishing => (InstallPhase::Finishing, 3),
                HalPhase::RemoveMedia => (InstallPhase::RemoveStick, 4),
            };
            ready = phase == InstallPhase::RemoveStick;
            if ready {
                tracing::warn!("the disk is ready: the box restarts from it once the stick is out");
            }
            self.change_job(&id, |status| {
                status.phase = Some(phase);
                status.progress.done = done;
                true
            });
        }
        if failed.is_none() && !ready {
            failed = Some("The install stopped before the disk was ready: the router lost its hardware.".into());
        }
        let done = failed.is_none();
        match &failed {
            Some(why) => {
                tracing::error!("{why}");
                if let Some(files) = self.files.get() {
                    discard_carried(files);
                }
            }
            None => tracing::info!("the stick is out: the box restarts from its disk"),
        }
        self.installing.store(false, std::sync::atomic::Ordering::SeqCst);
        self.change_job(&id, |status| {
            status.state = if failed.is_some() { JobState::Failed } else { JobState::Done };
            status.error = failed;
            true
        });
        if done {
            tracing::warn!("the core starts again on what the install carried, as the box does from its disk");
            self.restore.send_replace(true);
        }
    }

    /// The configuration file, encrypted with `password`, once it is the admin password: the whole
    /// store and the box it is made on ([`crate::configuration`]), but not the certificate, which is
    /// the box's, with its file name, which says the day by the HAL's clock in the appliance's time
    /// zone. With `everything`, what the router keeps beside the store too ([`crate::backup`]). A wrong
    /// password is refused, as at sign-in, and so is any before the admin password is saved. It changes
    /// nothing.
    pub async fn configuration(&self, password: &str, everything: bool) -> Result<(String, std::fs::File), Error> {
        let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
        let Some(hash) = hash else {
            return Err(Refusal::wrong_password().into());
        };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        // One at a time: each takes room on the disk while it is made.
        let _turn = self.backing_up.lock().await;
        let beside = if everything { Some(self.gather().await?) } else { None };
        let scratch = self.scratch()?;
        let image = self.store().image()?;
        let day = self.clock().as_ref().map(|reading| reading.now.date());
        let from = self.this_box();
        let password = password.to_owned();
        let work_factor = self.configuration_work_factor.load(std::sync::atomic::Ordering::Relaxed);
        let work = Some(work_factor).filter(|n| *n > 0);
        let written = self.with_scrypt(move || {
            let mut file = scratch.file()?;
            let dir = beside.as_ref().map(Scratch::path);
            configuration::write(&image, dir, from.as_ref(), &password, work, std::io::BufWriter::new(&file))?;
            std::io::Seek::rewind(&mut file)?;
            Ok(file)
        });
        let file = written.await.map_err(not_written)?;
        tracing::info!("{} downloaded", if everything { "everything was" } else { "the configuration was" });
        Ok((configuration::file_name(everything, day), file))
    }

    /// What the router keeps beside its store, as it is now, in files of their own: what was counted until
    /// now, the floor plans, and what each plugin installed keeps, which the HAL saves.
    async fn gather(&self) -> Result<Scratch, Error> {
        let beside = self.scratch()?;
        self.write_usage();
        if let Some(files) = self.files.get().cloned() {
            let taken: u64 = [files.usage(), files.sites(), files.floor_plans()].iter().map(|file| size_of(file)).sum();
            // The copies, and then the file made of them.
            if backup::free_bytes(files.dir()).is_some_and(|free| free < taken.saturating_mul(2)) {
                return Err(no_room_for_a_file().into());
            }
            let to = beside.path().to_owned();
            let copied = tokio::task::spawn_blocking(move || backup::copy_into(&files, &to));
            copied.await.expect("copying never panics").map_err(not_written)?;
        }
        let plugins = self.installed_plugins(&self.store().state()?);
        if plugins.is_empty() {
            return Ok(beside);
        }
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("its plugins can't be saved"))?;
        for id in plugins {
            let file = beside.path().join(backup::plugin_file(&id));
            // What a restore brought, and waits still, is what the plugin is to keep.
            if file.exists() {
                continue;
            }
            std::fs::File::create(&file).map_err(not_written)?;
            if let Err(e) = hal.save_plugin_data(id.as_str(), &file.to_string_lossy()).await {
                tracing::error!("what plugin {id} keeps couldn't be saved: {e}");
                let message = format!("What the plugin {id} keeps couldn't be saved. Try again in a moment.");
                return Err(Refusal::conflict("plugin_not_saved", message).into());
            }
            if size_of(&file) == 0 {
                std::fs::remove_file(&file).map_err(not_written)?;
            }
        }
        Ok(beside)
    }

    fn scratch(&self) -> Result<Scratch, Error> {
        Scratch::new(self.files.get()).map_err(not_written)
    }

    /// An empty file, gone once it is closed, for a configuration file sent to be restored, and how many
    /// bytes it may take: a third of the disk's room, so that what it holds has room beside it.
    pub fn upload(&self) -> Result<(std::fs::File, u64), Error> {
        let scratch = self.scratch()?;
        let most = backup::free_bytes(scratch.path()).map_or(u64::MAX, |free| free / 3);
        Ok((scratch.file().map_err(not_written)?, most))
    }

    /// The box the connected HAL named in its handshake ([`crate::hal_link`] says so as it connects).
    pub fn is_on_box(&self, from: Origin) {
        *self.on_box.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(from);
    }

    pub(super) fn this_box(&self) -> Option<Origin> {
        self.on_box.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Whether the box has a port for its LAN side: any box but one with a single port, which is the
    /// internet's (#278). Until a HAL has told what box this is, it is taken to have one, as every box
    /// did before.
    pub(super) fn lan_ports(&self) -> bool {
        self.this_box().is_none_or(|this| this.ports.len() > 1)
    }

    /// Restores the configuration file `file`, one of two ways:
    ///
    /// - **On a router with History** (activated), the file's state (what a revision holds: names,
    ///   groups, pauses, schedules, the WAN, the LAN, the accounts with their passwords) is put in
    ///   place as a new revision, "Restored a configuration", as a rollback puts an earlier one
    ///   ([`Engine::roll_back`]): answered with the confirm window, and reverted as any change in it.
    ///   The router keeps its own History, its sessions, what it observed, its wizard's place and its
    ///   certificate, and the core goes on serving. A file from before Activate is put in place
    ///   activated, as Activate would leave it: every revision holds the router activated.
    /// - **On a router without History yet** (first boot, live before Activate), the file replaces
    ///   the whole store, History included: from now on its snapshot is put in place at the core's
    ///   next start, even after a power cut ([`crate::snapshot`]), and the core stops serving to start
    ///   again on it ([`Engine::restore_asked`]). It is kept at once, with no confirm window, whether
    ///   the file has History or not: there is nothing to protect, since the only way back would be
    ///   the empty first boot.
    ///
    /// A file with everything brings what the router keeps beside its store too ([`crate::backup`]), unless
    /// only the settings are asked for. On a router with History that waits for the confirm window
    /// ([`snapshot::hold`]): once it is confirmed, the core starts again on it ([`Engine::confirm`]). So it
    /// is refused (409 `change_pending`) while another change waits.
    ///
    /// Either way the box keeps its own certificate: a file holds none (one made before files held
    /// none has it ignored), so a browser that trusts the router now trusts it after the restore.
    ///
    /// Before the admin password is saved, anyone may restore, as anyone may take setup over:
    /// `password` is the file's. Once it is saved, the caller is signed in and `password` must be the
    /// admin password (refused as at sign-in otherwise), which opens the file too, unless the file was
    /// downloaded with another: then `file_password` opens it, and while there is none the restore is
    /// refused with 422 `file_password_needed`. A file made on another box is refused with 409
    /// `another_box`, before anything changes, unless `another_box` says to go on. `by` and `caller`
    /// are as for a rollback: a restore is never refused for what it does to the caller's device.
    pub async fn restore(
        &self,
        brought: Brought,
        password: &str,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Restored, Error> {
        let opened = self.open(brought, password).await?;
        self.put_in_place(opened, by, caller, "").await
    }

    /// What the configuration file `brought` holds, opened as a restore or an install opens it: before
    /// the admin password is saved, with `password`, the file's; once it is, `password` must be the
    /// admin password (refused as at sign-in otherwise), which opens the file too, unless the file was
    /// downloaded with another: then `file_password` opens it, and while there is none it is refused
    /// with 422 `file_password_needed`.
    pub(super) async fn open(&self, brought: Brought, password: &str) -> Result<Opened, Error> {
        let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
        let Some(hash) = hash else { return self.import(brought, password).await };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        let file_password = brought.file_password.clone();
        match (self.import(brought, file_password.as_deref().unwrap_or(password)).await, file_password) {
            (Err(Error::Refused(r)), None) if r.code() == "wrong_password" => Err(Refusal::invalid(
                "file_password_needed",
                "The admin password doesn't open this file: type the password it was downloaded with.",
            )
            .into()),
            (Err(Error::Refused(r)), Some(_)) if r.code() == "wrong_password" => {
                Err(Refusal::wrong("wrong_file_password", "Incorrect file password.").into())
            }
            (imported, _) => imported,
        }
    }

    /// Restores the configuration file `file` without signing in, with the password it was downloaded
    /// with, from the one device alone with the box soon after it booted ([`Engine::recovery_open`]):
    /// the way back for an owner who forgot the router's password and has a file whose password they
    /// know. Otherwise as [`Engine::restore`]: on a router with History, the revision is the root
    /// account's, and the device signs in with the file's password to confirm it. Refused (422
    /// `not_alone`) while the recovery isn't open to `caller`.
    pub async fn restore_alone(
        &self,
        caller: Option<&DeviceId>,
        brought: Brought,
        password: &str,
    ) -> Result<Restored, Error> {
        self.admit_restore_alone(caller).await?;
        let opened = self.import(brought, password).await?;
        let root = Author { account: AccountId::root(), via: Via::Web };
        let how = ", without the router's password, from the one device alone with the box";
        self.put_in_place(opened, Some(root), caller, how).await
    }

    /// Refuses a restore without the router's password (422 `not_alone`) unless the recovery is open
    /// to `caller` ([`Engine::recovery_open`]). The API asks it before it reads the file sent, so a
    /// device that may not restore never has its upload held on the disk; [`Engine::restore_alone`]
    /// asks it again.
    pub async fn admit_restore_alone(&self, caller: Option<&DeviceId>) -> Result<(), Error> {
        if self.recovery_open(caller).await? {
            return Ok(());
        }
        Err(Refusal::invalid(
            "not_alone",
            "Restoring without the router's password needs this device alone with the router, within 10 minutes \
             of starting it: unplug everything else, restart the router, and connect only this device by cable.",
        )
        .into())
    }

    /// Refuses a file made on another box than this one (409 `another_box`), unless the owner said to
    /// go on: its ports and devices may not match, and with what its plugins keep (`plugins`), both would
    /// sign in as the same router. A file that names no box, or a HAL that named none, can't be told apart,
    /// and goes on.
    fn check_box(&self, from: Option<&configuration::Origin>, another_box: bool, plugins: bool) -> Result<(), Error> {
        let (Some(from), Some(here)) = (from, self.this_box()) else { return Ok(()) };
        if another_box || from.id.is_empty() || here.id.is_empty() || from.id == here.id {
            return Ok(());
        }
        let mut says = from.another_box();
        if plugins {
            says.push_str(" Turn the other box off first: its plugins sign in as this one.");
        }
        Err(Refusal::conflict("another_box", says).into())
    }

    /// What the configuration file `brought` holds, opened with `password`, or why it can't be restored
    /// here: a file made on another box is refused as [`Engine::check_box`] says.
    async fn import(&self, brought: Brought, password: &str) -> Result<Opened, Error> {
        let Brought { file, another_box, settings_only, .. } = brought;
        let beside = if settings_only { None } else { Some(self.scratch()?) };
        let password = password.to_owned();
        let read = self.with_scrypt(move || {
            let imported = configuration::read(file, &password, beside.as_ref().map(Scratch::path));
            imported.map(|imported| (imported, beside))
        });
        let (imported, beside) = read.await.map_err(not_opened)?;
        if let Some(beside) = &beside
            && self.no_plugins() == Some(crate::plugins::NoPlugins::SmallBox)
        {
            // Nothing here would ever take it.
            for (_, file) in backup::plugins_in(beside.path()) {
                std::fs::remove_file(file).map_err(not_written)?;
            }
        }
        let beside = beside.filter(|beside| !backup::all_in(beside.path()).is_empty());
        let plugins = beside.as_ref().is_some_and(|beside| !backup::plugins_in(beside.path()).is_empty());
        self.check_box(imported.from.as_ref(), another_box, plugins)?;
        Ok(Opened { store: imported.store, beside })
    }

    /// `work`, which runs scrypt, on a thread of its own and one at a time: scrypt takes a second
    /// and up to 256 MiB on purpose, and a restore before sign-in needs no session, so without a limit
    /// anyone on the network could run the router out of memory.
    pub(super) async fn with_scrypt<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> T {
        let _turn = self.scrypt.acquire().await.expect("the semaphore is never closed");
        tokio::task::spawn_blocking(work).await.expect("scrypt never panics")
    }

    /// Puts the restored `snapshot` in place, as [`Engine::restore`] says: as a revision on a router
    /// with History, or as the whole store on one without. `how` says how it was asked for, in the
    /// journal.
    async fn put_in_place(
        &self,
        opened: Opened,
        by: Option<Author>,
        caller: Option<&DeviceId>,
        how: &str,
    ) -> Result<Restored, Error> {
        let Opened { store, beside } = opened;
        let file = readable_state(&store)?;
        // Under the connection lock from here on, so an Activate can't come between the look at
        // whether the router has History and the restore that follows from it.
        let mut conn = self.connection.lock().await;
        if !self.activated()? {
            self.begin_restore(self.reachable_after(store, file)?, beside, how)?;
            return Ok(Restored::StartsAgain);
        }
        let held = match (&beside, self.files.get()) {
            (Some(beside), Some(files)) => {
                if self.store().window()?.is_some() {
                    return Err(Refusal::conflict("change_pending", "Confirm the change that waits first.").into());
                }
                snapshot::hold(files, beside).map_err(not_written)?;
                Some(files)
            }
            _ => None,
        };
        let before = self.store().state()?;
        // A file that names no internet port of this appliance keeps the one there is (#488).
        let file = wan_pick::kept_from(file, &before, self.ports().as_ref());
        let state = kept_from(activated_as_activate_leaves_it(file), &before);
        // The icons it names come along, from the file's store, before anything names them.
        let file_store = SqliteStore::from_image(&store)?;
        self.keep_restored_icons(&file_store, &state, self.now().map(|now| now.timestamp()))?;
        let summary = "Restored a configuration".to_owned();
        // Never refused for what it does to the caller's device, as a rollback isn't.
        let change = Change { before: &before, after: &state, summary, by, caller, rollback: true };
        let made = self.make(&mut conn, change, &[], None).await;
        if let Some(files) = held {
            if made.is_err() {
                let _ = snapshot::let_go(files);
            }
            made?;
            snapshot::held_whole(files).map_err(not_written)?;
            self.plugins_changed();
        } else {
            made?;
        }
        tracing::warn!("a configuration is restored{how}, as a revision pending until it is confirmed");
        let window = self.confirm_window()?.ok_or_else(|| Error::Refused(not_pending(None)))?;
        Ok(Restored::InHistory(window))
    }

    /// `store`, a file's, which holds `file`, as it is put in place at first boot, where no confirm window
    /// brings it back: with the box's own Wi-Fi on when nothing else would reach the router (#504), its
    /// one port being the internet's.
    pub(super) fn reachable_after(&self, store: Vec<u8>, mut file: state::State) -> Result<Vec<u8>, Error> {
        let one_port = self.ports().as_ref().is_some_and(|ports| ports.all.len() == 1);
        let off = file.wifi.as_mut().filter(|wifi| !wifi.on_router);
        let Some(wifi) = off.filter(|_| one_port && self.onboard()) else { return Ok(store) };
        wifi.on_router = true;
        tracing::warn!("the restored configuration has the router's own Wi-Fi off, the one way to reach it: it is on");
        let mut image = SqliteStore::from_image(&store)?;
        image.save_state(&file)?;
        Ok(image.image()?)
    }

    /// Begins a restore: the snapshot is written next to the store, with its marker, so it is put in
    /// place at the core's next start even after a power cut, and the core stops serving to start
    /// again on it ([`Engine::restore_asked`]). It is kept at once: there is no confirm window to
    /// open, since the only way back is the empty first boot. `how` says how it was asked for, in the
    /// journal.
    fn begin_restore(&self, store: Vec<u8>, beside: Option<Scratch>, how: &str) -> Result<(), Error> {
        if let Some(files) = self.files.get() {
            Snapshot::restoring(store, beside)
                .write(files)
                .map_err(|e| StoreError::new(format!("the restore couldn't begin: {e}")))?;
        }
        tracing::warn!("a configuration is being restored{how}: the core starts again on it");
        self.restore.send_replace(true);
        Ok(())
    }

    /// Resolves once a restore was asked for ([`Engine::restore`]), or an install is done: the core
    /// then stops, and starts again on what was restored or carried.
    pub async fn restore_asked(&self) {
        let mut asked = self.restore.subscribe();
        let _ = asked.wait_for(|asked| *asked).await;
    }
}

/// How many phases an install's job counts: erasing, copying, finishing, and the stick to remove.
pub(super) const INSTALL_PHASES: u32 = 4;

/// How a restore went ([`Engine::restore`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Restored {
    /// The router has History: the file's state is a new revision, pending in this confirm window.
    InHistory(ConfirmWindow),
    /// The router has no History yet: the core stops, and starts again on the whole file.
    StartsAgain,
}

/// Why a file that isn't a whole configuration file can't be restored.
pub(super) const NOT_A_CONFIGURATION: &str =
    "This isn't a Wrenway configuration file, or it is damaged: choose the file you downloaded.";

/// The state a configuration file's store holds, or why it can't be restored or installed: it must
/// open, as the core opens its own store as it starts, and hold a state the core reads. Otherwise a
/// core started on it, after a restore at first boot or on the installed disk, couldn't start at all.
pub(super) fn readable_state(store: &[u8]) -> Result<state::State, Error> {
    SqliteStore::from_image(store).and_then(|store| store.state()).map_err(|e| {
        tracing::warn!("a configuration file's store doesn't read: {e}");
        Refusal::invalid("not_a_configuration", NOT_A_CONFIGURATION).into()
    })
}

/// A restored file's state as a revision holds it on an activated router: as it is when the file was
/// saved after Activate, and otherwise as Activate leaves it, with nobody driving setup. Its WAN is the
/// file's or the router's own ([`wan_pick::kept_from`]), never one picked from the leases now: on an
/// activated router a port with a lease may be a travel router's.
pub(super) fn activated_as_activate_leaves_it(mut state: state::State) -> state::State {
    if !state.activated {
        state.activated = true;
        state.driving_setup = None;
    }
    state
}

/// A configuration file brought to a restore ([`Engine::restore`]) or to an install ([`Engine::install`]),
/// to carry in place of what the router has now.
pub struct Brought {
    /// The file, at its start ([`Engine::upload`]).
    pub file: std::fs::File,
    /// The password the file was downloaded with, only when the admin password doesn't open it.
    pub file_password: Option<String>,
    /// To take a file made on another box all the same, once a restore or an install said so.
    pub another_box: bool,
    /// Of a file with everything, only what one with the settings alone has.
    pub settings_only: bool,
}

/// What a configuration file held, to be put in place: the store, and what the router keeps beside it.
pub(super) struct Opened {
    pub store: Vec<u8>,
    pub beside: Option<Scratch>,
}

/// Why a configuration file isn't restored.
fn not_opened(refused: configuration::Refused) -> Error {
    match refused {
        configuration::Refused::WrongPassword => Refusal::wrong("wrong_password", "Incorrect file password."),
        configuration::Refused::NotAConfiguration => Refusal::invalid("not_a_configuration", NOT_A_CONFIGURATION),
        configuration::Refused::TooNew => {
            Refusal::invalid("too_new", "This file was made by a newer version of Wrenway: update this router first.")
        }
        configuration::Refused::TooHeavy => {
            Refusal::invalid("too_heavy", "This file was made on a router with more memory: this router can't open it.")
        }
        configuration::Refused::NoRoom => no_room_for_a_file(),
    }
    .into()
}

/// A file that couldn't be written beside the store: the disk may be full.
fn not_written(e: std::io::Error) -> Error {
    match e.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => no_room_for_a_file().into(),
        _ => StoreError::new(format!("a configuration file couldn't be made or unpacked: {e}")).into(),
    }
}

/// Refuses a file that the router's disk has no room for.
pub(crate) fn no_room_for_a_file() -> Refusal {
    Refusal::invalid("no_room", "There isn't enough room on the router's disk.")
}

fn size_of(file: &std::path::Path) -> u64 {
    std::fs::metadata(file).map_or(0, |file| file.len())
}

/// Throws away the snapshot an install carried, on the live box, once the install failed.
pub(super) fn discard_carried(files: &factory_reset::Files) {
    if let Err(e) = snapshot::discard(files) {
        tracing::error!("the setup written for the install couldn't be removed: {e}");
    }
}
