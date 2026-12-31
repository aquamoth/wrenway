use serde::{Deserialize, Serialize};

use crate::{ClockReading, PluginStates, Time};

/// Something the HAL saw happen, unasked, on the observation stream.
///
/// Exactly one field is set, and its name says what kind of thing happened. (Varlink's interface
/// language has no enums that carry data, so each kind is an optional field. On the wire an
/// observation reads `{"lease": {...}}`.) New kinds are new optional fields.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Observation {
    // A device asked the appliance's DHCP server for an address and got this lease, or the HAL
    // reports again a lease the server holds (its `granted` tells which).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<Lease>,
    // What one port of the appliance sees upstream now: a lease from a DHCP server there (a
    // modem, or another router), or none, and whether the internet comes through it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<Upstream>,
    // A device, a switch or an access point came onto the network, or left it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence: Option<Presence>,
    // The HAL's clock reached the alarm the core set, or jumped: the time now, as Clock.Now would
    // answer. It is about its moment, so a core that starts observing later doesn't hear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clock: Option<ClockReading>,
    // The HAL read an area back, found it was no longer what the core handed it, and converged it
    // back, or failed to. It is about its moment, so a core that starts observing later doesn't
    // hear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<Drift>,
    // Every hardware address the HAL has heard on the box's ports since it started, as it is now: a
    // new report replaces the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard: Option<Heard>,
    // What one port of the box runs at now, and what it and the far end advertise: a new report for
    // a port replaces the one before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_speed: Option<PortSpeed>,
    // The RADIUS server answered a switch or an access point that asked for a hardware address,
    // accepting it. It is about its moment, so a core that starts observing later doesn't hear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<RadiusRequest>,
    // Tagged frames the box drops on its served ports, since the port they came in on doesn't carry
    // their VLAN, as it is now: a new report replaces the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped_vlans: Option<DroppedVlans>,
    // Every neighbour the HAL hears LLDP from on the box's ports now, as it is now: a new report
    // replaces the one before (#207).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lldp: Option<LldpNeighbours>,
    // What a device announced of itself on the network (contract version 61, #506): the latest for a
    // hardware address replaces the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub announced: Option<Announced>,
    // Every address the appliance holds on the LAN side in another DHCP server's range now
    // (contract version 46, #318): a new report replaces the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldAddresses>,
    // Every DHCP server the HAL hears on a VLAN it listens on now, tagged, on a served port
    // (contract version 47, #319): a new report replaces the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vlan_servers: Option<VlanServers>,
    // Every plugin the HAL has or was handed, and what each is doing now (contract version 50): a new
    // report replaces the one before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugins: Option<PluginStates>,
    // Every phone plugged into the box now (contract version 63, #507): a new report replaces the one
    // before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mobile: Option<MobileConnections>,
}

impl Observation {
    pub fn lease(lease: Lease) -> Self {
        Observation { lease: Some(lease), ..Observation::default() }
    }

    pub fn upstream(upstream: Upstream) -> Self {
        Observation { upstream: Some(upstream), ..Observation::default() }
    }

    pub fn presence(presence: Presence) -> Self {
        Observation { presence: Some(presence), ..Observation::default() }
    }

    pub fn clock(reading: ClockReading) -> Self {
        Observation { clock: Some(reading), ..Observation::default() }
    }

    pub fn drift(drift: Drift) -> Self {
        Observation { drift: Some(drift), ..Observation::default() }
    }

    pub fn heard(heard: Heard) -> Self {
        Observation { heard: Some(heard), ..Observation::default() }
    }

    pub fn port_speed(port_speed: PortSpeed) -> Self {
        Observation { port_speed: Some(port_speed), ..Observation::default() }
    }

    pub fn radius(request: RadiusRequest) -> Self {
        Observation { radius: Some(request), ..Observation::default() }
    }

    pub fn dropped_vlans(dropped: DroppedVlans) -> Self {
        Observation { dropped_vlans: Some(dropped), ..Observation::default() }
    }

    pub fn lldp(neighbours: LldpNeighbours) -> Self {
        Observation { lldp: Some(neighbours), ..Observation::default() }
    }

    pub fn announced(announced: Announced) -> Self {
        Observation { announced: Some(announced), ..Observation::default() }
    }

    pub fn held(held: HeldAddresses) -> Self {
        Observation { held: Some(held), ..Observation::default() }
    }

    pub fn vlan_servers(servers: VlanServers) -> Self {
        Observation { vlan_servers: Some(servers), ..Observation::default() }
    }

    pub fn plugins(states: PluginStates) -> Self {
        Observation { plugins: Some(states), ..Observation::default() }
    }

    pub fn mobile(connections: MobileConnections) -> Self {
        Observation { mobile: Some(connections), ..Observation::default() }
    }

    /// Whether it is about its moment only (a clock reading, a drift, a RADIUS request), so that a
    /// core that starts observing later doesn't hear it. Every other kind tells what is so now, and a
    /// new observer hears it first.
    pub fn is_momentary(&self) -> bool {
        self.clock.is_some() || self.drift.is_some() || self.radius.is_some()
    }
}

/// What the HAL found when it read an area back and the OS no longer matched what the core handed
/// it: someone or something changed it behind the HAL's back. The HAL converges the area back and
/// sends one drift per area per readback that found a difference. The core only logs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Drift {
    // The area, by its hook's name (`networks`, `reachability`, `internet_off`, `rate_limits`,
    // `dhcp`, `radius`), or `standing` for the standing rules the HAL keeps on its own.
    pub area: String,
    // What differed, in the HAL's words, for the log: with the process behind the change when the
    // HAL knows it.
    pub detail: String,
    // When the HAL found it, by its clock.
    pub seen: Time,
    // Whether the HAL put the area back as the core handed it.
    pub repaired: bool,
}

/// Whether a hardware address is on the network now, as the HAL sees it (on Linux, its neighbour
/// table): a device's, or a switch's or an access point's, which the HAL tells apart no more than
/// the network does. The HAL reports it when it changes, and at the start of the stream for every
/// address it sees now; one it has never reported is not on the network. A lease alone says nothing
/// about it: a device keeps its lease for hours after it leaves, and a switch with a fixed address
/// never asks for one.
///
/// While it is online, the report carries the IPv4 address it answered at, so the core can tell a
/// device with a fixed address, which never asks for a lease, and read it over SNMP; and the VLAN it
/// answered on, if any, so the core can tell a switch whose management is on the Infrastructure
/// network's VLAN from one still on the LAN untagged (#199). Heard at another address or on another
/// VLAN while online, it is reported again, with that one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Presence {
    // The hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // Whether it is on the network now.
    pub online: bool,
    // The IPv4 address it answered at, dotted (`192.0.2.10`), while it is online and the HAL knows
    // one; none when it is offline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ip_address: Option<String>,
    // The VLAN it answered on, by its ID, while it is online: a VLAN's device on the LAN side
    // (`lan.99`), as a switch or an access point whose management is on the Infrastructure network's
    // VLAN answers (#199). None on the LAN untagged (the bridge itself), and while it is offline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vlan: Option<u16>,
}

impl Presence {
    /// `hardware_address` is on the network now, heard at `ip_address`.
    pub fn online(hardware_address: impl Into<String>, ip_address: Option<String>) -> Self {
        Presence { hardware_address: hardware_address.into(), online: true, ip_address, vlan: None }
    }

    /// The same, answering on `vlan` (none: on the LAN untagged).
    pub fn on_vlan(self, vlan: Option<u16>) -> Self {
        Presence { vlan, ..self }
    }

    /// `hardware_address` is no longer on the network.
    pub fn offline(hardware_address: impl Into<String>) -> Self {
        Presence { hardware_address: hardware_address.into(), online: false, ip_address: None, vlan: None }
    }
}

/// What one port sees upstream, as it is now. Every port of the appliance listens for an upstream
/// DHCP server at the same time, so no port waits for another. A new report for a port replaces
/// the one before it.
///
/// A port is `listened` once the HAL has asked for an address on it, with its link up, for long
/// enough that any DHCP server there would have answered: the slowest ones ping an address for a few
/// seconds before they first offer it. Until then nobody can tell whether another router is there,
/// so the core serves the port no DHCP (until Activate), and the box never answers a DHCP client on
/// someone else's network.
///
/// The times in it are the HAL's, from when things happened, not from when the core hears of them:
/// a core that connects later, or again, hears the same times and so picks the same WAN.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Upstream {
    // The port, by the number printed on the box, from 1; or a phone, by its number from
    // [`MOBILE_FROM`] ([`MobileConnection`]).
    pub port: u32,
    // The lease the appliance's own DHCP client got on this port. Absent when nothing upstream
    // hands out addresses: no cable, the cable was pulled, or the far end is a device, not a router.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<UpstreamLease>,
    // Whether the HAL has listened on this port, since its link last came up, for long enough to
    // have heard any DHCP server there: false while the port has no link, and for a few seconds
    // after it comes up. A lease heard meanwhile is reported at once.
    #[serde(default)]
    pub listened: bool,
}

/// A lease an upstream DHCP server gave the appliance on one of its ports (DHCPv4), and whether the
/// internet comes through it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct UpstreamLease {
    // The IPv4 address leased to the appliance.
    pub address: String,
    // The gateway (router) the lease names, if it names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    // When the appliance got this lease, by the HAL's clock. A renewal of the same lease keeps it.
    pub obtained: Time,
    // Whether the internet check passes over this lease now: DNS resolves and HTTPS opens to the
    // host of the release manifest.
    pub internet: bool,
    // When the internet check first passed over this lease, by the HAL's clock; absent until it
    // has. It stays for as long as the lease lasts, even while the internet is down again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached_internet: Option<Time>,
    // The hardware address the DHCP server's offers come from on this port, lowercase, when the HAL
    // heard one (contract version 46, #318): the device that hands out addresses there. Absent when
    // the HAL heard no offer there itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_hardware_address: Option<String>,
}

/// The lowest number a phone gets ([`MobileConnection::number`]): above any port's.
pub const MOBILE_FROM: u32 = 101;

/// Every phone plugged into the box now, as it is now (contract version 63, #507). A new report
/// replaces the one before.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct MobileConnections {
    pub connections: Vec<MobileConnection>,
}

/// A phone plugged into the box over USB, which may share its mobile internet. While it does, what it
/// sees upstream comes as a port's does ([`Upstream`]), under its number.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct MobileConnection {
    // The number the HAL knows it by, from [`MOBILE_FROM`]: the same each time it is plugged in for as
    // long as the HAL runs, and never another phone's meanwhile.
    pub number: u32,
    // Its USB serial number, which tells the same phone next time; where it is plugged in, for one that
    // has none.
    pub serial: String,
    // Its model, as it names itself, such as `Pixel 7a`.
    pub name: String,
    // Whether it shares its internet now (USB tethering is on).
    pub sharing: bool,
    // The hardware address it has on the home's own network, lowercase, once the HAL has seen what it
    // sent out through the phone come back in from there: the phone then shares the home's own Wi-Fi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_address: Option<String>,
}

/// What a device announced of itself on the network (contract version 61, #506), over mDNS with a service of
/// its own: the name it shows its owner, such as `Kitchen printer`, and what it is. Any device may announce
/// anything, so it only suggests what to call it and how to draw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Announced {
    // The device's hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The name: one line of at most 64 characters, all printed.
    pub name: String,
    // What it is, where its services tell.
    pub kind: Option<AnnouncedKind>,
}

/// What a device is, by the services it announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum AnnouncedKind {
    // A TV, or what makes a screen one.
    Tv,
    Speaker,
    Printer,
}

/// Every address the appliance holds on the LAN side in another DHCP server's range, as it is now
/// (contract version 46, #318). Before Activate, while another DHCP server hands out addresses on a
/// LAN port, the core has the HAL hold one ([`crate::Dhcp::hold_addresses`]), so that the devices on
/// that server's network reach the appliance: its management and its mDNS answer there. Each is the
/// lease the server gave the appliance, renewed for as long as the core lists the port and the
/// server answers, and held until that lease would end. A new report replaces the one before.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct HeldAddresses {
    // Each address held, by its port.
    pub addresses: Vec<HeldAddress>,
}

/// One address the appliance holds in another DHCP server's range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct HeldAddress {
    // The port the server is on, by the number printed on the box.
    pub port: u32,
    // The IPv4 address, dotted: `192.168.1.152`.
    pub address: String,
    // Its prefix length, from the subnet mask the server named.
    pub prefix: u8,
    // When the lease ends, by the HAL's clock: the HAL drops the address then, unless it renewed it.
    pub until: Time,
}

/// A lease the appliance's DHCP server handed a device: granted to it just now, or one the server
/// already held, reported again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Lease {
    // The device's hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The IPv4 address leased to it.
    pub ip_address: String,
    // The name the device gave for itself, if it gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    // When the DHCP server granted it, by the HAL's clock, when the device just asked and got it: a
    // new lease, or a renewal (its end moved later). Absent for a lease the server already held,
    // reported again: to a core that starts observing, from the lease file the HAL reads, or as the
    // server tells its leases again when it starts or reloads. Such a report says nothing of when
    // the device last asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted: Option<Time>,
    // Whether the device asked again for an address, rather than renewed the one it holds (#182),
    // for a lease granted just now: it asked from scratch (a DHCPDISCOVER), or for the address it
    // had without holding it (a DHCPREQUEST without `ciaddr`, as a client sends once its link comes
    // back up). A device does that when it was plugged in again, maybe somewhere else; a renewal, a
    // DHCPREQUEST with `ciaddr`, unicast or broadcast, comes every minute or two and says nothing of
    // where the device is. Absent (false) for a renewal, and for a lease reported again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked_again: bool,
    // What the device's DHCP client sent the last time the HAL heard it ask for an address, renew
    // or rebind (#224), which tells the core what system it likely runs. Absent while the HAL hasn't
    // heard it ask since the HAL started, as for a lease read from the lease file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<DhcpClient>,
}

/// What a device's DHCP client sent when it asked (#224): the options that tell one client, and so
/// one operating system, from another. The core guesses the system; the HAL only reports.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DhcpClient {
    // Its vendor class identifier (option 60), as it sent it, such as `MSFT 5.0`,
    // `android-dhcp-14` or `udhcp 1.37.0`; absent when it sent none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_class: Option<String>,
    // The options it asked for (option 55, the parameter request list), by code, in the order it
    // asked for them; empty when it asked for none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parameter_request_list: Vec<u8>,
}

/// What the HAL has heard on the box's ports since it started: every hardware address a frame came
/// in from, but the box's own, each with the port a frame from it last came in on. A new report
/// replaces the one before, and a core that starts observing hears the latest first; a core that
/// connects asks it too ([`crate::Hal::heard_now`]), before it hands any area.
///
/// The HAL listens on every port from its start, whatever the port's role (the WAN, a served port,
/// one with another router on it), and hears a frame before anything else on the box sees it, so a
/// black-holed device is heard too, and so is a switch that only talks to other switches (LLDP,
/// spanning tree). It listens on the box's own radio the same way, while that serves a Wi-Fi: a
/// device on the box's own Wi-Fi is heard on no port (#275). It sends the first report, with nobody
/// in it, as soon as it listens, and another each time it hears a new address, or one it heard
/// already somewhere else (a device that moved to another port, or between a port and the Wi-Fi),
/// or its own address on the LAN changes.
/// A HAL that hasn't sent one isn't listening. Nothing is ever taken out: whoever left is still
/// heard, on the port it was last heard on, until the HAL starts again.
///
/// It is the fact the recovery's proof of presence rests on: the core decides from it whether one
/// device is alone with the box (`docs/design/first-boot.md`, "Regaining access"); and the one the
/// core works the box's links out from (`crates/core/src/wiring.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Heard {
    // Each hardware address heard, in the order the HAL first heard them.
    pub addresses: Vec<HeardAddress>,
    // The box's own hardware address on the LAN, lowercase, by which the core tells a switch's
    // uplink: the port that learned it (#443). Never among those heard. None while the HAL has no
    // LAN yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub box_address: Option<String>,
    // The phones plugged in, and what each port and each phone sees upstream, for a core that connects
    // while the home's internet goes over a phone (#507). Only in the answer to `heard_now`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phones: Vec<MobileConnection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub upstream: Vec<Upstream>,
}

/// One hardware address the HAL heard, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct HeardAddress {
    // The hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The port a frame from it last came in on, by the number printed on the box; none when it last
    // came in on the box's own radio: it is on the box's own Wi-Fi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u32>,
}

impl HeardAddress {
    /// `hardware_address`, last heard on `port` of the box.
    pub fn on_port(hardware_address: impl Into<String>, port: u32) -> Self {
        HeardAddress { hardware_address: hardware_address.into(), port: Some(port) }
    }

    /// `hardware_address`, last heard on the box's own Wi-Fi.
    pub fn on_wifi(hardware_address: impl Into<String>) -> Self {
        HeardAddress { hardware_address: hardware_address.into(), port: None }
    }
}

/// What one port of the box runs at now, and what it and the far end of its cable advertise, as
/// the NIC tells. The HAL reports every port as it starts observing, and a port again whenever any
/// of it changes: a cable plugged in or pulled, a speed negotiated anew. A new report for a port
/// replaces the one before it. The core compares the speeds: the HAL decides nothing from them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PortSpeed {
    // The port, by the number printed on the box, from 1.
    pub port: u32,
    // The speed its link runs at now, in Mbit/s. Absent while it has no link (no cable, or nothing
    // on at the far end), and when the NIC doesn't tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_mbps: Option<u32>,
    // Every speed this port advertises, in Mbit/s, fastest first, with a link or without; empty
    // when the NIC doesn't tell (a virtual NIC).
    #[serde(default)]
    pub advertised_mbps: Vec<u32>,
    // Every speed the far end advertises, in Mbit/s, fastest first, as the NIC heard it while
    // negotiating; empty while there is no link, and when the NIC doesn't tell.
    #[serde(default)]
    pub partner_mbps: Vec<u32>,
}

/// One port of the box's byte counters, as its NIC counts them since it came up (#344): the core
/// asks them every few seconds while a page shows the box's ports ([`crate::Hal::port_counters`]),
/// and works out each port's traffic from two of them. They only rise, but from 0 again when the NIC
/// does (a restart of the box, a USB NIC plugged in again).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PortCounters {
    // The port, by the number printed on the box, from 1.
    pub port: u32,
    // The bytes it received: what came in from the far end of its cable.
    pub received_bytes: u64,
    // The bytes it sent.
    pub sent_bytes: u64,
}

/// One device's bytes to and from the internet in one access group, as the box counts them
/// ([`crate::Hal::device_counters`]). They only rise; one that is lower
/// than before has started over from 0, as each does when the box restarts.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DeviceCounters {
    // The device's hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The access group its traffic passed as, by its id.
    pub group: String,
    // The bytes it sent to the internet: its upload, before its rate limit.
    pub sent_bytes: u64,
    // The bytes it received from the internet: its download.
    pub received_bytes: u64,
}

/// What one device carried to and from one server on the internet since the core last asked
/// ([`crate::Hal::server_counters`]), in an access group whose `sites` is on
/// ([`crate::AccessGroup::sites`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct ServerCounters {
    // The device's hardware (MAC) address, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The access group its traffic passed as, by its id.
    pub group: String,
    // The server, by the name the device knows it by, lowercase: `www.example.com`. The name in the
    // opening of its connection (TLS or QUIC), or else the last name the device looked up that was
    // answered with this server's address. The server's IPv4 address where nobody can tell a name.
    pub server: String,
    // The bytes the device sent to it.
    pub sent_bytes: u64,
    // The bytes it received from it.
    pub received_bytes: u64,
}

/// A request the RADIUS server accepted: a switch or an access point asked for a hardware address it
/// heard on one of its ports, as MAC authentication (MAB) does, and was answered with the VLAN the
/// RADIUS area gives it ([`crate::Radius`]). The HAL reports each one as it answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct RadiusRequest {
    // The switch or access point that asked, by its IPv4 address: one of the RADIUS area's clients.
    pub client: String,
    // The hardware (MAC) address it asked for, lowercase and colon-separated: `02:00:00:00:00:01`.
    pub hardware_address: String,
    // The port it heard it on, as it numbers its ports (RADIUS `NAS-Port`), when it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u32>,
    // The port it heard it on, as it names its ports (RADIUS `NAS-Port-Id`: `gi3`, `ether3`), when it
    // said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_id: Option<String>,
    // When the HAL answered it, by its clock.
    pub seen: Time,
}

/// The tagged frames the box drops on its served ports, as it is now (#192): frames that came in on
/// a port that doesn't carry their VLAN, which the box's bridge drops, so whatever sent them (a
/// switch or an access point set up with VLANs before the box's port to it is a trunk, or tagging a
/// VLAN that is none of the box's) is cut off and doesn't know it. The HAL hears them before
/// anything on the box drops them, as it hears every frame ([`Heard`]).
///
/// The HAL sends a report whenever it changes: a port and VLAN heard dropping frames anew, one heard
/// no more for a few minutes, or one whose port carries the VLAN now. A new report replaces the one
/// before, and a core that starts observing hears the latest first. Nothing is dropped while the
/// report is empty. The HAL decides nothing from it: what fixes it (trusting the switch, so its port
/// is a trunk, or setting the switch as its steps say) is the core's to tell.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DroppedVlans {
    // Each port and VLAN the box drops tagged frames on now, by port, then VLAN.
    pub dropped: Vec<DroppedVlan>,
}

/// One port and VLAN the box drops tagged frames on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct DroppedVlan {
    // The port the frames came in on, by the number printed on the box: a served port.
    pub port: u32,
    // The VLAN they were tagged with, which the port doesn't carry.
    pub vlan: u16,
    // The hardware (MAC) address the last of them came from, lowercase and colon-separated:
    // `02:00:00:00:00:01`.
    pub hardware_address: String,
}

/// Every neighbour the HAL hears LLDP from on the box's ports, as it is now (#207). A switch tells
/// what it is by LLDP every half minute or so, untagged, whatever VLAN its management is on and
/// whether it has an address or not: one still set up for someone else's network, whose every other
/// frame the box drops, is heard by it. The HAL hears it on the port before anything on the box
/// drops it, as it hears every frame ([`Heard`]), and never from the box's own hardware addresses.
///
/// The HAL sends a report whenever it changes: a neighbour heard anew, one that tells something else
/// now, and one that said nothing for as long as its last word said it stands (LLDP's time to live)
/// or said it leaves. A new report replaces the one before, and a core that starts observing hears
/// the latest first. The HAL decides nothing from it: what it is is the core's to tell.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct LldpNeighbours {
    // Each neighbour heard, by port, then hardware address.
    pub neighbours: Vec<LldpNeighbour>,
}

/// One neighbour the HAL hears LLDP from: what its latest word said.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct LldpNeighbour {
    // The port it is heard on, by the number printed on the box.
    pub port: u32,
    // The hardware (MAC) address its LLDP came from, lowercase and colon-separated:
    // `02:00:00:00:00:01`.
    pub hardware_address: String,
    // Its chassis ID: a hardware address as above, when it gives one, an address as text, or its text
    // as it gave it; as hex digits when that isn't text.
    pub chassis_id: String,
    // Its port the box is cabled to, as it names it (`10`, `gi10`, a hardware address), the same way.
    pub port_id: String,
    // Its name (System Name), when it gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_name: Option<String>,
    // What it is (System Description): its make, model and firmware, often, when it gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_description: Option<String>,
    // The address it is managed at, IPv4 dotted or IPv6, when it gives one: the first it gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub management_address: Option<String>,
    // What it does now (the enabled System Capabilities), when it tells: absent when its LLDP has no
    // capabilities at all, which is not the same as empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<LldpCapability>>,
    // Whether it says it is an endpoint by LLDP-MED (a phone, or another device at the network's
    // edge), not network connectivity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub med_endpoint: bool,
}

/// One of LLDP's System Capabilities (IEEE 802.1AB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, zlink::introspect::CustomType)]
#[serde(rename_all = "snake_case")]
#[zlink(rename_all = "snake_case")]
pub enum LldpCapability {
    // Something else.
    Other,
    // A repeater (a hub).
    Repeater,
    // A MAC bridge: a switch.
    Bridge,
    // A WLAN access point.
    AccessPoint,
    // A router.
    Router,
    // A telephone.
    Telephone,
    // A DOCSIS cable device: a cable modem.
    Docsis,
    // A station only: a computer, or another end device.
    Station,
    // A customer VLAN component: a VLAN-aware switch.
    CVlan,
    // A service VLAN component.
    SVlan,
    // A two-port MAC relay.
    TwoPortMacRelay,
}

impl LldpCapability {
    /// Each capability by its bit in the TLV, the lowest first.
    pub const BY_BIT: [LldpCapability; 11] = [
        LldpCapability::Other,
        LldpCapability::Repeater,
        LldpCapability::Bridge,
        LldpCapability::AccessPoint,
        LldpCapability::Router,
        LldpCapability::Telephone,
        LldpCapability::Docsis,
        LldpCapability::Station,
        LldpCapability::CVlan,
        LldpCapability::SVlan,
        LldpCapability::TwoPortMacRelay,
    ];
}

/// The live part of an observation stream, from a broadcast channel: each observation sent after
/// `receiver` subscribed, until the observer falls behind. A broadcast channel keeps only so many
/// observations for a slow observer, and one that missed some (a device going offline, a lease, a
/// port's upstream) can't tell what it missed, so the stream ends there, as it does when the HAL
/// goes away: the core observes again, hears what the HAL knows now, and hands it every area again.
pub fn live_until_behind<T: Clone + Send + 'static>(
    receiver: tokio::sync::broadcast::Receiver<T>,
) -> futures_util::stream::BoxStream<'static, T> {
    use futures_util::StreamExt;
    tokio_stream::wrappers::BroadcastStream::new(receiver)
        .take_while(|received| {
            if let Err(behind) = received {
                tracing::warn!("an observer fell behind ({behind}); ending its stream so it observes again");
            }
            std::future::ready(received.is_ok())
        })
        .filter_map(|received| std::future::ready(received.ok()))
        .boxed()
}

/// Every DHCP server the HAL hears on a VLAN the DHCP area has it listen on, tagged, on a port it
/// serves, as it is now (contract version 47, #319). On each such port the HAL asks for an address on
/// each of [`crate::Dhcp::listen_vlans`] as it asks untagged; a server that answers is reported until
/// it hasn't answered for 35 seconds, as an upstream lease is. Before Activate one there means the
/// box is likely cabled into someone else's network: the core has the appliance answer nobody
/// ([`crate::Dhcp::quiet_everywhere`]). A new report replaces the one before.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct VlanServers {
    // Each server heard, by its port and VLAN, lowest first.
    pub servers: Vec<VlanServer>,
}

/// A DHCP server the HAL heard on one VLAN of one port.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct VlanServer {
    // The port, by the number printed on the box.
    pub port: u32,
    // The VLAN ID it answered on.
    pub vlan: u16,
    // The hardware address its offers come from, lowercase: the device that hands out addresses
    // there, or a switch that relays them.
    pub hardware_address: String,
}

#[cfg(test)]
mod tests {
    use futures_util::StreamExt;
    use tokio::sync::broadcast;

    use super::*;

    #[tokio::test]
    async fn the_live_stream_follows_each_observation_sent() {
        let (live, receiver) = broadcast::channel(4);
        let mut stream = live_until_behind(receiver);

        live.send(1).unwrap();
        live.send(2).unwrap();

        assert_eq!(stream.next().await, Some(1));
        assert_eq!(stream.next().await, Some(2));
    }

    #[tokio::test]
    async fn an_observer_that_falls_behind_hears_what_it_read_then_its_stream_ends() {
        let (live, receiver) = broadcast::channel(2);
        let mut stream = live_until_behind(receiver);
        live.send(1).unwrap();
        assert_eq!(stream.next().await, Some(1));

        for n in 2..=4 {
            live.send(n).unwrap();
        }

        assert_eq!(stream.next().await, None, "it missed 2, so it hears nothing after it either");
    }

    #[tokio::test]
    async fn the_live_stream_ends_when_nothing_can_send_on_it_any_more() {
        let (live, receiver) = broadcast::channel::<u32>(2);
        let mut stream = live_until_behind(receiver);

        drop(live);

        assert_eq!(stream.next().await, None);
    }
}
