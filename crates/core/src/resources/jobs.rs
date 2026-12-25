use serde::{Deserialize, Serialize};

use super::Author;

/// A job's id: 1 for the first job since the appliance started, then one more for each. Jobs are
/// kept only while the appliance runs; what a job did is kept where it belongs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct JobId(pub String);

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A long action the appliance runs, such as an install: started with one request that answers
/// `202` with the job, and followed on the `jobs` topic until it is done.
///
/// It has no `spec`: nobody sets a job, the appliance runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Job {
    pub id: JobId,
    pub status: JobStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct JobStatus {
    /// What it does.
    pub kind: JobKind,
    /// Whether it runs, is done, or failed.
    pub state: JobState,
    /// How far it has come.
    pub progress: Progress,
    /// Who started it; null when nobody was signed in, or the router did by itself.
    pub started_by: Option<Author>,
    /// When it started, by the appliance's clock.
    pub started_at: jiff::Timestamp,
    /// How far an install has come: null for any other job.
    pub phase: Option<InstallPhase>,
    /// The version an upgrade, of the box or of a device, is to: null for any other job.
    #[schema(example = "1.2.0")]
    pub version: Option<String>,
    /// The switch or access point an adoption adopts, or an upgrade is of, by id: null for any other
    /// job.
    #[schema(value_type = Option<String>)]
    pub item: Option<crate::state::InfrastructureId>,
    /// The steps of an adoption, in order, declared by its driver, or of a device's upgrade; empty for
    /// any other job.
    pub steps: Vec<JobStep>,
    /// The id of the step it is at, or failed at: null for a job without `steps`. `progress.done`
    /// counts the steps done.
    pub step: Option<String>,
    /// Plain-words label of the step it is at, or failed at: null for a job without `steps`.
    pub step_label: Option<String>,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// One step of an adoption job, declared by the device's driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct JobStep {
    /// Stable identifier within the job (e.g. `way_up`, `inspect`, `save`).
    pub id: String,
    /// Plain-words label shown in the UI and logs.
    pub label: String,
    /// Try again (#258) found it done on the device already, and skipped it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub found_done: bool,
}

/// What a job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Installing the system onto the box's disk, from the install stick, carrying the setup.
    Install,
    /// Adopting a switch or access point: the router sets it up itself, step by step (`steps`).
    Adopt,
    /// Upgrading the box, from an upgrade file on a USB stick or a version online, which is fetched
    /// first: writing the other slot, `progress` in percent, then restarting into it on trial.
    Upgrade,
    /// Upgrading the firmware of an adopted switch or access point (`item`, #416), step by step
    /// (`steps`).
    UpgradeDevice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed,
    /// Stopped as someone asked: an upgrade's Cancel.
    Cancelled,
}

/// How far a job has come: `done` of `total` steps. An install's are its phases; an upgrade's, the
/// percent of the new version written, of 100, the first half fetching it when it is online.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Progress {
    pub done: u32,
    pub total: u32,
}

/// How far an install has come, in order. It runs until the box restarts from its disk: the job
/// ends there, `done` once the stick is out, or `failed`, the live router going on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    /// The disk is being erased and laid out afresh.
    Erasing,
    /// The system is being copied onto it.
    Copying,
    /// The setup is put on it, and the box's firmware told to start from it.
    Finishing,
    /// The disk is ready: pull the USB stick, and the box restarts from its disk.
    RemoveStick,
}
