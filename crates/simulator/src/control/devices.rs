//! `org.wrenway.simulator.Devices`: devices on the simulated network.
// `lease` takes each of its parameters by name, as Varlink calls do, and its proxy hands them on.
#![allow(clippy::too_many_arguments)]

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{Announced, AnnouncedKind, DhcpClient, Lease, Presence};

use crate::world::{NoBrowser, NoRadio, NotServedYet, PlugError, World};

pub struct DevicesInterface(pub Arc<World>);

/// The lease a device got.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Leased {
    pub lease: Lease,
}

/// A browser on a device: where to open the web UI as that device.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct Browser {
    pub hardware_address: String,
    // The device's address, which the core sees each connection come from.
    pub ip_address: String,
    // The port on 127.0.0.1 that carries a browser on to the core as the device: open
    // https://localhost:PORT, or https://router.local:PORT where that name reaches this computer.
    pub port: u16,
}

/// A browser on a device, as `browse` opened it.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Browsing {
    pub browser: Browser,
}

/// An access point's radio as a device hears it.
#[derive(Debug, Clone, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct HeardRadio {
    // The access point's hardware address.
    pub access_point: String,
    // Its radio on 5 GHz; the one on 2.4 GHz otherwise.
    pub five_ghz: bool,
    pub signal_dbm: i32,
}

/// Whether a device is on the network now, as the simulator reported it.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Present {
    pub presence: Presence,
}

/// What `device-traffic` set: the rate a device receives from and sends to the internet, in bits per
/// second.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Using {
    pub hardware_address: String,
    pub received_bps: u64,
    pub sent_bps: u64,
}

/// What `site-traffic` set: the rate a device receives from and sends to one server on the internet, in
/// bits per second.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct UsingSite {
    pub hardware_address: String,
    pub server: String,
    pub received_bps: u64,
    pub sent_bps: u64,
}

#[zlink::interface("org.wrenway.simulator.Devices", types = [Lease, DhcpClient, Presence, Browser, AnnouncedKind, HeardRadio])]
impl DevicesInterface {
    /// A device asks the appliance for an address (DHCPv4) and gets a lease, which the simulator
    /// reports to the core. The device is on the network from then on, which it reports too. With
    /// `box_port` it is plugged into that port of the box, and heard there; with `on`, into
    /// port `on_port` of the switch with that hardware address the simulator runs
    /// (`org.wrenway.simulator.Snmp`), or onto the Wi-Fi of the access point with that hardware
    /// address (no `on_port`), and heard on the box's port that one is on; otherwise it stays where it
    /// was heard, or is heard on port 1 when new. On an access point's Wi-Fi it is heard at
    /// `signal_dbm`, which the access point lists with its Wi-Fi clients (-50 dBm until given).
    /// Its address is on the computer's loopback, from 127.0.2.100 up, so a browser can come from it
    /// (`browse`); with `in_subnet`, it is from the subnet the box serves it from now (its group's
    /// from Activate on, Untrusted's for a device the core hasn't placed yet, the LAN's before), host
    /// 100 up, as a real device's is, and no browser can come from it. With `vendor_class` or
    /// `parameter_request_list`, its DHCP client sends that vendor class and asks for those options,
    /// in that order (#224), and the HAL reports them with this lease and every later one.
    async fn lease(
        &self,
        hardware_address: String,
        hostname: Option<String>,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
        signal_dbm: Option<i32>,
        in_subnet: Option<bool>,
        vendor_class: Option<String>,
        parameter_request_list: Option<Vec<u8>>,
    ) -> Result<Leased, DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        if let Some(port) = box_port.filter(|p| !self.0.ports().contains(p)) {
            return Err(DevicesError::InvalidPort { port });
        }
        let on = match on {
            Some(on) => {
                let on = normalise(&on).ok_or(DevicesError::InvalidHardwareAddress { hardware_address: on })?;
                let behind = (on, on_port);
                self.0.plug_check(&hardware_address, &behind).map_err(|e| match e {
                    PlugError::NoSuchItem => DevicesError::NoSuchSwitch,
                    PlugError::NoSuchPort => DevicesError::NoSuchSwitchPort,
                    PlugError::BehindItself => DevicesError::BehindItself,
                })?;
                Some(behind)
            }
            None => None,
        };
        if let Some(signal) = signal_dbm {
            self.0.set_signal(&hardware_address, signal);
        }
        if vendor_class.is_some() || parameter_request_list.is_some() {
            let sent = DhcpClient { vendor_class, parameter_request_list: parameter_request_list.unwrap_or_default() };
            self.0.set_dhcp_client(&hardware_address, sent);
        }
        let lease = self
            .0
            .lease_from(hardware_address, hostname, box_port, on, in_subnet.unwrap_or(false))
            .map_err(|NotServedYet| DevicesError::NotServedYet)?;
        println!("reported lease: {}", serde_json::to_string(&lease).unwrap_or_default());
        Ok(Leased { lease })
    }

    /// The device hears each access point's radio in `radios` as given, and nothing else, from now on, and
    /// answers so when an OpenWrt access point it is on asks (`org.wrenway.simulator.Snmp`, #421). Until
    /// then it answers nothing.
    async fn hears(&self, hardware_address: String, radios: Vec<HeardRadio>) -> Result<(), DevicesError> {
        let phone = normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        let hears = radios.into_iter().map(|HeardRadio { access_point, five_ghz, signal_dbm }| {
            let on = normalise(&access_point)
                .ok_or(DevicesError::InvalidHardwareAddress { hardware_address: access_point })?;
            Ok(((on, five_ghz), signal_dbm))
        });
        self.0.set_hears(&phone, hears.collect::<Result<_, DevicesError>>()?);
        Ok(())
    }

    /// A device is on the network at `ip_address`, an address it didn't get from the box: another DHCP
    /// server handed it out (#321), or it was set by hand. It is plugged in as with `lease`, and the
    /// simulator reports it online there, with no lease. It asks the box for an address with `lease`.
    async fn online(
        &self,
        hardware_address: String,
        ip_address: String,
        box_port: Option<u32>,
        on: Option<String>,
        on_port: Option<u32>,
    ) -> Result<Present, DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        let address: std::net::Ipv4Addr =
            ip_address.parse().map_err(|_| DevicesError::InvalidAddress { ip_address: ip_address.clone() })?;
        if let Some(port) = box_port.filter(|p| !self.0.ports().contains(p)) {
            return Err(DevicesError::InvalidPort { port });
        }
        let on = match on {
            Some(on) => {
                let on = normalise(&on).ok_or(DevicesError::InvalidHardwareAddress { hardware_address: on })?;
                let behind = (on, on_port);
                self.0.plug_check(&hardware_address, &behind).map_err(|e| match e {
                    PlugError::NoSuchItem => DevicesError::NoSuchSwitch,
                    PlugError::NoSuchPort => DevicesError::NoSuchSwitchPort,
                    PlugError::BehindItself => DevicesError::BehindItself,
                })?;
                Some(behind)
            }
            None => None,
        };
        self.0.online_at(hardware_address.clone(), address, box_port, on);
        let presence = Presence::online(hardware_address, Some(ip_address));
        println!("reported presence: {}", serde_json::to_string(&presence).unwrap_or_default());
        Ok(Present { presence })
    }

    /// A device announces `name` for itself on the network, and `kind`, as a printer or a TV does over mDNS
    /// (#506), which the simulator reports to the core.
    async fn announce(
        &self,
        hardware_address: String,
        name: String,
        kind: Option<AnnouncedKind>,
    ) -> Result<(), DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        println!("{hardware_address} announces itself as {name}");
        self.0.announce(Announced { hardware_address, name, kind });
        Ok(())
    }

    /// A device leaves the network, which the simulator reports to the core: it is offline. It
    /// comes back by asking for an address again. A switch, an access point or a printer that
    /// answers SNMP (`org.wrenway.simulator.Snmp`) leaves the same way, as when it is unplugged: it
    /// stops answering too, and comes back by answering again.
    async fn leave(&self, hardware_address: String) -> Result<Present, DevicesError> {
        let normalised = normalise(&hardware_address)
            .ok_or_else(|| DevicesError::InvalidHardwareAddress { hardware_address: hardware_address.clone() })?;
        let presence = self.0.leave(normalised).await.ok_or(DevicesError::NoSuchDevice { hardware_address })?;
        println!("reported presence: {}", serde_json::to_string(&presence).unwrap_or_default());
        Ok(Present { presence })
    }

    /// A device joins the box's own Wi-Fi, from wherever it was: the HAL hears it on the box's radio
    /// from now, which the simulator reports to the core, until a lease with `box_port` or `on` plugs
    /// it in somewhere. It asks for its address with a lease, before or after. Refused on a box with
    /// no radio of its own.
    async fn join(&self, hardware_address: String) -> Result<(), DevicesError> {
        let normalised =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        self.0.join_wifi(&normalised).map_err(|_: NoRadio| DevicesError::NoRadio)?;
        println!("{normalised} joined the box's Wi-Fi");
        Ok(())
    }

    /// A device receives `received_bps` from the internet and sends `sent_bps` to it, in bits per
    /// second, from now on (#386): its byte counters rise by as much in the access group the core has
    /// it in, and in none while the core has it in none.
    async fn device_traffic(
        &self,
        hardware_address: String,
        received_bps: u64,
        sent_bps: u64,
    ) -> Result<Using, DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        self.0.set_device_traffic(hardware_address.clone(), received_bps, sent_bps);
        println!("internet traffic of {hardware_address}: {received_bps} received, {sent_bps} sent");
        Ok(Using { hardware_address, received_bps, sent_bps })
    }

    /// A device receives this much from one server on the internet, by its name, and sends this much to
    /// it, in bits per second, from now on (#390): the HAL tells it with the servers it counts, while
    /// the core has the device in an access group whose sites are counted. On top of `device_traffic`.
    async fn site_traffic(
        &self,
        hardware_address: String,
        server: String,
        received_bps: u64,
        sent_bps: u64,
    ) -> Result<UsingSite, DevicesError> {
        let hardware_address =
            normalise(&hardware_address).ok_or(DevicesError::InvalidHardwareAddress { hardware_address })?;
        self.0.set_site_traffic(hardware_address.clone(), server.clone(), received_bps, sent_bps);
        println!("traffic of {hardware_address} with {server}: {received_bps} received, {sent_bps} sent");
        Ok(UsingSite { hardware_address, server, received_bps, sent_bps })
    }

    /// A browser on a device that has a lease: a port on 127.0.0.1 whose connections reach the
    /// core's HTTPS port from the device's own address, so the core takes them for the device's. A
    /// device has one port, opened the first time this is asked for it.
    async fn browse(&self, hardware_address: String) -> Result<Browsing, DevicesError> {
        let normalised = normalise(&hardware_address)
            .ok_or_else(|| DevicesError::InvalidHardwareAddress { hardware_address: hardware_address.clone() })?;
        let (address, port) = self.0.browser(&normalised).await.map_err(|e| match e {
            NoBrowser::NoSuchDevice => DevicesError::NoSuchDevice { hardware_address },
            NoBrowser::CantOpen(e) => DevicesError::CantOpenBrowser { reason: e.to_string() },
        })?;
        let browser = Browser { hardware_address: normalised, ip_address: address.to_string(), port };
        println!("browser: {}", serde_json::to_string(&browser).unwrap_or_default());
        Ok(Browsing { browser })
    }
}

#[zlink::proxy("org.wrenway.simulator.Devices")]
pub trait DevicesProxy {
    async fn lease(
        &mut self,
        hardware_address: &str,
        hostname: Option<&str>,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
        signal_dbm: Option<i32>,
        in_subnet: Option<bool>,
        vendor_class: Option<&str>,
        parameter_request_list: Option<&[u8]>,
    ) -> zlink::Result<Result<Leased, DevicesError>>;
    async fn online(
        &mut self,
        hardware_address: &str,
        ip_address: &str,
        box_port: Option<u32>,
        on: Option<&str>,
        on_port: Option<u32>,
    ) -> zlink::Result<Result<Present, DevicesError>>;
    async fn announce(
        &mut self,
        hardware_address: &str,
        name: &str,
        kind: Option<AnnouncedKind>,
    ) -> zlink::Result<Result<(), DevicesError>>;
    async fn leave(&mut self, hardware_address: &str) -> zlink::Result<Result<Present, DevicesError>>;
    async fn join(&mut self, hardware_address: &str) -> zlink::Result<Result<(), DevicesError>>;
    async fn device_traffic(
        &mut self,
        hardware_address: &str,
        received_bps: u64,
        sent_bps: u64,
    ) -> zlink::Result<Result<Using, DevicesError>>;
    async fn site_traffic(
        &mut self,
        hardware_address: &str,
        server: &str,
        received_bps: u64,
        sent_bps: u64,
    ) -> zlink::Result<Result<UsingSite, DevicesError>>;
    async fn browse(&mut self, hardware_address: &str) -> zlink::Result<Result<Browsing, DevicesError>>;
    async fn hears(&mut self, hardware_address: &str, radios: &[HeardRadio])
    -> zlink::Result<Result<(), DevicesError>>;
}

/// `02:00:00:00:00:0A` becomes `02:00:00:00:00:0a`, the form the contract uses.
pub(crate) fn normalise(address: &str) -> Option<String> {
    let parts: Vec<&str> = address.split(':').collect();
    let valid = parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
    valid.then(|| parts.join(":").to_ascii_lowercase())
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Devices")]
pub enum DevicesError {
    /// The hardware address isn't six pairs of hex digits.
    InvalidHardwareAddress { hardware_address: String },
    /// The address isn't IPv4 (for `online`).
    InvalidAddress { ip_address: String },
    /// Nothing with this hardware address has asked for an address yet, is online (`online`) or
    /// answers SNMP (for `leave`); no device with it has asked for an address yet (for `browse`).
    NoSuchDevice { hardware_address: String },
    /// The browser's port couldn't be opened.
    CantOpenBrowser { reason: String },
    /// The simulated box has no such port: its ports are numbered from 1, as many as it was started with (`run --ports`).
    InvalidPort { port: u32 },
    /// The simulator runs no switch or access point with the hardware address `on` names.
    NoSuchSwitch,
    /// The switch `on` names has no such port, or none was given; an access point takes devices on
    /// its Wi-Fi, with no port.
    NoSuchSwitchPort,
    /// It would be plugged in behind itself.
    BehindItself,
    /// The core has handed the box no networks yet, so there is no subnet to lease from
    /// (`in_subnet`).
    NotServedYet,
    /// The simulated box has no radio of its own (`run --radio`), so nothing joins its Wi-Fi.
    NoRadio,
}
