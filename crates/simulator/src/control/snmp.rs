//! `org.wrenway.simulator.Snmp`: switches, access points and printers on the simulated network,
//! which the core reads over SNMP at the address it hears them at.
// `Answer` takes each of its parameters by name, as Varlink calls do, and its proxy hands them on.
#![allow(clippy::too_many_arguments)]

use std::{net::Ipv4Addr, sync::Arc};

use serde::{Deserialize, Serialize};

use super::devices::normalise;
use crate::world::{OPENWRT_FACTORY_ADDRESS, PlugError, World};

pub struct SnmpInterface(pub Arc<World>);

/// Something on the network that answers SNMP from its own address, as the simulator runs it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Answering {
    // `switch`, `access_point` or `printer`: what it says of itself.
    pub kind: String,
    // Its address on the computer's loopback: a fixed one, which it never asked the appliance for.
    pub ip_address: String,
    // The port it answers on, the simulator's `--snmp-port`.
    pub port: u16,
    pub hardware_address: String,
    // The name it gives for itself (`sysName`).
    pub name: String,
    // Its make and model (`sysDescr`).
    pub model: String,
    // The switch or access point it is plugged into, by its hardware address; null when it is on a
    // port of the box (or where it was before).
    #[serde(default)]
    pub on: Option<String>,
    // The port of that switch it is plugged into; null on an access point's Wi-Fi.
    #[serde(default)]
    pub on_port: Option<u32>,
    // How many Ethernet ports a switch has (an access point has one, before its radio); null for a
    // printer.
    #[serde(default)]
    pub ports: Option<u32>,
    // Its port towards the box: a switch's last unless told, an access point's one; null for a
    // printer.
    #[serde(default)]
    pub uplink: Option<u32>,
    // Whether it speaks LLDP: its neighbours hear it, and it hears them.
    #[serde(default)]
    pub lldp: bool,
}

/// What `answer` started.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Answered {
    pub answering: Answering,
}

/// What `vlan` set a switch's port to carry.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct SetVlans {
    pub on: String,
    pub port: u32,
    pub pvid: u16,
    pub tagged: Vec<u16>,
    pub untagged: Vec<u16>,
}

/// What `community` set a switch or access point up with.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct SetCommunity {
    pub on: String,
    pub community: String,
    // Whether the community can change its settings.
    pub write: bool,
    // Whether it still answers `public`.
    pub public: bool,
}

/// What `management` moved a switch's or an access point's management onto.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct SetManagement {
    pub on: String,
    // The VLAN it is on; null: the LAN untagged.
    pub vlan: Option<u16>,
}

/// What `openwrt` plugged in.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct PluggedOpenWrt {
    pub hardware_address: String,
    // Where it sits as it comes: 192.168.1.1.
    pub factory_address: String,
    // Where it listens on the computer's loopback, on the switch HTTPS port: the relay to it leads
    // there, and its lease is there once its management moved onto a VLAN.
    pub listens_at: String,
    // The box's port it is heard on; null on the box's own Wi-Fi.
    pub port: Option<u32>,
    // The switch or access point it is plugged into, and that one's port; null on the box's port.
    #[serde(default)]
    pub on: Option<String>,
    #[serde(default)]
    pub on_port: Option<u32>,
}

/// What `zyxel_nwa` plugged in.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct PluggedZyxelNwa {
    pub hardware_address: String,
    // Where its lease is on the computer's loopback, and where it serves its CLI over SSH, on the
    // access point SSH port.
    pub listens_at: String,
    // The box's port it is heard on; null on the box's own Wi-Fi.
    pub port: Option<u32>,
    // The switch or access point it is plugged into, and that one's port; null on the box's port.
    #[serde(default)]
    pub on: Option<String>,
    #[serde(default)]
    pub on_port: Option<u32>,
}

/// What `power_cycle` did.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct PowerCycled {
    pub on: String,
}

/// What `release_lease` did: which GS108T is heard at its lease now.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Released {
    pub on: String,
}

/// What `powered` did: on which switch's port a device that takes power is plugged in, and its class;
/// none once unplugged.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Powered {
    pub on: String,
    pub port: u32,
    pub class: Option<u8>,
}

/// What `traffic` set: the rate a switch's port carries, in bits per second.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Carried {
    pub on: String,
    pub port: u32,
    pub in_bps: u64,
    pub out_bps: u64,
}

/// How many ports a switch has unless told: eight, as many small switches.
const SWITCH_PORTS: u32 = 8;

fn factory_switch(
    ip_address: String,
    hardware_address: String,
    box_port: Option<u32>,
    on: Option<String>,
    on_port: Option<u32>,
    world: &crate::world::World,
) -> Result<(Ipv4Addr, String, Option<String>), SnmpError> {
    if let Some(port) = box_port.filter(|p| !world.ports().contains(p)) {
        return Err(SnmpError::InvalidPort { port });
    }
    let address = ip_address
        .parse::<Ipv4Addr>()
        .ok()
        .filter(Ipv4Addr::is_loopback)
        .ok_or(SnmpError::NotOnTheLoopback { ip_address: ip_address.clone() })?;
    let hardware_address =
        normalise(&hardware_address).ok_or(SnmpError::InvalidHardwareAddress { hardware_address })?;
    let on = match on {
        Some(on) => Some(normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on })?),
        None => None,
    };
    if let Some(on) = &on {
        world.plug_check(&hardware_address, &(on.clone(), on_port)).map_err(SnmpError::from)?;
    }
    Ok((address, hardware_address, on))
}

#[zlink::interface("org.wrenway.simulator.Snmp", types = [Answering])]
impl SnmpInterface {
    /// Something with a fixed address on the network, at `ip_address` on the computer's loopback,
    /// starts answering SNMP there, as a `kind` (`switch`, `access_point` or `printer`) of `model`
    /// named `name`, with the hardware address `hardware_address`, does. It never asks the
    /// appliance for an address, but it is on the network, so the simulator reports it online at
    /// `ip_address`. It answers until it leaves (`org.wrenway.simulator.Devices.Leave`) or the
    /// simulator stops. With `box_port` it is plugged into that port of the box, and heard
    /// there; with `on`, into port `on_port` of the switch with that hardware address (none: onto
    /// an access point's Wi-Fi), and heard on the box's port that one is on; otherwise where it was
    /// heard before, or on port 1. An access point on another's Wi-Fi is an extender (#174): it is
    /// heard at `signal_dbm` there (-50 dBm until given), which the other lists with its Wi-Fi
    /// clients, and it reaches the network over its radio.
    ///
    /// A switch has `ports` Ethernet ports (8 when left out) and its `uplink` towards the box (its
    /// last port when left out); an access point has one, its uplink, and its radio. Both speak LLDP
    /// unless `lldp` is false, and answer for their wiring: each port's speed, what it learned there
    /// and its LLDP neighbour there, as things are plugged in, moved and leave.
    async fn answer(
        &self,
        kind: String,
        ip_address: String,
        hardware_address: String,
        name: String,
        model: String,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
        ports: Option<u32>,
        uplink: Option<u32>,
        lldp: Option<bool>,
        signal_dbm: Option<i32>,
    ) -> Result<Answered, SnmpError> {
        if let Some(port) = box_port.filter(|p| !self.0.ports().contains(p)) {
            return Err(SnmpError::InvalidPort { port });
        }
        let as_kind = wrenway_snmp::Kind::named(&kind).ok_or(SnmpError::UnknownKind { kind })?;
        let address = ip_address
            .parse::<Ipv4Addr>()
            .ok()
            .filter(Ipv4Addr::is_loopback)
            .ok_or(SnmpError::NotOnTheLoopback { ip_address: ip_address.clone() })?;
        let hardware_address =
            normalise(&hardware_address).ok_or(SnmpError::InvalidHardwareAddress { hardware_address })?;
        let on = match on {
            Some(on) => Some(normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on })?),
            None => None,
        };
        if let Some(on) = &on {
            self.0.plug_check(&hardware_address, &(on.clone(), on_port)).map_err(SnmpError::from)?;
        }
        let (ports, uplink) = match as_kind {
            wrenway_snmp::Kind::Switch => {
                let ports = ports.unwrap_or(SWITCH_PORTS).max(1);
                let uplink = uplink.unwrap_or(ports);
                if !(1..=ports).contains(&uplink) {
                    return Err(SnmpError::InvalidPort { port: uplink });
                }
                (Some(ports), Some(uplink))
            }
            wrenway_snmp::Kind::AccessPoint => (Some(1), Some(1)),
            wrenway_snmp::Kind::Printer => (None, None),
        };
        let answering = Answering {
            hardware_address,
            name,
            model,
            on_port: on.as_ref().and(on_port),
            on,
            ports,
            uplink,
            lldp: as_kind != wrenway_snmp::Kind::Printer && lldp.unwrap_or(true),
            ..Answering::default()
        };
        if let Some(signal) = signal_dbm {
            self.0.set_signal(&answering.hardware_address, signal);
        }
        let answering = self
            .0
            .answer_snmp(as_kind, address, answering, box_port)
            .await
            .map_err(|e| SnmpError::CantAnswer { reason: e.to_string() })?;
        println!("answering SNMP: {}", serde_json::to_string(&answering).unwrap_or_default());
        Ok(Answered { answering })
    }

    /// A GS1900-10HP as it comes from the factory answers at `ip_address` (on the computer's
    /// loopback), with the hardware address `hardware_address`, as `answer` has a switch answer with
    /// 10 ports, its uplink port 10, plugged in as `answer` says: its system group, firmware, VLANs
    /// and `public` read-write as the factory leaves them, so the core offers to adopt it (#205); and
    /// its web UI on the simulator's switch web ports, which the core adopts it through. Its
    /// management moving onto a VLAN by its web UI is heard there. It tells it runs `firmware`, or
    /// the version adoption was tested on.
    async fn gs1900(
        &self,
        ip_address: String,
        hardware_address: String,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
        firmware: Option<String>,
    ) -> Result<Answered, SnmpError> {
        let (address, hardware_address, on) =
            factory_switch(ip_address, hardware_address, box_port, on, on_port, &self.0)?;
        let answering = Answering {
            hardware_address,
            name: "GS1900".into(),
            model: "GS1900-10HP".into(),
            on_port: on.as_ref().and(on_port),
            on,
            ports: Some(10),
            uplink: Some(10),
            lldp: true,
            ..Answering::default()
        };
        let answering = self
            .0
            .answer_gs1900(address, answering, box_port, firmware.as_deref())
            .await
            .map_err(|e| SnmpError::CantAnswer { reason: e.to_string() })?;
        println!("answering as a factory GS1900: {}", serde_json::to_string(&answering).unwrap_or_default());
        Ok(Answered { answering })
    }

    /// A factory GS108T with a web UI alone until the router enables SNMP.
    async fn gs108t(
        &self,
        ip_address: String,
        hardware_address: String,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
        ignore_station_once: Option<bool>,
        hold_lease: Option<bool>,
    ) -> Result<Answered, SnmpError> {
        let (address, hardware_address, on) =
            factory_switch(ip_address, hardware_address, box_port, on, on_port, &self.0)?;
        let answering = Answering {
            hardware_address,
            name: String::new(),
            model: "GS108T v1".into(),
            on_port: on.as_ref().and(on_port),
            on,
            ports: Some(8),
            uplink: Some(8),
            lldp: false,
            ..Answering::default()
        };
        let answering = self
            .0
            .answer_gs108t(
                address,
                answering,
                box_port,
                ignore_station_once.unwrap_or(false),
                hold_lease.unwrap_or(false),
            )
            .await
            .map_err(|e| SnmpError::CantAnswer { reason: e.to_string() })?;
        println!("answering as a factory GS108T: {}", serde_json::to_string(&answering).unwrap_or_default());
        Ok(Answered { answering })
    }

    /// An OpenWrt switch at its first boot, with the hardware address `hardware_address`, is plugged in
    /// as `answer` plugs something in (#213): at its factory address, 192.168.1.1, it asks for no
    /// address and answers no SNMP, but the core finds it there through the HAL, and reads and adopts
    /// it over its ubus, which it serves over HTTPS on the simulator's switch HTTPS port at an address
    /// of the loopback of its own. Adopted, it is at its lease there. Plugged in again, it moves. With
    /// `wifi_router` it is a Wi-Fi router's build, with one radio and a WAN socket, in place of a switch's.
    async fn openwrt(
        &self,
        hardware_address: String,
        wifi_router: Option<bool>,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
    ) -> Result<PluggedOpenWrt, SnmpError> {
        if let Some(port) = box_port.filter(|p| !self.0.ports().contains(p)) {
            return Err(SnmpError::InvalidPort { port });
        }
        let hardware_address =
            normalise(&hardware_address).ok_or(SnmpError::InvalidHardwareAddress { hardware_address })?;
        let on = match on {
            Some(on) => Some(normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on })?),
            None => None,
        };
        if let Some(on) = &on {
            self.0.plug_check(&hardware_address, &(on.clone(), on_port)).map_err(SnmpError::from)?;
        }
        let behind = on.clone().map(|on| (on, on_port));
        let (address, port) = self
            .0
            .answer_openwrt(&hardware_address, wifi_router.unwrap_or_default(), box_port, behind)
            .await
            .map_err(|e| SnmpError::CantAnswer { reason: e.to_string() })?;
        let plugged = PluggedOpenWrt {
            hardware_address,
            factory_address: OPENWRT_FACTORY_ADDRESS.into(),
            listens_at: address.to_string(),
            port,
            on_port: on.as_ref().and(on_port),
            on,
        };
        println!("an OpenWrt at its first boot: {}", serde_json::to_string(&plugged).unwrap_or_default());
        Ok(plugged)
    }

    /// A Zyxel NWA50AX PRO at its factory settings, with the hardware address `hardware_address` and
    /// the password on its label `label`, is plugged in as `answer` plugs something in (#251): it asks
    /// for a lease with its hostname at an address of the loopback of its own, where it serves its CLI
    /// over SSH on the simulator's access point SSH port, and the core offers to adopt it. Plugged in
    /// again, it moves.
    async fn zyxel_nwa(
        &self,
        hardware_address: String,
        label: String,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
    ) -> Result<PluggedZyxelNwa, SnmpError> {
        if let Some(port) = box_port.filter(|p| !self.0.ports().contains(p)) {
            return Err(SnmpError::InvalidPort { port });
        }
        let hardware_address =
            normalise(&hardware_address).ok_or(SnmpError::InvalidHardwareAddress { hardware_address })?;
        let on = match on {
            Some(on) => Some(normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on })?),
            None => None,
        };
        if let Some(on) = &on {
            self.0.plug_check(&hardware_address, &(on.clone(), on_port)).map_err(SnmpError::from)?;
        }
        let behind = on.clone().map(|on| (on, on_port));
        let (address, port) = self
            .0
            .answer_zyxel_nwa(&hardware_address, &label, box_port, behind)
            .await
            .map_err(|e| SnmpError::CantAnswer { reason: e.to_string() })?;
        let plugged = PluggedZyxelNwa {
            hardware_address,
            listens_at: address.to_string(),
            port,
            on_port: on.as_ref().and(on_port),
            on,
        };
        println!("a Zyxel NWA at its factory settings: {}", serde_json::to_string(&plugged).unwrap_or_default());
        Ok(plugged)
    }

    /// A GS108T plugged in holding its lease is heard at it, at last.
    async fn release_lease(&self, on: String) -> Result<Released, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        if !self.0.release_lease(&item) {
            return Err(SnmpError::NoSuchSwitch);
        }
        println!("lease released: {item}");
        Ok(Released { on: item })
    }

    /// Restart the switch with the settings it has saved, including partial changes on a GS108T.
    async fn power_cycle(&self, on: String) -> Result<PowerCycled, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        if !self.0.power_cycle(&item) {
            return Err(SnmpError::NoSuchSwitch);
        }
        println!("power cycled: {item}");
        Ok(PowerCycled { on: item })
    }

    /// A device that takes power, of `class` (0 to 4), is plugged into port `port` of the GS1900 `on`
    /// (#237): the port powers it while its PoE is on. No class unplugs it.
    async fn powered(&self, on: String, port: u32, class: Option<u8>) -> Result<Powered, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        if class.is_some_and(|c| c > 4) {
            return Err(SnmpError::InvalidPort { port });
        }
        self.0.plug_powered(&item, port, class)?;
        println!("powered on {item}, port {port}: {class:?}");
        Ok(Powered { on: item, port, class })
    }

    /// Port `port` of the GS1900 or GS108T `on` receives `in_bps` and sends `out_bps` bits per second
    /// from now on (#340): its byte counters rise by as much, and the core works out the rate from them
    /// at its next readings.
    async fn traffic(&self, on: String, port: u32, in_bps: u64, out_bps: u64) -> Result<Carried, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        self.0.traffic(&item, port, in_bps, out_bps)?;
        println!("traffic on {item}, port {port}: {in_bps} in, {out_bps} out");
        Ok(Carried { on: item, port, in_bps, out_bps })
    }

    /// Port `port` of the switch with the hardware address `on` (one `answer` runs) is set to carry
    /// the LAN untagged as `pvid` says (1 when left out), the VLANs in `tagged` tagged (none when left
    /// out), and those in `untagged` untagged (`pvid` when left out), replacing what it was set to.
    /// From then on the switch tells its VLAN settings over Q-BRIDGE-MIB, every port not set as
    /// switches come; until then it doesn't tell them.
    async fn vlan(
        &self,
        on: String,
        port: u32,
        pvid: Option<u16>,
        tagged: Option<Vec<u16>>,
        untagged: Option<Vec<u16>>,
    ) -> Result<SetVlans, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        let pvid = pvid.unwrap_or(1);
        let vlans = wrenway_snmp::Vlans {
            pvid,
            tagged: tagged.unwrap_or_default(),
            untagged: untagged.unwrap_or_else(|| vec![pvid]),
        };
        let vlans = self.0.set_item_vlans(&item, port, vlans).ok_or(SnmpError::NoSuchSwitchPort)?;
        let set = SetVlans { on: item, port, pvid: vlans.pvid, tagged: vlans.tagged, untagged: vlans.untagged };
        println!("switch port VLANs: {}", serde_json::to_string(&set).unwrap_or_default());
        Ok(set)
    }

    /// The switch or access point with the hardware address `on` (one `answer` runs) is set up with
    /// the SNMP community `community`, as its owner sets one up by hand (#194): read-only, unless
    /// `write`; and it no longer answers `public`, unless `public`, which then stays as it came,
    /// read-write. Until then it answers `public`, read-write, as many switches come.
    async fn community(
        &self,
        on: String,
        community: String,
        write: Option<bool>,
        public: Option<bool>,
    ) -> Result<SetCommunity, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        let access = |write: bool| if write { wrenway_snmp::Access::ReadWrite } else { wrenway_snmp::Access::ReadOnly };
        let mut communities = vec![(community.clone(), access(write.unwrap_or(false)))];
        if public.unwrap_or(false) {
            communities.push((wrenway_snmp::PUBLIC.to_string(), wrenway_snmp::Access::ReadWrite));
        }
        if !self.0.set_communities(&item, &communities) {
            return Err(SnmpError::NoSuchSwitch);
        }
        let set = SetCommunity { on: item, community, write: write.unwrap_or(false), public: public.unwrap_or(false) };
        println!("SNMP community: {}", serde_json::to_string(&set).unwrap_or_default());
        Ok(set)
    }

    /// The switch or access point with the hardware address `on` (one `answer` runs) has its
    /// management moved onto `vlan`, as its owner does by its last step (#199), or back onto the LAN
    /// untagged when it is left out: the HAL hears it answer there from then on. Until then it
    /// answers on the LAN untagged, as switches come.
    async fn management(&self, on: String, vlan: Option<u16>) -> Result<SetManagement, SnmpError> {
        let item = normalise(&on).ok_or(SnmpError::InvalidHardwareAddress { hardware_address: on.clone() })?;
        if !self.0.set_management(&item, vlan) {
            return Err(SnmpError::NoSuchSwitch);
        }
        let set = SetManagement { on: item, vlan };
        println!("management: {}", serde_json::to_string(&set).unwrap_or_default());
        Ok(set)
    }
}

#[zlink::proxy("org.wrenway.simulator.Snmp")]
pub trait SnmpProxy {
    async fn answer(
        &mut self,
        kind: &str,
        ip_address: &str,
        hardware_address: &str,
        name: &str,
        model: &str,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
        ports: Option<u32>,
        uplink: Option<u32>,
        lldp: Option<bool>,
        signal_dbm: Option<i32>,
    ) -> zlink::Result<Result<Answered, SnmpError>>;
    async fn vlan(
        &mut self,
        on: &str,
        port: u32,
        pvid: Option<u16>,
        tagged: Option<Vec<u16>>,
        untagged: Option<Vec<u16>>,
    ) -> zlink::Result<Result<SetVlans, SnmpError>>;
    async fn community(
        &mut self,
        on: &str,
        community: &str,
        write: Option<bool>,
        public: Option<bool>,
    ) -> zlink::Result<Result<SetCommunity, SnmpError>>;
    async fn management(&mut self, on: &str, vlan: Option<u16>) -> zlink::Result<Result<SetManagement, SnmpError>>;
    async fn gs1900(
        &mut self,
        ip_address: &str,
        hardware_address: &str,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
        firmware: Option<&str>,
    ) -> zlink::Result<Result<Answered, SnmpError>>;
    async fn gs108t(
        &mut self,
        ip_address: &str,
        hardware_address: &str,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
        ignore_station_once: Option<bool>,
        hold_lease: Option<bool>,
    ) -> zlink::Result<Result<Answered, SnmpError>>;
    async fn openwrt(
        &mut self,
        hardware_address: &str,
        wifi_router: Option<bool>,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
    ) -> zlink::Result<Result<PluggedOpenWrt, SnmpError>>;
    async fn zyxel_nwa(
        &mut self,
        hardware_address: &str,
        label: &str,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
    ) -> zlink::Result<Result<PluggedZyxelNwa, SnmpError>>;
    async fn release_lease(&mut self, on: &str) -> zlink::Result<Result<Released, SnmpError>>;
    async fn power_cycle(&mut self, on: &str) -> zlink::Result<Result<PowerCycled, SnmpError>>;
    async fn powered(&mut self, on: &str, port: u32, class: Option<u8>) -> zlink::Result<Result<Powered, SnmpError>>;
    async fn traffic(
        &mut self,
        on: &str,
        port: u32,
        in_bps: u64,
        out_bps: u64,
    ) -> zlink::Result<Result<Carried, SnmpError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Snmp")]
pub enum SnmpError {
    /// The kind isn't `switch`, `access_point` or `printer`.
    UnknownKind { kind: String },
    /// The address isn't an IPv4 address on the computer's loopback (127.0.0.0/8).
    NotOnTheLoopback { ip_address: String },
    /// The hardware address isn't six pairs of hex digits.
    InvalidHardwareAddress { hardware_address: String },
    /// Its port couldn't be opened, such as when something answers there already.
    CantAnswer { reason: String },
    /// The simulated box has no such port, or the switch has no such port.
    InvalidPort { port: u32 },
    /// The simulator runs no switch or access point with the hardware address `on` names (for
    /// `power_cycle`, no GS1900, GS108T or OpenWrt switch; for `release_lease`, no GS108T; for `powered`, no GS1900; for `traffic`, no
    /// GS1900 or GS108T).
    NoSuchSwitch,
    /// The switch `on` names has no such port, or none was given; an access point takes things on its
    /// Wi-Fi, with no port. For `powered`, the port has no PoE.
    NoSuchSwitchPort,
    /// It would be plugged in behind itself.
    BehindItself,
}

impl From<PlugError> for SnmpError {
    fn from(e: PlugError) -> Self {
        match e {
            PlugError::NoSuchItem => SnmpError::NoSuchSwitch,
            PlugError::NoSuchPort => SnmpError::NoSuchSwitchPort,
            PlugError::BehindItself => SnmpError::BehindItself,
        }
    }
}
