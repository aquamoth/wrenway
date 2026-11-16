use serde::{Deserialize, Serialize};

/// A WAN's id. There is one WAN, `1`, for now.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct WanId(pub String);

impl WanId {
    /// The one WAN.
    pub fn first() -> Self {
        WanId("1".into())
    }
}

/// A way the appliance reaches the internet: a port with an upstream. There is one for now; `wans`
/// is a collection so that a second isn't ruled out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Wan {
    pub id: WanId,
    pub spec: WanSpec,
    pub status: WanStatus,
}

/// Which port the WAN is on. Until Activate the appliance picks it by itself: the first port whose
/// lease reaches the internet, or, with no internet anywhere, the first port that got a lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanSpec {
    /// The port, by the number printed on the box, from 1. Null while no port has a lease.
    #[schema(example = 2)]
    pub port: Option<u32>,
}

/// What the appliance observes on its WAN. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanStatus {
    /// True while the appliance can't tell yet what its ports see, such as while its HAL starts;
    /// `lease` and `internet` then say nothing.
    pub checking: bool,
    /// The lease an upstream DHCP server (a modem, or another router) gave the appliance on the WAN
    /// port. Null while there is none.
    pub lease: Option<WanLease>,
    /// Whether the internet check passes over the WAN: DNS resolves and HTTPS opens.
    pub internet: bool,
}

/// A DHCPv4 lease from the upstream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanLease {
    /// The address leased to the appliance.
    #[schema(example = "198.51.100.102")]
    pub address: String,
    /// The upstream gateway, when the lease names one.
    #[schema(example = "198.51.100.1")]
    pub gateway: Option<String>,
}
