use serde::Serialize;

use crate::state::{InfrastructureId, WifiSpec};

/// The household's Wi-Fi: the one network everyone joins. There is one at most, so it has no id: its
/// path names it. It exists once the appliance has Wi-Fi to configure: in this build, once an access
/// point is trusted and isn't in the Black hole. Once it is in, it stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Wifi {
    pub spec: WifiSpec,
    pub status: WifiStatus,
}

/// What the appliance knows about the Wi-Fi. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WifiStatus {
    /// The access points that serve it, by their ids, in the order a scan first found them: every
    /// trusted access point that isn't in the Black hole. Each is set up by hand, so the router can't
    /// change its Wi-Fi: the owner sets this name and password on each of them.
    pub access_points: Vec<InfrastructureId>,
}
