//! Jobs and the scan: a scan runs on by itself as a job, and keeps what it finds as observations.

use super::*;

impl Engine {
    /// Every job since the core started, at most [`MOST_JOBS`] of the newest, oldest first.
    pub fn jobs(&self) -> Vec<Job> {
        self.held_jobs().list.clone()
    }

    pub fn job(&self, id: &JobId) -> Result<Job, Error> {
        self.held_jobs().list.iter().find(|job| job.id == *id).cloned().ok_or_else(|| no_job(id).into())
    }

    /// Starts a scan of the network, as a job, and answers it at once; the scan runs on by itself.
    /// While one runs, it answers that one instead, so two clients that start one at once follow the
    /// same scan. Clients hear the job as it starts, as it goes (every whole percent of the addresses
    /// read) and once it is done, and what it finds as it is found: each switch and access point, and
    /// each device with a fixed address that no lease had shown.
    ///
    /// Whatever it finds is stamped with the time the scan started, by the HAL's clock, or the last
    /// reading of it while no HAL is connected; with no reading at all it is refused (422 `no_hal`).
    pub async fn scan(self: &Arc<Self>, by: Option<Author>) -> Result<Job, Error> {
        let fresh = self.read_clock(&*self.connection.lock().await).await.map(|r| r.now);
        let at = fresh.or_else(|| self.now()).ok_or_else(|| no_hal("it can't scan"))?.timestamp();
        let range = self.scan_range()?;
        let total = range.map_or(0, |r| r.len());
        let job = {
            let mut jobs = self.held_jobs();
            let running =
                jobs.list.iter().find(|j| j.status.kind == JobKind::Scan && j.status.state == JobState::Running);
            if let Some(running) = running {
                return Ok(running.clone());
            }
            jobs.start(JobKind::Scan, u32::try_from(total).unwrap_or(u32::MAX), by, at)
        };
        self.announce(Changed::Job(job.clone()));
        tokio::spawn(self.clone().run_scan(job.id.clone(), at, range));
        Ok(job)
    }

    /// The addresses a scan reads: the scanner's own range when it was given one (as in
    /// development, where the hardware simulator's switches answer on the computer's loopback), and
    /// otherwise the LAN subnet, so the scan follows it when it moves. `None` for a core that scans
    /// nothing, or before the subnet is picked.
    pub(super) fn scan_range(&self) -> Result<Option<Range>, Error> {
        let Some(scanner) = &self.scanner else { return Ok(None) };
        Ok(match scanner.range {
            Some(range) => Some(range),
            None => self.store().state()?.lan.map(Range::from),
        })
    }

    /// Runs the scan of job `id`, started `at`, over `range`, to its end.
    pub(super) async fn run_scan(self: Arc<Self>, id: JobId, at: jiff::Timestamp, range: Option<Range>) {
        let mut sweep = match (&self.scanner, range) {
            (Some(scanner), Some(range)) => scanner.sweep(range).boxed(),
            _ => futures_util::stream::empty().boxed(),
        };
        let mut result = ScanResult::default();
        let mut failed = None;
        while let Some(read) = sweep.next().await {
            if let Some(found) = read {
                match self.found(&found, at).await {
                    Ok(Recorded::Infrastructure(item)) => result.infrastructure.push(item),
                    Ok(Recorded::Device(device)) => result.devices.push(device),
                    Err(e) => {
                        tracing::error!("the scan couldn't keep what it found at {}: {e}", found.ip_address);
                        failed = Some(e.to_string());
                    }
                }
            }
            self.change_job(&id, |status| {
                let before = percent(&status.progress);
                status.progress.done += 1;
                before != percent(&status.progress)
            });
        }
        self.change_job(&id, |status| {
            status.state = if failed.is_some() { JobState::Failed } else { JobState::Done };
            status.error = failed;
            status.result = Some(result);
            true
        });
    }

    /// Keeps what a scan found, stamped `at`, and tells clients: a switch or an access point as
    /// infrastructure, anything else as a device. Each is placed at the HAL at once, by its hardware
    /// address, as one that asked for an address would be: in the setup group until Activate, and
    /// from then on in its access group (Untrusted until someone moves it). One that asked for an
    /// address is no device from then on, and clients hear every device without it.
    pub(super) async fn found(&self, found: &Found, at: jiff::Timestamp) -> Result<Recorded, Error> {
        let mut conn = self.connection.lock().await;
        if let Some(kind) = found.kind {
            let (seen, gone, state) = {
                let mut store = self.store();
                let devices = store.seen_devices()?.len();
                let seen = store.record_infrastructure(found, kind, at)?;
                (seen, store.seen_devices()?.len() < devices, store.state()?)
            };
            let (checks, online) = self.checks_and_online();
            let item = derive::infrastructure_item(&state, &seen, &checks, &online);
            // It is placed at the HAL by its access group.
            hand_over_saved(&mut conn, self.desired()?).await;
            // A device that asked for an address and is this item is a device no more.
            if gone {
                self.announce(Changed::Devices(self.devices()?));
            }
            self.announce(Changed::Infrastructure(item));
            return Ok(Recorded::Infrastructure(seen.id));
        }
        let (seen, new) = self.store().record_found_device(found, at)?;
        if new {
            let device = derive::device(&self.store().state()?, &seen, &self.online());
            hand_over_saved(&mut conn, self.desired()?).await;
            self.announce(Changed::Device(device));
        }
        Ok(Recorded::Device(seen.id))
    }

    /// Changes job `id` with `change`, and tells clients when it says the change is worth telling.
    pub(super) fn change_job(&self, id: &JobId, change: impl FnOnce(&mut JobStatus) -> bool) {
        let changed = {
            let mut jobs = self.held_jobs();
            let Some(job) = jobs.list.iter_mut().find(|j| j.id == *id) else { return };
            change(&mut job.status).then(|| job.clone())
        };
        if let Some(job) = changed {
            self.announce(Changed::Job(job));
        }
    }

    pub(super) fn held_jobs(&self) -> MutexGuard<'_, Jobs> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.jobs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The jobs the engine keeps: the newest, at most [`MOST_JOBS`], oldest first.
#[derive(Default)]
pub(super) struct Jobs {
    /// The number the next job gets.
    pub(super) next: u64,
    pub(super) list: Vec<Job>,
}

impl Jobs {
    /// A new job of `kind`, running, with `total` steps to go: kept, the oldest that ended making room
    /// for it.
    pub(super) fn start(&mut self, kind: JobKind, total: u32, by: Option<Author>, at: jiff::Timestamp) -> Job {
        self.next += 1;
        let job = Job {
            id: JobId(self.next.to_string()),
            status: JobStatus {
                kind,
                state: JobState::Running,
                progress: Progress { done: 0, total },
                started_by: by,
                started_at: at,
                result: None,
                phase: None,
                error: None,
            },
        };
        if self.list.len() == MOST_JOBS
            && let Some(oldest) = self.list.iter().position(|j| j.status.state != JobState::Running)
        {
            self.list.remove(oldest);
        }
        self.list.push(job.clone());
        job
    }
}

/// How many jobs the engine keeps, the running ones included: a client needs the one it started,
/// and the latest of each kind.
pub(super) const MOST_JOBS: usize = 16;

/// What the scan kept of one thing it found.
pub(super) enum Recorded {
    Infrastructure(InfrastructureId),
    Device(DeviceId),
}

/// How far a job has come, in whole percent.
pub(super) fn percent(progress: &Progress) -> u64 {
    match progress.total {
        0 => 100,
        total => u64::from(progress.done) * 100 / u64::from(total),
    }
}

pub(super) fn no_job(id: &JobId) -> Refusal {
    Refusal::not_found("no_such_job", format!("There is no job {id}."))
}
