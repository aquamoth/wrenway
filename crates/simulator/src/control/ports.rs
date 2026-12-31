//! `org.wrenway.simulator.Ports`: what is on the far end of each of the appliance's ports.

use std::{net::Ipv4Addr, sync::Arc};

use serde::{Deserialize, Serialize};
use wrenway_hal::{
    DroppedVlan, LldpCapability, LldpNeighbour, MobileConnection, MobileConnections, PortSpeed, Upstream,
    UpstreamLease, VlanServer, VlanServers,
};

use crate::{phones::PluggedIn, world::World};

pub struct PortsInterface(pub Arc<World>);

/// What the port sees upstream now, as the simulator reported it to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Reported {
    pub upstream: Upstream,
}

/// The DHCP servers heard on a VLAN behind a port now, as the simulator reported them to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct OnVlans {
    pub vlan_servers: VlanServers,
}

/// What a port runs at now, as the simulator reported it to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Running {
    pub port_speed: PortSpeed,
}

/// What `port-traffic` set: the rate one of the box's ports carries, in bits per second.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Carrying {
    pub port: u32,
    pub in_bps: u64,
    pub out_bps: u64,
}

/// What the box hears of a switch it can't reach, on its port, as the simulator reported it to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct HeardOnPort {
    pub lldp: Option<LldpNeighbour>,
    pub dropped_vlan: Option<DroppedVlan>,
}

/// How a phone is from now on.
#[derive(Debug, Clone, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct PhoneNow {
    // Whether it is plugged into the box; the rest says nothing for one that isn't.
    pub plugged_in: bool,
    // Whether it shares its internet.
    pub shares: bool,
    // Whether its mobile internet works.
    pub internet: bool,
    // Its hardware address on the home's own Wi-Fi, for one that is on it.
    pub at_home: Option<String>,
}

/// The phones plugged into the box now, as the simulator reported them to the core.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Phones {
    pub phones: MobileConnections,
}

#[zlink::interface(
    "org.wrenway.simulator.Ports",
    types = [Upstream, UpstreamLease, PortSpeed, LldpNeighbour, LldpCapability, DroppedVlan, VlanServers, VlanServer, MobileConnections, MobileConnection, PhoneNow]
)]
impl PortsInterface {
    /// A cable to an upstream (a modem, or another router) is in this port, and its DHCP server
    /// gives the appliance a lease. `internet` (false when left out): whether the internet comes
    /// through it. `address` (the port's own documentation address when left out): the leased
    /// IPv4 address, with the first address of its /24 as the gateway, such as one in the LAN
    /// subnet, to see the core pick another before Activate. `server` (none when left out): the hardware address
    /// the server's offers come from, as the HAL tells it, so that the core names that server on the
    /// LAN before Activate (#318).
    async fn upstream(
        &self,
        port: u32,
        internet: Option<bool>,
        address: Option<String>,
        server: Option<String>,
    ) -> Result<Reported, PortsError> {
        check_port(&self.0, port)?;
        let address = match address {
            Some(address) => Some(address.parse::<Ipv4Addr>().map_err(|_| PortsError::InvalidAddress { address })?),
            None => None,
        };
        Ok(self.reported(self.0.upstream(port, internet.unwrap_or(false), address, server.map(|s| s.to_lowercase()))))
    }

    /// A DHCP server answers on `vlan` behind this port (#319), tagged, as someone else's network
    /// that runs that VLAN: the HAL hears it there when the DHCP area has it listen on that VLAN.
    /// `server` (`02:00:00:00:01:` and the port, in hex, when left out): the hardware address its
    /// offers come from. The port's upstream on the LAN untagged stays as it is; `unplug` takes both
    /// away.
    async fn vlan_server(&self, port: u32, vlan: u16, server: Option<String>) -> Result<OnVlans, PortsError> {
        check_port(&self.0, port)?;
        if !(1..=4094).contains(&vlan) {
            return Err(PortsError::InvalidVlan { vlan });
        }
        let server = server.map_or_else(|| format!("02:00:00:00:01:{port:02x}"), |s| s.to_lowercase());
        let vlan_servers = self.0.vlan_server(port, vlan, server);
        println!("reported servers on VLANs: {}", serde_json::to_string(&vlan_servers).unwrap_or_default());
        Ok(OnVlans { vlan_servers })
    }

    /// The cable on this port is pulled.
    async fn unplug(&self, port: u32) -> Result<Reported, PortsError> {
        check_port(&self.0, port)?;
        Ok(self.reported(self.0.unplug(port)))
    }

    /// The phone named `name` is plugged into the box's USB (#507) as `how` says from now on, or pulled out,
    /// and carries this many bits per second while it shares its internet.
    async fn phone(&self, name: String, how: PhoneNow, in_bps: u64, out_bps: u64) -> Result<Phones, PortsError> {
        let PhoneNow { plugged_in, shares, internet, at_home } = how;
        let at_home = at_home.map(|address| address.to_ascii_lowercase());
        let phones =
            self.0.phone(&name, plugged_in.then_some(PluggedIn { shares, internet, at_home }), [in_bps, out_bps]);
        println!("reported phones: {}", serde_json::to_string(&phones).unwrap_or_default());
        Ok(Phones { phones })
    }

    /// The internet beyond this port's upstream comes up or goes down.
    async fn internet(&self, port: u32, up: bool) -> Result<Reported, PortsError> {
        check_port(&self.0, port)?;
        let upstream = self.0.internet(port, up).ok_or(PortsError::NoUpstream { port })?;
        Ok(self.reported(upstream))
    }

    /// This port runs at `speed_mbps` (left out: it has no link), and it and the far end both
    /// advertise every speed up to `can_mbps`, as a NIC tells (left out: the NIC tells none, as a
    /// virtual one). With `on`, it is that port of the switch with that hardware address the
    /// simulator runs (`org.wrenway.simulator.Snmp`) instead, whose agent tells its speed from then
    /// on, `can_mbps` over MAU-MIB.
    async fn speed(
        &self,
        port: u32,
        speed_mbps: Option<u32>,
        can_mbps: Option<u32>,
        on: Option<String>,
    ) -> Result<Running, PortsError> {
        if let Some(on) = on {
            let port_speed = self
                .0
                .set_item_speed(&on.to_ascii_lowercase(), port, speed_mbps, can_mbps)
                .ok_or(PortsError::NoSuchSwitchPort { on, port })?;
            println!("switch port speed: {}", serde_json::to_string(&port_speed).unwrap_or_default());
            return Ok(Running { port_speed });
        }
        check_port(&self.0, port)?;
        let port_speed = self.0.set_speed(port, speed_mbps, can_mbps);
        println!("reported port speed: {}", serde_json::to_string(&port_speed).unwrap_or_default());
        Ok(Running { port_speed })
    }

    /// This port receives `in_bps` and sends `out_bps` bits per second from now on (#344): its byte
    /// counters rise by as much, and the core works out the rate from them at its next readings.
    async fn port_traffic(&self, port: u32, in_bps: u64, out_bps: u64) -> Result<Carrying, PortsError> {
        check_port(&self.0, port)?;
        self.0.set_port_traffic(port, in_bps, out_bps);
        println!("traffic on port {port}: {in_bps} in, {out_bps} out");
        Ok(Carrying { port, in_bps, out_bps })
    }

    /// A switch the box can't reach is plugged into this port (#207), as one still set up for someone
    /// else's network: its management `hardware_address` has no address on the LAN, and the box hears
    /// it only by its LLDP (`lldp`, true when left out: chassis ID its hardware address, port ID `10`,
    /// `name` as its system name when given), and by its frames tagged with `vlan` (when given), which
    /// the port doesn't carry. The core hears it on the port, its LLDP and the tagged frames it drops.
    async fn unreachable(
        &self,
        port: u32,
        hardware_address: String,
        lldp: Option<bool>,
        name: Option<String>,
        vlan: Option<u16>,
    ) -> Result<HeardOnPort, PortsError> {
        check_port(&self.0, port)?;
        let lldp = lldp.unwrap_or(true);
        if !lldp && vlan.is_none() {
            return Err(PortsError::SaysNothing);
        }
        let (lldp, dropped) = self.0.unreachable_switch(&hardware_address.to_ascii_lowercase(), port, lldp, name, vlan);
        let heard = HeardOnPort { lldp, dropped_vlan: dropped };
        println!("heard on port {port}: {}", serde_json::to_string(&heard).unwrap_or_default());
        Ok(heard)
    }
}

impl PortsInterface {
    fn reported(&self, upstream: Upstream) -> Reported {
        println!("reported upstream: {}", serde_json::to_string(&upstream).unwrap_or_default());
        Reported { upstream }
    }
}

#[zlink::proxy("org.wrenway.simulator.Ports")]
pub trait PortsProxy {
    async fn upstream(
        &mut self,
        port: u32,
        internet: Option<bool>,
        address: Option<String>,
        server: Option<String>,
    ) -> zlink::Result<Result<Reported, PortsError>>;
    async fn vlan_server(
        &mut self,
        port: u32,
        vlan: u16,
        server: Option<String>,
    ) -> zlink::Result<Result<OnVlans, PortsError>>;
    async fn unplug(&mut self, port: u32) -> zlink::Result<Result<Reported, PortsError>>;
    async fn phone(
        &mut self,
        name: &str,
        how: PhoneNow,
        in_bps: u64,
        out_bps: u64,
    ) -> zlink::Result<Result<Phones, PortsError>>;
    async fn internet(&mut self, port: u32, up: bool) -> zlink::Result<Result<Reported, PortsError>>;
    async fn speed(
        &mut self,
        port: u32,
        speed_mbps: Option<u32>,
        can_mbps: Option<u32>,
        on: Option<&str>,
    ) -> zlink::Result<Result<Running, PortsError>>;
    async fn port_traffic(
        &mut self,
        port: u32,
        in_bps: u64,
        out_bps: u64,
    ) -> zlink::Result<Result<Carrying, PortsError>>;
    async fn unreachable(
        &mut self,
        port: u32,
        hardware_address: &str,
        lldp: Option<bool>,
        name: Option<&str>,
        vlan: Option<u16>,
    ) -> zlink::Result<Result<HeardOnPort, PortsError>>;
}

fn check_port(world: &World, port: u32) -> Result<(), PortsError> {
    if world.ports().contains(&port) { Ok(()) } else { Err(PortsError::InvalidPort { port }) }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Ports")]
pub enum PortsError {
    /// The simulated box has no such port: its ports are numbered from 1, as many as it was started with (`run --ports`).
    InvalidPort { port: u32 },
    /// The port has no upstream, so there is no internet beyond it to come up or go down.
    NoUpstream { port: u32 },
    /// The address to lease isn't an IPv4 address.
    InvalidAddress { address: String },
    /// The simulator runs no switch with the hardware address `on`, or it has no such port.
    NoSuchSwitchPort { on: String, port: u32 },
    /// A switch the box can't reach says something: LLDP, or frames tagged with a VLAN, or both.
    SaysNothing,
    /// A VLAN ID is from 1 to 4094.
    InvalidVlan { vlan: u16 },
}
