use serde::{Serialize, Serializer};

use crate::state::{ScheduleId, ScheduleSpec};

/// A schedule: recurring blocks of time during which its access groups' internet is off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Schedule {
    pub id: ScheduleId,
    pub spec: ScheduleSpec,
    pub status: ScheduleStatus,
}

/// What the appliance works out about a schedule, from its spec and the time by the appliance's
/// clock. Only the appliance writes it. Both are null while the appliance can't tell the time: it
/// has not reached its hardware since it started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ScheduleStatus {
    /// The block that runs now, with the internet off; null while none does, and while the schedule
    /// is deactivated.
    pub running: Option<Block>,
    /// The next block to start; null while the schedule is deactivated.
    pub next: Option<Block>,
    /// The overrides made on its blocks that aren't over, earliest block first: each stays until
    /// its block, as scheduled, has ended.
    pub overrides: Vec<ScheduleOverride>,
}

/// An override of one of a schedule's blocks, as clients see it: what it does to which block. The
/// block is named by its `scheduled_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleOverride {
    /// The block doesn't run.
    Skip { block: Moment },
    /// The block starts at `start` instead.
    Delay { block: Moment, start: Moment },
    /// The block was ended early, at `end`.
    End { block: Moment, end: Moment },
}

/// One block of a schedule as it falls on the calendar: from `start` to `end`, the internet of the
/// schedule's access groups is off. Blocks are worked out from the schedules, their overrides and
/// the time whenever they are needed, never kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Block {
    /// The schedule it is a block of.
    pub schedule: ScheduleId,
    /// When it starts, after any override: a delayed block starts later than scheduled.
    pub start: Moment,
    /// When it ends.
    pub end: Moment,
    /// When it starts as scheduled: the same as `start` unless it was delayed. With the schedule,
    /// it names the block in an override (`POST /schedules/{id}/overrides`).
    pub scheduled_start: Moment,
}

/// A moment as the clocks at home show it: RFC 3339, with the offset of the appliance's time zone
/// at that moment, such as `2030-01-07T21:00:00-05:00`. Its date and time of day are the ones on
/// the wall, so a client shows them as they are.
//
// (A `//` comment, so it stays out of the OpenAPI document.) It wraps a `jiff::Zoned`, a time in a
// time zone, and writes it with its offset only: RFC 3339 has no place for the zone's name.
#[derive(Debug, Clone, PartialEq, Eq, utoipa::ToSchema)]
#[schema(value_type = String, format = DateTime, example = "2030-01-07T21:00:00-05:00")]
pub struct Moment(pub jiff::Zoned);

impl Serialize for Moment {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0.timestamp().display_with_offset(self.0.offset()))
    }
}
