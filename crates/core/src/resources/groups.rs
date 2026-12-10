use serde::Serialize;

use super::Block;
use crate::state::{GroupId, GroupSpec};

/// An access group: a named set of devices that share the same network rules. Every device is in
/// exactly one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Group {
    pub id: GroupId,
    pub spec: GroupSpec,
    pub status: GroupStatus,
}

/// What the appliance works out about an access group. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct GroupStatus {
    /// Every appliance has it from the start (Home, Visitors, Untrusted and the Black hole): it
    /// can't be deleted. A group the owner created isn't.
    pub built_in: bool,
    /// Its name and its rules are the appliance's own (Visitors and Untrusted): it can't be renamed
    /// or given other rules.
    pub fixed: bool,
    /// Whether anything stops its devices' network access right now.
    pub access: Access,
    /// The block of one of its schedules that turns its internet off now (its access is `limited`,
    /// or `paused`, which outranks it); of several at once, the one that ends last. Null while none
    /// does.
    pub limited_by: Option<Block>,
    /// The next block of any of its schedules to start; null while none of its schedules is
    /// active, and while the appliance can't tell the time.
    pub next_block: Option<Block>,
}

/// Whether anything stops an access group's network access right now, as the appliance works it
/// out, so that every client shows the same.
//
// (A `//` comment, so it stays out of the OpenAPI document.) It is an enum because more is coming:
// a pause stops all network access, and a schedule's block turns the internet off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// Nothing stops it: its devices reach what its rules say.
    Free,
    /// A block of one of its schedules runs, and it isn't paused: its devices' internet is off, and
    /// everything else, the appliance's management included, stays as its rules say.
    Limited,
    /// It is paused (`spec.paused`): all its devices' network access is stopped, the appliance's
    /// management included, until someone resumes it. A pause outranks anything else that would
    /// stop it, a running block of a schedule included.
    Paused,
}
