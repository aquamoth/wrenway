//! Upgrades (`docs/design/upgrades.md`): the version the box runs and what its other slot holds, the
//! upgrade files on its USB sticks, upgrading from one and going back. The project's releases are
//! [`super::releases`]'s, upgrades to which run as these do once they are fetched. The HAL does both and checks
//! them again; the core says who may, runs an upgrade as a job, and says no in the API's words.
//!
//! **The HAL's refusals** carry a code at the start of their text (`code: why`, as the contract's
//! defaults write them), which the core turns into its own ([`refused_by_hal`]):
//!
//! | The HAL says | The API answers |
//! | --- | --- |
//! | `not_upgradeable:` | 409 `not_upgradeable` |
//! | `trial:` or `on_trial:` | 409 `on_trial` |
//! | `upgrading:` | 409 `upgrading` |
//! | `no_previous:` | 409 `no_previous` |
//! | `not_writing:` | 409 `not_writing` |
//! | `no_such_file:` | 422 `no_such_file` |
//! | `refused:` | 422 `file_refused` |
//! | anything else | 422 `hal_failed`, with the HAL's words |
//! | no answer | 422 `no_hal` |

use wrenway_hal::{FileRefusal, Firmware as Told, OtherState, UpgradeProgress};

use super::*;

/// How long the HAL has to say whether it takes an upgrade: its first reply, the first percent
/// written or why not. Past it the upgrade is taken as started, and its job says how it goes.
const FIRST_REPLY_WITHIN: std::time::Duration = std::time::Duration::from_secs(20);

impl Engine {
    /// The box's system version and its upgrades now, as the HAL tells them, with the upgrade running
    /// now, if any. Refused (422 `no_hal`) while no HAL is connected or it doesn't answer.
    pub async fn firmware(&self) -> Result<Firmware, Error> {
        let told = self.told_firmware("it can't tell its version").await?;
        let upgrade = self.held_jobs().list.iter().rev().find(|j| running_upgrade(j)).cloned();
        let spec = self.store().state()?.firmware;
        let releases = self.releases_for(&told, &spec);
        Ok(Firmware { spec, status: FirmwareStatus::of(told, releases, upgrade) })
    }

    /// The version the box runs, as the HAL tells it; `None` while no HAL is connected, or it tells
    /// none.
    pub(super) async fn running_version(&self) -> Option<String> {
        let hal = self.connection.lock().await.hal.clone()?;
        hal.firmware().await.ok().map(|told| told.version).filter(|version| !version.is_empty())
    }

    /// What the connected HAL tells of the box's firmware now; `what` says what can't be done
    /// without it, for the refusal.
    pub(super) async fn told_firmware(&self, what: &str) -> Result<Told, Error> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal(what))?;
        hal.firmware().await.map_err(|e| refused_by_hal(e, what))
    }

    /// Upgrades the box from the upgrade file `file` (an id of [`Engine::firmware`]'s files, or of its
    /// newest release, which is fetched first, in the same job): the HAL writes it into the other slot and restarts the box into it, on trial. It is a job of kind
    /// `upgrade`: it answers once the HAL has started writing, and clients follow `progress`, the
    /// percent written, on the `jobs` topic. At 100 the job is done and the box restarts; a failure
    /// fails it, and the box runs on as it was. Only the root account may (401 `not_signed_in`, 403
    /// `root_only`). Refused on a box that takes no upgrades (409 `not_upgradeable`), while a version
    /// is on trial (409 `on_trial`), while an upgrade runs (409 `upgrading`), for a file no stick
    /// nor the newest release holds (422 `no_such_file`) and one the box doesn't take (422 `file_refused`). It is no
    /// revision: the configuration is the same before and after.
    pub async fn upgrade(self: &Arc<Self>, file: &str, by: Option<Author>) -> Result<Job, Error> {
        let by = the_root(by, "upgrade the router")?;
        let running = self.adoptions().running.clone().filter(|r| r.what == crate::adoption::Work::Upgrades);
        if let Some(running) = running {
            return Err(self.at_work(&running)?.into());
        }
        let told = self.told_firmware("it can't upgrade").await?;
        if let Some(newest) = self.release_named(&told, file)? {
            return self.upgrade_to_release(newest, &told, Some(by)).await;
        }
        let version = taken(&told, file)?.version.clone();
        if self.upgrading.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(upgrading().into());
        }
        let started = self.start_upgrade(file, &version, &told.version, by).await;
        if started.is_err() {
            self.upgrading.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        started
    }

    async fn start_upgrade(
        self: &Arc<Self>,
        file: &str,
        version: &str,
        running: &str,
        by: Author,
    ) -> Result<Job, Error> {
        let (hal, at) = {
            let conn = self.connection.lock().await;
            let hal = conn.hal.clone().ok_or_else(|| no_hal("it can't upgrade"))?;
            // A fresh reading: the last one may be minutes old.
            let at = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
            (hal, at.ok_or_else(|| no_hal("it can't upgrade"))?.timestamp())
        };
        self.upgrade_cancelled.store(false, std::sync::atomic::Ordering::SeqCst);
        let (written, percent) =
            begins_writing(&*hal, file).await.map_err(|e| refused_by_hal(e, "it can't upgrade"))?;
        tracing::warn!("upgrading from {running} to {version}, from the upgrade file {file}, as {} asked", by.account);
        let job = self.upgrade_job(version, Some(by), at, percent);
        tokio::spawn(self.clone().run_upgrade(job.id.clone(), written, percent, 0));
        Ok(job)
    }

    /// The job of an upgrade to `version`, `percent` done, which clients hear of.
    pub(super) fn upgrade_job(&self, version: &str, by: Option<Author>, at: jiff::Timestamp, percent: u32) -> Job {
        let job = {
            let mut jobs = self.held_jobs();
            let job = jobs.start(JobKind::Upgrade, 100, by, at);
            let held = jobs.list.iter_mut().find(|j| j.id == job.id).expect("just started");
            held.status.version = Some(version.to_owned());
            held.status.progress.done = percent;
            held.clone()
        };
        self.announce(Changed::Job(job.clone()));
        job
    }

    /// Follows the upgrade of job `id`, percent by percent: done once the new version is written
    /// whole (100), as the box restarts into it, failed otherwise. What came before the writing took
    /// `before` percent of the job.
    pub(super) async fn run_upgrade(
        self: Arc<Self>,
        id: JobId,
        mut written: BoxStream<'static, Result<UpgradeProgress, HalError>>,
        mut percent: u32,
        before: u32,
    ) {
        let mut failed = None;
        while percent < 100 {
            match written.next().await {
                Some(Ok(progress)) => {
                    percent = progress.percent.min(100);
                    self.change_job(&id, |status| {
                        let done = before + percent * (100 - before) / 100;
                        std::mem::replace(&mut status.progress.done, done) != done
                    });
                }
                Some(Err(e)) => {
                    failed = Some(format!("The upgrade failed: {e}"));
                    break;
                }
                None => {
                    failed = Some("The upgrade stopped before it was written: the router lost its hardware.".into());
                    break;
                }
            }
        }
        let ended = match failed {
            None => {
                tracing::warn!("the upgrade is written: the box restarts into it, on trial");
                Ok(JobState::Done)
            }
            // A stop after Cancel is the cancel: the HAL stops writing as it is told to.
            Some(_) if self.upgrade_cancelled.load(std::sync::atomic::Ordering::SeqCst) => Ok(JobState::Cancelled),
            Some(why) => Err(why),
        };
        self.end_upgrade(&id, ended);
    }

    /// Ends the upgrade of job `id`: done, cancelled, or failed for why.
    pub(super) fn end_upgrade(&self, id: &JobId, ended: Result<JobState, String>) {
        match &ended {
            Ok(JobState::Cancelled) => tracing::warn!("the upgrade is cancelled: the box runs on as it was"),
            Ok(_) => {}
            Err(why) => tracing::error!("{why}"),
        }
        self.upgrading.store(false, std::sync::atomic::Ordering::SeqCst);
        self.change_job(id, |status| {
            status.state = *ended.as_ref().unwrap_or(&JobState::Failed);
            status.error = ended.err();
            true
        });
        self.updates_changed();
    }

    /// Cancels the upgrade being fetched or written: the HAL stops writing soon after, and its job ends
    /// `cancelled`, the box running on as it was. Only the root account may (401 `not_signed_in`,
    /// 403 `root_only`). Refused while no upgrade is written (409 `not_writing`), which includes once
    /// it is written whole, as the box restarts into it.
    pub async fn cancel_upgrade(&self, by: Option<Author>) -> Result<(), Error> {
        let by = the_root(by, "cancel an upgrade")?;
        if !self.upgrading.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(not_writing().into());
        }
        if self.stop_fetching() {
            tracing::warn!("cancelling the upgrade, as {} asked", by.account);
            return Ok(());
        }
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't cancel the upgrade"))?;
        self.upgrade_cancelled.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Err(e) = hal.cancel_upgrade().await {
            self.upgrade_cancelled.store(false, std::sync::atomic::Ordering::SeqCst);
            return Err(refused_by_hal(e, "it can't cancel the upgrade"));
        }
        tracing::warn!("cancelling the upgrade, as {} asked", by.account);
        Ok(())
    }

    /// Goes back to the version the box ran before: the HAL restarts the box into the other slot,
    /// with that version's configuration as it was then, so what changed since is lost. While the
    /// running version is on trial it is a restart, which falls back. It answers once the box has
    /// started going down. Only the root account may (401 `not_signed_in`, 403 `root_only`). Refused
    /// with no previous version (409 `no_previous`) and while an upgrade runs (409 `upgrading`). It
    /// is no revision.
    pub async fn go_back(&self, by: Option<Author>) -> Result<(), Error> {
        let by = the_root(by, "go back to the previous version")?;
        if self.upgrading.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(upgrading().into());
        }
        let told = self.told_firmware("it can't go back").await?;
        let previous = told.other.as_ref().filter(|o| o.state == OtherState::Previous || told.trial);
        let Some(previous) = previous else { return Err(no_previous().into()) };
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't go back"))?;
        tracing::warn!("going back from {} to {}, as {} asked", told.version, previous.version, by.account);
        hal.go_back().await.map_err(|e| refused_by_hal(e, "it can't go back"))
    }
}

/// Has `hal` begin to write `file`, and gives how much is written, as it goes on, and the percent it began
/// with. A HAL refuses over its socket in the stream's first reply, so that is waited for.
pub(super) async fn begins_writing(
    hal: &dyn Hal,
    file: &str,
) -> Result<(BoxStream<'static, Result<UpgradeProgress, HalError>>, u32), HalError> {
    let mut written = hal.upgrade(file).await?;
    let percent = match tokio::time::timeout(FIRST_REPLY_WITHIN, written.next()).await {
        Ok(Some(Ok(progress))) => progress.percent.min(100),
        Ok(Some(Err(e))) => return Err(e),
        Ok(None) => return Err(HalError::Unreachable("it went away".into())),
        Err(_) => 0,
    };
    Ok((written, percent))
}

/// Whether `job` is an upgrade that runs now.
fn running_upgrade(job: &Job) -> bool {
    job.status.kind == JobKind::Upgrade && job.status.state == JobState::Running
}

/// The author, when it is the root account, which alone may upgrade, go back and install
/// plugins; refused otherwise, saying `what` it may.
pub(super) fn the_root(by: Option<Author>, what: &str) -> Result<Author, Refusal> {
    let by = by.ok_or_else(Refusal::not_signed_in)?;
    if by.account != AccountId::root() {
        return Err(Refusal::root_only(what));
    }
    Ok(by)
}

/// The upgrade file `file` among what the HAL `told`, when the box takes it; why not otherwise.
fn taken<'a>(told: &'a Told, file: &str) -> Result<&'a wrenway_hal::UpgradeFile, Refusal> {
    may_upgrade(told)?;
    let found = told.files.iter().find(|f| f.id == file).ok_or_else(|| no_such_file(file))?;
    match found.refused {
        Some(why) => Err(Refusal::invalid("file_refused", format!("{} {}.", found.name, refused_because(why)))),
        None => Ok(found),
    }
}

/// Refused on a box that takes no upgrades, or runs a version on trial, as it `told`.
pub(super) fn may_upgrade(told: &Told) -> Result<(), Refusal> {
    match (told.upgradeable, told.trial) {
        (false, _) => Err(not_upgradeable()),
        (true, true) => Err(on_trial()),
        (true, false) => Ok(()),
    }
}

/// Why the box doesn't take a file, after its name.
fn refused_because(why: FileRefusal) -> &'static str {
    match why {
        FileRefusal::Unreadable => "isn't an upgrade file",
        FileRefusal::NotSigned => "isn't signed",
        FileRefusal::AnotherPlatform => "is for another router",
        FileRefusal::AnotherProfile => "is for another build",
        FileRefusal::AnotherLayout => "needs the card written again",
        FileRefusal::Older => "is older than this version",
        FileRefusal::Running => "is the version running",
    }
}

fn not_upgradeable() -> Refusal {
    Refusal::conflict("not_upgradeable", "This router takes no upgrade files.")
}

fn on_trial() -> Refusal {
    Refusal::conflict("on_trial", "The version running is on trial: wait until it is kept, or go back.")
}

pub(super) fn upgrading() -> Refusal {
    Refusal::conflict("upgrading", "The router is upgrading already.")
}

fn not_writing() -> Refusal {
    Refusal::conflict("not_writing", "No upgrade is being written: it is over, or the router restarts into it.")
}

fn no_previous() -> Refusal {
    Refusal::conflict("no_previous", "There is no previous version to go back to.")
}

pub(super) fn no_such_file(file: &str) -> Refusal {
    Refusal::invalid("no_such_file", format!("No USB stick holds the upgrade file {file:?}: plug it in again."))
}

/// The HAL's error `e`, as the API says it (the module's table); `what` says what can't be done
/// while the HAL can't be reached.
pub(super) fn refused_by_hal(e: HalError, what: &str) -> Error {
    let message = match e {
        HalError::Unreachable(_) => return no_hal(what).into(),
        HalError::Failed(message) => message,
    };
    let says = |code: &str| message.contains(&format!("{code}:"));
    let refusal = if says("not_upgradeable") {
        not_upgradeable()
    } else if says("no_previous") {
        no_previous()
    } else if says("not_writing") {
        not_writing()
    } else if says("upgrading") {
        upgrading()
    } else if says("no_such_file") {
        Refusal::invalid("no_such_file", "No USB stick holds that upgrade file: plug it in again.")
    } else if says("refused") {
        Refusal::invalid("file_refused", "The router doesn't take that upgrade file.")
    } else if says("trial") {
        on_trial()
    } else {
        Refusal::invalid("hal_failed", format!("The router's hardware said no: {message}"))
    };
    refusal.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refusal::RefusalKind;

    #[test]
    fn each_refusal_of_the_hal_has_its_code_wherever_its_text_carries_it() {
        let code = |message: &str| match refused_by_hal(HalError::Failed(message.into()), "it can't") {
            Error::Refused(refusal) => (refusal.kind, refusal.code()),
            other => panic!("{other}"),
        };

        assert_eq!(code("not_upgradeable: no slots"), (RefusalKind::Conflict, "not_upgradeable"));
        assert_eq!(
            code("org.wrenway.hal.Install.Failed: the HAL failed: trial: on trial"),
            (RefusalKind::Conflict, "on_trial"),
            "as it comes over the socket"
        );
        assert_eq!(
            code("on_trial: a version is on trial"),
            (RefusalKind::Conflict, "on_trial"),
            "as the Debian HAL says it"
        );
        assert_eq!(code("upgrading: one runs"), (RefusalKind::Conflict, "upgrading"));
        assert_eq!(code("no_previous: none"), (RefusalKind::Conflict, "no_previous"));
        assert_eq!(code("not_writing: none"), (RefusalKind::Conflict, "not_writing"));
        assert_eq!(code("no_such_file: 7"), (RefusalKind::Invalid, "no_such_file"));
        assert_eq!(code("refused: not signed"), (RefusalKind::Invalid, "file_refused"));
        assert_eq!(code("the disk is full"), (RefusalKind::Invalid, "hal_failed"));
    }

    #[test]
    fn a_hal_that_cant_be_reached_is_no_hal() {
        let refused = refused_by_hal(HalError::Unreachable("gone".into()), "it can't upgrade");

        assert!(matches!(refused, Error::Refused(r) if r.code() == "no_hal"));
    }

    #[test]
    fn only_the_root_account_may() {
        let by = |account: &str| Author { account: AccountId(account.into()), via: Via::Web };

        assert_eq!(the_root(None, "upgrade").map_err(|r| r.code()), Err("not_signed_in"));
        assert_eq!(the_root(Some(by("someone")), "upgrade").map_err(|r| r.code()), Err("root_only"));
        assert!(the_root(Some(by("root")), "upgrade").is_ok());
    }
}
