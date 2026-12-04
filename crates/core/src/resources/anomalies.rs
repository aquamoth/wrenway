use serde::{Deserialize, Serialize};

pub use crate::state::AnomalyKind;
use crate::state::ItemPort;

/// An anomaly: where the network doesn't carry out the appliance's plan for it, such as a reported
/// switch that doesn't put devices on their group's VLAN, or several devices sharing one port of a
/// reported switch. The appliance works anomalies out by itself ([`crate::plan`]); the owner may
/// accept one as the household's proper configuration (`PATCH /anomalies/{id}`), which closes it.
/// Separation by group subnet behind an inferred switch on the appliance's own port is the plan
/// there, never an anomaly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Anomaly {
    /// Its id: its kind and the item, or the item's port, it is on (`shared_port:1:3`,
    /// `no_group_vlan:1`). It stays while the anomaly does, and is the same should it come again.
    #[schema(example = "shared_port:1:3")]
    pub id: String,
    pub spec: AnomalySpec,
    pub status: AnomalyStatus,
}

/// What the owner said about an anomaly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AnomalySpec {
    /// Whether the owner accepted it as the household's proper configuration: then it is closed, and
    /// clients no longer show it. It stays accepted should it go and come again.
    pub accepted: bool,
}

/// What the appliance worked out about an anomaly. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AnomalyStatus {
    pub kind: AnomalyKind,
    /// The item it is on, with `port` null; or the port of the item it is on.
    pub on: ItemPort,
    /// Why, in words for the owner: what the network doesn't carry out, and what that means.
    #[schema(example = "Several devices share port 3, so they are kept apart by address only.")]
    pub why: String,
    /// What would fix it, where the appliance can tell.
    #[schema(example = "Give each its own port.")]
    pub fix: Option<String>,
}

/// What a client may change of an anomaly (`PATCH /anomalies/{id}`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AnomalySpecPatch {
    /// `true` accepts it, which closes it; `false` takes that back.
    #[serde(default)]
    pub accepted: Option<bool>,
}
