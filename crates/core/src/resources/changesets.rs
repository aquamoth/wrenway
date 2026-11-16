use serde::Serialize;

use super::{Moment, Revision, RevisionId};

/// The confirm window: a risky change was applied at once, and it reverts unless the client that
/// made it confirms before the deadline. Every change made while it is open joins it, risky or not,
/// and restarts the 90 seconds: they are confirmed or reverted together. While it is open, every
/// client shows a warning. There is at most one at a time.
///
/// It has no `spec`: nobody sets it, a risky change opens it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ConfirmWindow {
    /// The window's id: the id of the first revision in it. A confirm names it, so that it never
    /// confirms another window than the one its client saw.
    pub id: RevisionId,
    pub status: ConfirmWindowStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ConfirmWindowStatus {
    /// The revisions pending in it, oldest first: applied, and reverted together unless confirmed.
    pub revisions: Vec<Revision>,
    /// The revision a revert returns to: the last one confirmed.
    pub reverts_to: RevisionId,
    /// When every change in it reverts unless it is confirmed, by the appliance's clock: 90 seconds
    /// after the latest of them was made.
    pub deadline: Moment,
}
