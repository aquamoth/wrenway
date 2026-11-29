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
    /// The IPv4 address a scan last found it at.
    #[schema(example = "192.0.2.21")]
    pub ip_address: String,
    /// Whether the appliance can adopt it, and so configure it itself. Never in this build: adopting
    /// needs an adoption plugin, which comes later, so every switch and access point is set up by
    /// hand.
    pub adoptable: bool,
    /// When a scan first found it.
    pub first_seen: jiff::Timestamp,
    /// When a scan last found it.
    pub last_seen: jiff::Timestamp,
}
