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
    /// The appliance if it has a radio that isn't turned off (`on_router`), followed by trusted access points outside the Black hole
    /// in discovery order. Check each access point's adoption status for managed radio progress.
    pub access_points: Vec<InfrastructureId>,
    /// What the box's own radio can do, on a box with one; null on one without.
    #[schema(required = true)]
    pub built_in: Option<BuiltInRadio>,
    /// The country the appliance's time zone suggests the box is in (ISO 3166-1), for the owner to
    /// answer with; null where the time zone is of no country, or none is saved.
    #[schema(required = true, example = "NZ")]
    pub suggested_country: Option<String>,
}

/// What the box's own radio can do, as its hardware tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct BuiltInRadio {
    /// It serves one network at a time: the household's, and before Activate the setup Wi-Fi as one
    /// open network.
    pub one_network: bool,
    /// Its household Wi-Fi offers fast handover (802.11r).
    pub fast_handover: bool,
}
