use serde::Serialize;

use crate::state::{InfrastructureId, WifiSpec};

/// The household's Wi-Fi: the one network everyone joins. There is one at most, so it has no id: its
/// path names it. A local radio or trusted access point outside the Black hole brings it in.
/// Once it is in, it stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Wifi {
    pub spec: WifiSpec,
    pub status: WifiStatus,
}

/// What the appliance knows about the Wi-Fi. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WifiStatus {
    /// The appliance if it has a radio, followed by trusted access points outside the Black hole
    /// in discovery order. Check each access point's adoption status for managed radio progress.
    pub access_points: Vec<InfrastructureId>,
}
