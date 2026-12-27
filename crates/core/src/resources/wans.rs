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

/// Which port the WAN is on: the one the owner set by hand, on any port of the box. Until the owner
/// does, the appliance picks it by itself: the first port whose lease reaches the internet, or, with
/// no internet anywhere, the first port that got a lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WanSpec {
    /// The port, by the number printed on the box, from 1. Null while there is no WAN: nobody set
    /// one by hand, and no port had a lease until Activate. An activated appliance then serves only
    /// the ports its owner's devices are on.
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
    /// Every port of the box, by the number printed on it: any of them can be made the WAN by hand.
    /// Empty while checking.
    #[schema(example = json!([1, 2, 3, 4]))]
    pub ports: Vec<u32>,
    /// The ports, other than the WAN's, where another router hands out addresses, such as an old
    /// router left on the LAN side, or an access point at its factory settings. Until Activate the
    /// appliance's own DHCP server serves nobody on the LAN untagged while one is there, and
    /// Activate waits until it stops (#318); from Activate on it is blocked (#312).
    #[schema(example = json!([3]))]
    pub other_routers: Vec<u32>,
    /// The appliance's own addresses on the LAN side in another DHCP server's range (#318): before
    /// Activate, while that server hands out addresses on a port that isn't the WAN, from private
    /// space only, so that a device on its network reaches setup there; and once it is silenced,
    /// until the appliance's lease there ends.
    pub held_addresses: Vec<HeldAddress>,
    /// Each DHCP server heard on a VLAN the appliance uses, tagged, on a port that isn't the WAN,
    /// before Activate (#319): the box is likely plugged into someone else's network. Meanwhile the
    /// appliance's own DHCP server serves nobody at all, and Activate waits until none has been heard
    /// for a while. Empty from Activate on.
    pub vlan_servers: Vec<VlanServer>,
}

/// A DHCP server heard on one VLAN behind one port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct VlanServer {
    /// The port it is behind.
    #[schema(example = 3)]
    pub port: u32,
    /// The VLAN ID it answers on.
    #[schema(example = 20)]
    pub vlan: u16,
}

/// An address the appliance holds in another DHCP server's range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct HeldAddress {
    /// The port that DHCP server is on.
    #[schema(example = 3)]
    pub port: u32,
    /// The address.
    #[schema(example = "192.168.1.152")]
    pub address: String,
    /// When the appliance drops it: when its lease there ends, unless it renews it first.
    pub until: jiff::Timestamp,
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
