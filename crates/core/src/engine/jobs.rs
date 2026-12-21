//! Jobs: a long action, such as an install, runs on by itself as a job.

use super::*;

impl Engine {
    /// Every job since the core started, at most [`MOST_JOBS`] of the newest, oldest first.
    pub fn jobs(&self) -> Vec<Job> {
        self.held_jobs().list.clone()
    }

    pub fn job(&self, id: &JobId) -> Result<Job, Error> {
        self.held_jobs().list.iter().find(|job| job.id == *id).cloned().ok_or_else(|| no_job(id).into())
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
                phase: None,
                version: None,
                item: None,
                steps: Vec::new(),
                step: None,
                step_label: None,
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

pub(super) fn no_job(id: &JobId) -> Refusal {
    Refusal::not_found("no_such_job", format!("There is no job {id}."))
}
