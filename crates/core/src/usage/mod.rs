//! What everything sent and received, kept over time.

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
