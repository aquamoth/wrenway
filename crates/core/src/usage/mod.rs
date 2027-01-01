//! What everything sent and received, kept over time (#386, #387).
//!
//! [`Tally`] turns the HAL's rising byte counters into amounts and keeps them: in slots of 5 minutes for
//! 3 days and of an hour for ever, or a year on a small disk (`room`), in a file of its own beside the
//! store (`file`, ADR 0018), and the latest readings in memory (`recent`). `history` tells them slice by slice for a live chart, and
//! `report` by the day, month and year.

mod file;
mod history;
mod recent;
mod report;
mod room;
mod slots;
mod tally;
#[cfg(test)]
mod tests;

pub use file::{Clock, FILE, Line, SCHEMA_VERSION, UNREADABLE, files};
pub use tally::{Carried, Tally, Whose};

use crate::state::{DeviceId, GroupId, InfrastructureId};

/// Whose traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Of {
    /// The whole home's, to and from the internet.
    Home,
    Device(DeviceId),
    Group(GroupId),
    /// A port's of an item of infrastructure, to and from wherever its cable leads.
    Port(InfrastructureId, u32),
}
