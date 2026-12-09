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
    /// Who started it; null when nobody was signed in.
    pub started_by: Option<Author>,
    /// When it started, by the appliance's clock.
    pub started_at: jiff::Timestamp,
    /// How far an install has come: null for any other job.
    pub phase: Option<InstallPhase>,
    /// The switch or access point an adoption adopts, by id: null for any other job.
    #[schema(value_type = Option<String>)]
    pub item: Option<crate::state::InfrastructureId>,
    /// The step an adoption is at, or failed at: null for any other job. `progress.done` counts
    /// the steps done.
    pub step: Option<AdoptionStep>,
    /// Why it failed, when it did.
    pub error: Option<String>,
}

/// What a job does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Installing the system onto the box's disk, from the install stick, carrying the setup.
    Install,
    /// Adopting a switch: the router sets it up itself, step by step (`step`).
    Adopt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed,
}

/// How far a job has come: `done` of `total` steps. An install's are its phases.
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

/// How far an adoption has come, in order (`POST /infrastructure/{id}/adopt`): each step is read back
/// before the next, and nothing is saved on the switch before the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdoptionStep {
    /// The router's port toward it carries the Infrastructure VLAN, and so does every switch between.
    WayUp,
    /// Nothing changed: it is as its driver knows it, its web UI (or an OpenWrt's ubus) as on a firmware
    /// adoption was tested on (#210).
    Inspect,
    /// Its VLANs: every group VLAN and the Infrastructure VLAN, over SNMP (an OpenWrt's over ubus).
    Vlans,
    /// Its ports by role, over SNMP (an OpenWrt's over ubus): trunks, the LAN untagged, disabled.
    Ports,
    /// A new admin password, which the router picked, over its web UI.
    Password,
    /// The router's SNMP community, read-only, and `public` removed, over its web UI. Nothing on an
    /// OpenWrt, which has no SNMP agent.
    Snmp,
    /// Its management on the Infrastructure VLAN, by DHCP, over its web UI.
    Management,
    /// The router waits until it answers through the router on the Infrastructure VLAN.
    Reached,
    /// Its settings saved, which a restart then keeps.
    Save,
}

impl AdoptionStep {
    /// Every step, in order.
    pub const ALL: [AdoptionStep; 9] = [
        AdoptionStep::WayUp,
        AdoptionStep::Inspect,
        AdoptionStep::Vlans,
        AdoptionStep::Ports,
        AdoptionStep::Password,
        AdoptionStep::Snmp,
        AdoptionStep::Management,
        AdoptionStep::Reached,
        AdoptionStep::Save,
    ];

    /// Whether it changes anything on the switch: a failure before its first change needs no undo.
    pub fn changes_the_switch(self) -> bool {
        !matches!(self, AdoptionStep::WayUp | AdoptionStep::Inspect)
    }

    /// Its number, from 1.
    pub fn number(self) -> u32 {
        AdoptionStep::ALL.iter().position(|s| *s == self).map_or(0, |at| at as u32 + 1)
    }

    /// What it does, as a log line and a failure say it.
    pub fn doing(self) -> &'static str {
        match self {
            AdoptionStep::WayUp => "Checking its way up",
            AdoptionStep::Inspect => "Checking its settings",
            AdoptionStep::Vlans => "Making its VLANs",
            AdoptionStep::Ports => "Setting its ports",
            AdoptionStep::Password => "Setting its admin password",
            AdoptionStep::Snmp => "Setting its SNMP community",
            AdoptionStep::Management => "Moving its management",
            AdoptionStep::Reached => "Waiting for it on the Infrastructure VLAN",
            AdoptionStep::Save => "Saving its settings",
        }
    }
}
