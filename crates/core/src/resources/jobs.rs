use serde::{Deserialize, Serialize};

use super::Author;
use crate::state::{DeviceId, InfrastructureId};

/// A job's id: 1 for the first job since the appliance started, then one more for each. Jobs are
/// kept only while the appliance runs; what a job did is kept where it belongs (a scan's finds are
/// in `infrastructure` and `devices`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct JobId(pub String);

impl std::fmt::Display for JobId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A long action the appliance runs, such as a scan: started with one request that answers `202`
/// with the job, and followed on the `jobs` topic until it is done.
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
    /// Who started it; null when nobody was signed in.
    pub started_by: Option<Author>,
    /// When it started, by the appliance's clock.
    pub started_at: jiff::Timestamp,
    /// What a scan found, once it is done.
    pub result: Option<ScanResult>,
    /// How far an install has come: null for any other job.
    pub phase: Option<InstallPhase>,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// What a job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// A scan of the network for switches, access points and devices with a fixed address.
    Scan,
    /// Installing the system onto the box's disk, from the install stick, carrying the setup.
    Install,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed,
}

/// How far a job has come: `done` of `total` steps. A scan's steps are the addresses it reads. An
/// install's are its phases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Progress {
    pub done: u32,
    pub total: u32,
}

/// What a scan found: every switch and access point that answered, and every device that answered,
/// whether it was known already or not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ScanResult {
    pub infrastructure: Vec<InfrastructureId>,
    pub devices: Vec<DeviceId>,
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
