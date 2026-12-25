use serde::Serialize;

use crate::state::{self, DeviceId, InfrastructureId, InfrastructureKind};

/// An item of infrastructure, which devices connect through: the appliance itself (`appliance`), a
/// switch or an access point found, or an inferred switch the appliance works out from what it
/// hears on its ports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Infrastructure {
    pub id: InfrastructureId,
    pub spec: Spec,
    pub status: InfrastructureStatus,
}

/// What is set for an item of infrastructure: what it is, its name, and for a switch or an access
/// point found, what people set for it (see [`state::InfrastructureSpec`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[schema(as = InfrastructureSpec)]
pub struct Spec {
    /// What it is: the appliance, an inferred switch, or what it answered over SNMP.
    /// Nobody sets it.
    pub kind: InfrastructureKind,
    /// The name people know it by. A switch or an access point found gives its own until people
    /// name it; the appliance is the Router, and an inferred switch is named after the port it is
    /// behind.
    #[schema(example = "Hall switch")]
    pub name: String,
    /// Whether a switch or an access point is in the Black hole: everything it sends is logged and
    /// dropped, whatever its trust, which it keeps for when it is taken out again. A switch or an
    /// access point is in no access group: one trusted is in the Infrastructure network, one nobody
    /// trusted yet has Untrusted's rules for its own traffic. Null for the appliance and an inferred
    /// switch.
    pub black_hole: Option<bool>,
    /// Whether a switch or an access point is trusted, and so Reported: the household's, so the
    /// appliance relies on what it reads from it, answers its RADIUS requests and puts it in the
    /// Infrastructure network, with an address in its subnet. One reached by cable is trusted from the
    /// moment it is found (#203), until the owner untrusts it (`false`), which stays until the owner
    /// trusts it again, heard again or after a restart (#208). One reached over Wi-Fi
    /// (`status.over_wifi`: an extender, or behind one) is trusted only once the owner trusts it,
    /// then set up by hand, then checked. The appliance shows it and reports what it can read from
    /// it, but never configures it. One nobody trusted yet is read too, but only to place it. Trust
    /// goes outward from the appliance, one hop at a time: one behind a switch or an access point
    /// nobody trusted yet can't be trusted until that one is. Null for the appliance and an inferred
    /// switch.
    pub trusted: Option<bool>,
    /// The ports of a switch whose PoE the owner turned off (#237), in order: the router keeps them
    /// off on an adopted switch whose driver sets PoE (`status.adoption.sets_poe`), and every other
    /// port with PoE on. Empty for anything else.
    pub poe_off: Vec<u32>,
}

impl From<state::InfrastructureSpec> for Spec {
    fn from(spec: state::InfrastructureSpec) -> Self {
        Spec {
            kind: spec.kind,
            name: spec.name,
            black_hole: Some(spec.black_hole),
            trusted: Some(spec.trusted),
            poe_off: spec.poe_off.into_iter().collect(),
        }
    }
}

/// What the appliance observes about an item of infrastructure. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct InfrastructureStatus {
    /// Whether to include this item in lists and maps. Hidden items still have a resource.
    pub shown: bool,
    /// The untrusted switch or access point nearest the router that must be trusted first.
    pub waits_for: Option<InfrastructureId>,
    /// Its make and model, as it describes itself.
    #[schema(example = "Example GS-8 8-port switch")]
    pub model: Option<String>,
    /// A switch's or an access point's hardware (MAC) address.
    #[schema(example = "02:00:00:00:00:21")]
    pub hardware_address: Option<String>,
    /// Its IPv4 address: a switch's or an access point's where it last answered, or its latest
    /// lease when it asks for one since; the appliance's on the LAN. Null for an inferred switch.
    #[schema(example = "192.0.2.21")]
    pub ip_address: Option<String>,
    /// Whether it is reachable now: the appliance sees a switch's or an access point's hardware
    /// address on the network, as it sees a device's (`online` of a device), or, for one at no
    /// address, hears it on a box port by its LLDP or its tagged frames; an inferred switch while
    /// any address heard behind it is; the appliance while it reaches its hardware. False while no HAL
    /// is connected, since then the appliance sees nothing.
    pub online: bool,
    /// Whether it hands out addresses on the LAN, before Activate (#318): another DHCP server, by the
    /// hardware address its offers come from. Meanwhile the appliance serves nobody on the LAN
    /// untagged, and Activate waits until its DHCP is off: adopting it turns it off.
    pub dhcp_server: bool,
    /// Whether the appliance ever reached a switch or an access point over an access point's Wi-Fi
    /// (#203): it is an extender, or behind one. Only such a one waits for the owner's trust; one
    /// reached by cable is trusted from the moment it is found. Whether one is reached by cable isn't
    /// known as it is found, so this is false until an access point lists it, or one on its way up,
    /// among its Wi-Fi clients, and stays true from then on. False for the appliance and an inferred
    /// switch.
    pub over_wifi: bool,
    /// Whether the appliance can adopt it now, and so set it up itself (`POST
    /// /infrastructure/{id}/adopt`): `adoption.state` is `offered`.
    pub adoptable: bool,
    /// Adoption (#205), for a trusted switch reached by cable whose model the appliance can adopt (a
    /// GS1900, by its device profile), once it has read it: whether it is offered, why not, how one
    /// under way or past went, and the admin password the appliance gave it. Null for any other, and
    /// for one not read yet.
    pub adoption: Option<Box<Adoption>>,
    /// The appliance's latest check of a switch or an access point since the appliance started
    /// (`POST /infrastructure/{id}/check`, only once it is trusted): whether it read it over SNMP at
    /// its address with the router's community, read-only, while it no longer answers `public` (#194),
    /// and whether every step it can read back is done: no port of it has VLAN settings other than its
    /// steps say, and its management answers on the Infrastructure VLAN, not on the LAN untagged
    /// (#199). That confirms its hand setup. Null for the appliance and an inferred switch.
    pub check: Option<Check>,
    /// Why the latest check failed, while it did (#194); null otherwise.
    pub check_failure: Option<CheckFailure>,
    /// When a switch or an access point was first found.
    pub first_seen: Option<jiff::Timestamp>,
    /// When a switch or an access point last answered.
    pub last_seen: Option<jiff::Timestamp>,
    /// Its ports, as far as the appliance can tell, in order: the appliance's own, every one its HAL
    /// names (none while no HAL is connected); a switch's or an access point's, reported or not
    /// trusted yet, as it last told over SNMP (its bridge ports; none until it has answered). An
    /// inferred switch's can't be told.
    pub ports: Vec<Port>,
    /// What a switch or an access point must be set to, by hand from its own settings page, for
    /// the appliance's plan: worked out from its links ([`crate::plan`]). Only for one the owner trusted
    /// (#191): set up before, its last step would move its management onto the Infrastructure VLAN,
    /// which its way up carries only once it is trusted. A trusted one whose ports by role aren't known
    /// (not read yet, or its way up not known) has every step but those: `trunks`, `mab` and
    /// `untagged` empty, and no port with a `role`, so it is set up by rule. Null for one nobody
    /// trusted yet, for one in the Black hole, and for anything else.
    pub hand_setup: Option<HandSetup>,
}

/// One port of an item of infrastructure: what it runs at, and what is on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Port {
    /// Its number, as printed on the item.
    pub port: u32,
    /// Whether it is the WAN's port (the appliance's only).
    pub wan: bool,
    /// Whether it is an access point's Wi-Fi rather than a cable's port.
    pub wifi: bool,
    /// The speed it runs at now, in Mbit/s. Absent while it has no link, and where its NIC (or the
    /// switch) doesn't tell.
    pub speed_mbps: Option<u32>,
    /// The fastest speed both it and the far end advertise, in Mbit/s: what the cable could run at.
    /// Absent where its NIC doesn't tell, and on a switch's port, which doesn't over SNMP.
    pub both_can_mbps: Option<u32>,
    /// The item its link is to, by id: a switch, an access point or an inferred switch; on a switch's
    /// uplink, the item nearer the appliance (`appliance` for the appliance itself; see `links`).
    #[schema(value_type = Option<String>)]
    pub link: Option<InfrastructureId>,
    /// The one device alone on it, by id.
    #[schema(value_type = Option<String>)]
    pub device: Option<DeviceId>,
    /// What the appliance's plan has it set to, on a reported switch or access point (see `hand_setup`).
    /// Null on the appliance's own ports, which it sets up itself, and on anything else.
    pub role: Option<PortRole>,
    /// Its PoE, as its switch last told it over SNMP (POWER-ETHERNET-MIB, #237). Null on a port
    /// without PoE, and where the switch doesn't tell.
    pub poe: Option<PortPoe>,
    /// Its traffic, in bits per second, between its last two readings of its byte counters (#340),
    /// its switch's or, on the appliance, its NIC's (#344): every 2 minutes, or every few seconds
    /// while a page watches its item (`POST /infrastructure/{id}/watch`). Null until it has two
    /// readings, after a counter went backwards (its switch or the box restarted), and where its
    /// switch doesn't tell its counters.
    pub traffic: Option<PortTraffic>,
}

/// A port's traffic rate, between its last two readings (#340).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PortTraffic {
    /// Bits per second it received: what came in from the device or switch on it.
    #[schema(example = 12_400_000)]
    pub in_bps: u64,
    /// Bits per second it sent toward it.
    #[schema(example = 830_000)]
    pub out_bps: u64,
}

impl From<crate::traffic::Rate> for PortTraffic {
    fn from(rate: crate::traffic::Rate) -> Self {
        PortTraffic { in_bps: rate.in_bps, out_bps: rate.out_bps }
    }
}

/// A port's PoE, as its switch tells it (#237). How much power it draws isn't told per port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PortPoe {
    /// Whether PoE is turned on for it.
    pub on: bool,
    /// What it is doing.
    pub power: PoePower,
    /// The class of the device it powers, 0 to 4, while it powers one; null otherwise.
    #[schema(example = 4)]
    pub class: Option<u8>,
}

/// What a port's PoE is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoePower {
    /// It is turned off.
    Off,
    /// It looks for a device to power: nothing that takes power is plugged in.
    Searching,
    /// It powers a device.
    Delivering,
    /// It found a fault.
    Fault,
}

impl From<wrenway_adoption::Poe> for PortPoe {
    fn from(poe: wrenway_adoption::Poe) -> Self {
        use wrenway_adoption::PoePower as Read;
        let power = match poe.power {
            Read::Off => PoePower::Off,
            Read::Searching => PoePower::Searching,
            Read::Delivering => PoePower::Delivering,
            Read::Fault => PoePower::Fault,
        };
        PortPoe { on: poe.on, power, class: poe.class }
    }
}

/// What the appliance's plan has a port of a reported switch or access point set to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PortRole {
    /// A trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged, no MAC
    /// authentication. On a port with a link
    /// to the appliance, another switch or an access point.
    Trunk,
    /// MAC authentication (MAB) against the appliance's RADIUS server, which puts the device on its
    /// group's VLAN; on an access point's Wi-Fi, a VLAN per client from RADIUS. On every other port.
    Mab,
    /// The LAN untagged, with no MAC authentication: on a port with an inferred switch behind it,
    /// and on every port but the trunks of a model known to lack MAC authentication
    /// (`mac_authentication` `unsupported`), whose devices are kept apart by their group subnets
    /// only.
    Untagged,
    /// Disabled by hand: on a port with a link to a switch or an access point in the Black hole, so
    /// that nothing comes through it (#180).
    Disabled,
}

/// What a switch or an access point must be set to, by hand from its own settings page: its
/// ports by role, and the appliance's RADIUS server, which answers its MAC authentication and sends
/// it a RADIUS Disconnect when a device on it moves to another access group. Its ports by role are
/// empty while they aren't known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct HandSetup {
    /// The SNMP community it is to answer, read-only, with SNMP v2c, in place of `public` (#194): the
    /// router's own, which it reads every switch and access point it trusts with. Null until the
    /// appliance has picked it.
    pub snmp_community: Option<String>,
    /// The ports that are trunks: the LAN untagged (VLAN 1), every VLAN of `vlans` tagged.
    pub trunks: Vec<u32>,
    /// The VLANs a trunk carries tagged: every access group's group VLAN and the Infrastructure
    /// network's (`infrastructure_vlan`).
    pub vlans: Vec<u16>,
    /// The Infrastructure network's VLAN, which its management address goes on: the network of the
    /// switches and access points the owner trusted. Null until the appliance has picked it, and for a
    /// model managed on the LAN, untagged, whose management stays there (#292).
    #[schema(example = 99)]
    pub infrastructure_vlan: Option<u16>,
    /// The Infrastructure network's subnet, which the appliance's DHCP server hands it an address
    /// from (recommended), or which a fixed address is in. Null until the appliance has picked it, and
    /// for a model managed on the LAN (#292).
    #[schema(example = "192.168.61.0/24")]
    pub infrastructure_subnet: Option<String>,
    /// The ports with MAC authentication (MAB) against the appliance; an access point's Wi-Fi among
    /// them takes a VLAN per client from RADIUS.
    pub mab: Vec<u32>,
    /// The ports left on the LAN untagged, with no MAC authentication: an inferred switch is behind.
    pub untagged: Vec<u32>,
    /// The ports to disable: a switch or an access point in the Black hole is behind (#180).
    pub disabled: Vec<u32>,
    /// The appliance's RADIUS server: its address in the Infrastructure network, or on the LAN while
    /// that isn't picked yet. Null until the appliance has picked its LAN subnet.
    #[schema(example = "192.168.61.1")]
    pub radius_server: Option<String>,
    /// The port the RADIUS server answers on (UDP).
    #[schema(example = 1812)]
    pub radius_port: u16,
    /// The secret it shares with the appliance's RADIUS server. Null until the appliance has picked
    /// it.
    pub radius_secret: Option<String>,
    /// The port it takes a RADIUS Disconnect (dynamic authorization) on from the appliance (UDP), to be
    /// turned on.
    #[schema(example = 3799)]
    pub disconnect_port: u16,
    /// Whether it is an extender (#174): an access point that joins the network's Wi-Fi in extender
    /// mode as its way up, carrying the LAN untagged and every VLAN of `vlans` tagged over it, in
    /// place of a trunk port.
    pub extender: bool,
    /// Whether its model can do MAC authentication (MAB), as far as the appliance knows from its
    /// model (#193): `unsupported` for a model known to lack it, which needs no MAB, RADIUS or RADIUS
    /// Disconnect step (`mab` is empty, and its ports but the trunks are `untagged`), so its devices
    /// keep their group subnets but get no group VLAN of their own there; `unknown` for any other,
    /// whose MAB steps apply only if it can do it.
    pub mac_authentication: MacAuthentication,
}

/// Whether a switch's or an access point's model can do MAC authentication (MAB), as far as the
/// appliance knows. No standard MIB tells it, so it comes from the registered adoption drivers'
/// declared model profiles ([`crate::adoption::Catalog`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MacAuthentication {
    /// Its model isn't known: the steps ask for MAB, RADIUS and RADIUS Disconnect if it can do MAB.
    Unknown,
    /// Its model is known to lack MAC authentication.
    Unsupported,
}

/// How the appliance's latest check of a switch or an access point went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Check {
    /// Not checked since the appliance started.
    Unchecked,
    /// The appliance read it over SNMP (v2c) at its address with the router's community, which may
    /// only read, and it no longer answers `public`; and every step the router can read back is done:
    /// its ports' VLAN settings are as its steps say, and its management is on the Infrastructure VLAN
    /// (#199).
    Passed,
    /// It didn't pass: `check_failure` says why.
    Failed,
}

/// Why the latest check of a switch or an access point failed (#194, #199).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct CheckFailure {
    pub reason: CheckReason,
    /// Why, and what to do, for people.
    #[schema(example = "It still answers the SNMP community public. Turn public off.")]
    pub why: String,
    /// For `ports`, the ports whose VLAN settings aren't as its steps say, in order; empty otherwise.
    pub ports: Vec<u32>,
    /// For `management_vlan`, the Infrastructure network's VLAN its management is to be on; null
    /// otherwise.
    #[schema(example = 99)]
    pub vlan: Option<u16>,
}

impl CheckFailure {
    /// A failure for `reason` that names no port or VLAN.
    pub fn new(reason: CheckReason, why: String) -> Self {
        CheckFailure { reason, why, ports: Vec::new(), vlan: None }
    }
}

/// What failed a check of a switch or an access point, the first that did: what SNMP answers first,
/// then its ports, then its management.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckReason {
    /// Nothing answered SNMP at its address, with the router's community or `public`.
    NoAnswer,
    /// Something else answered at its address: another device took it.
    SomethingElse,
    /// It still answers the community `public`, as it came, which anyone who reaches it may read
    /// with, often write.
    Public,
    /// The router's community may write: a write of `sysLocation`, as it is, was accepted.
    Writes,
    /// A port's VLAN settings, read back over SNMP, aren't what its steps say (#199): the anomaly
    /// `vlan_settings` is on it. `ports` names them.
    Ports,
    /// Its management answers the box on the LAN untagged, not on the Infrastructure network's VLAN
    /// (#199): the anomaly `management_vlan` is on it. `vlan` names that VLAN.
    ManagementVlan,
    /// An adopted device showed another identity key (TLS certificate or SSH host key) than the one
    /// pinned when it was adopted (#218): replaced or reset. The router sent it nothing.
    Pin,
    /// An adopted device the router signs in to refused the password the router gave it.
    Password,
}

/// Why an offered adoption is untested and needs an explicit go-ahead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UntestedKind {
    /// Its model matches a driver family, but wasn't tested itself.
    UntestedModel,
    /// Its firmware version isn't among those tested for this model.
    UntestedFirmware,
}

/// Warning for an untested model or firmware offered with an explicit go-ahead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct UntestedAdoption {
    pub kind: UntestedKind,
    /// Plain one-line warning for the owner.
    #[schema(example = "Untested firmware (V2.80): adopt anyway, or set it up by hand.")]
    pub warning: String,
}

/// Adoption of a switch or access point the appliance can adopt (#205): it sets the device up
/// itself, rather than the owner by hand, step by step through its driver, and commits only once
/// the router reaches it on the Infrastructure network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Adoption {
    /// Only this uplink accepts DHCP server replies and router advertisements on the bridge.
    /// Absent when the driver cannot verify the guard against the current wiring.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guarded_uplink: Option<u32>,
    /// The driver has no usable DHCP and IPv6 router advertisement guard on this device.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub guard_unavailable: bool,
    /// On an adopted switch whose driver sets PoE (#237): the owner may turn each port's PoE off or on
    /// (`poe` in `PATCH /infrastructure/{id}`), and the router keeps it so with its ports.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sets_poe: bool,
    /// Last check of the Wi-Fi on an adopted access point after activation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radio: Option<RadioStatus>,
    /// On an adopted switch whose ports the router sets itself (#259): how that goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ports: Option<PortsStatus>,
    pub state: AdoptionState,
    /// Present when the model or firmware wasn't tested for adoption: the owner must confirm
    /// explicitly (`confirm_untested: true`) to proceed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub untested: Option<UntestedAdoption>,
    /// An adoption that changed it didn't finish: it has the password the router set, or still its
    /// factory one. The owner gets it from the admin-password endpoint, across restarts, until it is
    /// adopted or found back at its factory settings (#309).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recovery_password_available: bool,
    /// Adopt asks for the password on its label (`label_password`): each unit has its own.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asks_label_password: bool,
    /// Try again (#258): the last adoption failed part-way, and another `adopt` picks it up where it
    /// failed, signed in with the admin password it set, skipping each step it finds done.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
    /// What the router last saw of it while the last adoption waited for it, for people: where it
    /// answered, on which VLANs.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "Last seen on VLAN 99, at 192.0.2.40, not answering the router there.")]
    pub last_seen: Option<String>,
    /// Why it isn't offered, or why the last adoption failed and what to do, for people; null while
    /// it is offered, under way or adopted.
    #[schema(example = "It isn't at its factory settings.")]
    pub why: Option<String>,
    /// While the router adopts another device, one at a time (#354): on one offered, or that Try
    /// again picks up, what to wait for, for people. `adopt` is refused (409 `adopting`) meanwhile.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "Wait while the router adopts Switch 2.")]
    pub waits: Option<String>,
    /// Its firmware, as it tells it, where it does; of one adopted the version alone.
    #[schema(example = "V2.90(AAZI.3)")]
    pub firmware: Option<String>,
    /// On an adopted one (#416): the newer firmware there is for it, and how its last upgrade went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upgrade: Option<DeviceUpgrade>,
    /// The adoption under way, or the last one since the appliance started, by its job's id.
    #[schema(value_type = Option<String>)]
    pub job: Option<crate::resources::JobId>,
    /// The user the admin password the router gives it signs in as, on its own settings page:
    /// `admin` on a GS1900, `root` on OpenWrt; null for a model the router doesn't know.
    #[schema(example = "admin")]
    pub user: Option<String>,
}

/// The newer firmware there is for an adopted switch or access point (#416), as last looked up
/// (`POST /infrastructure/{id}/firmware/check`), and how its last upgrade went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct DeviceUpgrade {
    /// The version the router offers: null while it knows of none, or can't look for its model.
    pub newer: Option<NewerFirmware>,
    /// It is being upgraded now, by the job `job`.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub upgrading: bool,
    /// Its maker's site couldn't be read the last time: what is told is from before.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unreachable: bool,
    /// Why its last upgrade failed, for people, until one works.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "The upgrade to 25.12.7 failed: it didn't come back.")]
    pub failure: Option<String>,
    /// The upgrade under way, or the last one since the appliance started, by its job's id.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<String>)]
    pub job: Option<crate::resources::JobId>,
}

/// A version newer than the one a switch or an access point runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct NewerFirmware {
    #[schema(example = "V2.90(AAZI.4)")]
    pub version: String,
    /// Whether the router can install it (`POST /infrastructure/{id}/upgrade`); otherwise the owner
    /// does, on the device's own settings page.
    pub installs: bool,
}

/// Whether an access point model supports a Wi-Fi capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WifiFeatureSupport {
    /// Supported out of the box on this model.
    Supported,
    /// Depends on what is installed or enabled on the device (detected at sync).
    DependsOnDevice,
    /// Not supported by this model or driver.
    Unsupported,
}

/// What Wi-Fi features an adopted access point's model supports, from its driver manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct WifiCapabilities {
    /// Per-device group separation over Wi-Fi.
    pub group_vlans: WifiFeatureSupport,
    /// Fast handover between access points (802.11r).
    pub fast_handover: WifiFeatureSupport,
    /// Whether the router restores hand edits made directly on the access point.
    pub restores_hand_edits: bool,
    /// Whether the router reads connected Wi-Fi clients and signal from the access point.
    pub reads_clients: bool,
}

/// The last attempt to apply the shared Wi-Fi. A stale access point can still
/// be broadcasting the previous password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct RadioStatus {
    /// It broadcasts the shared Wi-Fi as it is now.
    pub current: bool,
    /// The shared Wi-Fi changed, or was never set on it, and setting it is under way: no failure.
    pub updating: bool,
    /// Why the last attempt to set the shared Wi-Fi on it failed, if it did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    pub group_vlans: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_handover: Option<bool>,
    pub restored: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<WifiCapabilities>,
}

/// How an adopted switch's ports follow the plan (#259): the router sets them itself whenever the
/// plan for it changes, and puts back a port set otherwise by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PortsStatus {
    /// Its ports differ from the plan, or the router hasn't set them to it yet, and setting them is
    /// under way: no failure. One that doesn't answer is set once it does.
    pub updating: bool,
    /// Why the router couldn't set its ports to the plan, though it answered: the anomaly on each
    /// port that differs says what to do by hand.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
    /// Its ports whose VLAN settings, as last read back, differ from the plan.
    pub ports: Vec<u32>,
}

/// Where a device stands with adoption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdoptionState {
    /// It is at its factory settings: the owner may adopt it (`untested` is set when an explicit
    /// go-ahead is required).
    Offered,
    /// An adoption runs (`job`).
    Adopting,
    /// The appliance adopted it, and saved its settings on it.
    Adopted,
    /// The owner un-adopted it (#364): the appliance sets nothing on it, and its settings and its admin
    /// password are as the appliance left them. It can be taken up again as it is (`adopted` in `PATCH
    /// /infrastructure/{id}`).
    Unadopted,
    /// The last adoption failed. See `why` for what changed and how to recover.
    Failed,
    /// It isn't at its factory settings, so it isn't offered: set it up by hand, or reset it first.
    NeedsFactoryReset,
    /// It could be adopted, but where it, or another switch or access point on the same box port, is
    /// cabled isn't known yet (#221): its ports' roles would be guessed. `why` says it waits.
    Placing,
    /// It could be adopted, but a switch between it and the router isn't adopted or set up yet
    /// (#221): switches are adopted nearest the router first. `why` names the one to adopt first.
    AfterAnother,
}
