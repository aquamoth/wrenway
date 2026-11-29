use serde::Serialize;

use crate::state::{InfrastructureId, InfrastructureSpec};

/// A switch or an access point: the household's infrastructure, which devices connect through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Infrastructure {
    pub id: InfrastructureId,
    pub spec: InfrastructureSpec,
    pub status: InfrastructureStatus,
}

/// What the appliance observes about a switch or an access point. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct InfrastructureStatus {
    /// Its make and model, as it describes itself.
    #[schema(example = "Example GS-8 8-port switch")]
    pub model: Option<String>,
    /// Its hardware (MAC) address.
    #[schema(example = "02:00:00:00:00:21")]
    pub hardware_address: String,
    /// Its IPv4 address: where a scan last found it, or its latest lease when it asks for one since.
    #[schema(example = "192.0.2.21")]
    pub ip_address: String,
    /// Whether it is reachable now: the appliance sees its hardware address on the network, as it
    /// sees a device's (`online` of a device). False while no HAL is connected, since then the
    /// appliance sees nothing.
    pub online: bool,
    /// Whether the appliance can adopt it, and so configure it itself. Never in this build: adopting
    /// needs an adoption plugin, which comes later, so every switch and access point is set up by
    /// hand.
    pub adoptable: bool,
    /// The appliance's latest check of it since the appliance started (`POST
    /// /infrastructure/{id}/check`): whether it read it over SNMP at its address. It is trusted only
    /// once a check has passed.
    pub check: Check,
    /// When a scan first found it.
    pub first_seen: jiff::Timestamp,
    /// When a scan last found it.
    pub last_seen: jiff::Timestamp,
}

/// How the appliance's latest check of a switch or an access point went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// Not checked since the appliance started.
    Unchecked,
    /// The appliance read it over SNMP (v2c, community `public`) at its address.
    Passed,
    /// Nothing answered at its address, or something else did.
    Failed,
}
