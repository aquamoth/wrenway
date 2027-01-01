//! The simulated world: what the simulator has reported and what the core has handed it. It only
//! knows what some test has needed so far.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use wrenway_fakes::{makers::Makers, name_lists::NameLists, releases::Published as Releases};

use crate::{
    control::snmp::Answering,
    phones::{Phones, PluggedIn},
    plugins::SimPlugins,
    slots::Slots,
};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::{Notify, broadcast, watch};
use wrenway_hal::{
    AccessGroup, Alarm, Announced, ClockReading, DeviceCounters, Dhcp, DhcpClient, Disk, Drift, DroppedVlan,
    DroppedVlans, FactoryAnswer, FileRefusal, Firmware, Heard, HeardAddress, HeldAddress, HeldAddresses, InternetOff,
    Lease, LldpNeighbour, LldpNeighbours, MobileConnections, NameAnswer, NameFilter, NameFilters, NameInstead,
    Networks, Observation, Plugins, PortCounters, PortSpeed, Presence, Radius, RadiusRequest, RateLimits, Reachability,
    Relay, ServerCounters, Time, Transport, Upstream, UpstreamLease, VlanServer, VlanServers,
};

/// How many Ethernet ports the simulated box has unless it is started with another number
/// (`run --ports`): four, enough for a modem, an old router and two more. They are numbered from 1,
/// as printed on a box: the handshake names them, and a cable goes into one of these only.
pub const DEFAULT_PORTS: u32 = 4;

/// The simulated box's own radio (`run --radio`), as its handshake tells of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Radio {
    /// The box has no Wi-Fi of its own.
    #[default]
    None,
    /// A capable one: it serves two networks at once, so the setup Wi-Fi's Enhanced Open pair, picks
    /// its channel by its own survey, and offers fast handover.
    Pair,
    /// One that serves a single network at a time, as a Raspberry Pi's does: the setup Wi-Fi is one
    /// open network, on a fixed channel, since it has no channel survey, and the household's plain
    /// WPA2, since it has no fast handover.
    OneNetwork,
    /// The box has a Wi-Fi card, but one that can't serve a Wi-Fi.
    Unusable,
}

impl Radio {
    /// Whether it serves a Wi-Fi.
    pub fn serves(self) -> bool {
        matches!(self, Radio::Pair | Radio::OneNetwork)
    }
}

/// The address the first device to ask gets; each next one gets the next address. They are on the
/// computer's loopback, so a connection can come from each of them (`crate::browsers`), and the
/// core tells devices apart by the source address, as on a real appliance.
const FIRST_DEVICE_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 2, 100);

/// The port a device, switch, access point or printer the simulator puts on the network is heard on
/// unless it is plugged into another (`--port`): as if all of them were behind one cable. Upstreams
/// have ports of their own.
pub const HEARD_ON: u32 = 1;

/// The simulated box's own hardware address on the LAN: its switches learn it on their uplinks. Its
/// HAL never hears it, as a real box never hears itself.
pub const THE_BOX: &str = "02:00:00:00:ff:fe";

/// What the box's HAL reports it heard: `heard`, and [`THE_BOX`] as its own address on the LAN.
fn told(heard: &[HeardAddress]) -> Heard {
    Heard { addresses: heard.to_vec(), box_address: Some(THE_BOX.into()), ..Heard::default() }
}

/// A device at a factory address: what a probe hears of it (its hardware address and port), and
/// where it listens on this computer's loopback for each of its TCP ports, which a relay to it points
/// at.
pub type AtFactory = (FactoryAnswer, BTreeMap<u16, SocketAddr>);

/// The factory address a fresh OpenWrt switch sits at, on the LAN untagged.
pub const OPENWRT_FACTORY_ADDRESS: &str = "192.168.1.1";

/// The DHCP fallback address a fresh GS108T v1 falls back to.
pub const GS108T_FALLBACK_ADDRESS: &str = "192.168.0.239";

/// How long the lease the box holds in another DHCP server's range lasts in the simulator (#318):
/// an hour, as dnsmasq's, from each time the core hands the DHCP area.
const HELD_LEASE: SignedDuration = SignedDuration::from_hours(1);

/// Where the first OpenWrt switch `openwrt` runs listens on the computer's loopback; each next one
/// at the next address. The relay to one at its factory address leads there, and its lease is there
/// once its management moved onto a VLAN: the core reads it there directly, as at a real lease.
const FIRST_OPENWRT_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 7, 10);

/// Where the first Zyxel NWA `zyxel-nwa` runs listens on the computer's loopback; each next one at the
/// next address. Its lease is there, untagged at first and on the Infrastructure VLAN once its
/// management moved: the core reaches it there directly, on the access point SSH port.
const FIRST_ZYXEL_NWA_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 8, 10);

/// The hostname a Zyxel NWA50AX PRO asks its lease with, by which the core recognises one.
pub const ZYXEL_NWA_HOSTNAME: &str = "NWA50AX-PRO";

/// A Zyxel NWA access point the simulator runs (`zyxel-nwa`, #251): the fake, where it listens on
/// the loopback (its CLI over SSH, on the access point SSH port), and the task that serves the fake.
struct ZyxelUnit {
    hardware_address: String,
    address: Ipv4Addr,
    unit: wrenway_fakes::zyxel_nwa::ZyxelNwa,
    task: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for ZyxelUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZyxelUnit")
            .field("hardware_address", &self.hardware_address)
            .field("address", &self.address)
            .finish()
    }
}

/// How long an OpenWrt switch or a Zyxel NWA it runs restarts for an upgrade (#416): long enough to see,
/// and for the core, which asks every 5 seconds whether it is back, to miss it.
const UPGRADES_IN: std::time::Duration = std::time::Duration::from_secs(8);

/// How an upgrade of a switch or an access point the simulator runs goes wrong (#416).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpgradeGoes {
    /// It doesn't.
    Well,
    /// It refuses the image.
    Refused,
    /// It restarts on the version it had.
    Back,
    /// It never answers again, until it is told to go well.
    Broken,
}

/// An OpenWrt switch the simulator runs (`openwrt`, #213): the fake, where it listens on the
/// loopback (its ubus over HTTPS, on the switch HTTPS port), and the task that serves it.
#[derive(Debug)]
struct OpenWrtSwitch {
    hardware_address: String,
    address: Ipv4Addr,
    switch: wrenway_fakes::openwrt::OpenWrt,
    task: tokio::task::JoinHandle<()>,
}

/// What a speed test measures (`speed-test`).
#[derive(Debug, Clone, Copy)]
pub struct Measures {
    pub download_bps: u64,
    pub upload_bps: u64,
    pub delay_us: u32,
}

/// Where something is plugged in behind a switch or an access point the simulator runs: that one's
/// hardware address, and its port (none: on an access point's Wi-Fi).
pub type Behind = (String, Option<u32>);

/// A switch, an access point or a printer that answers SNMP, with the agent it answers with and the
/// task that answers for it.
#[derive(Debug)]
struct Answer {
    answering: Answering,
    agent: wrenway_snmp::Agent,
    /// Started once its agent answers for what it is.
    task: Option<tokio::task::JoinHandle<()>>,
    switch: Option<SimulatedSwitch>,
}

#[derive(Debug)]
enum SimulatedSwitch {
    Zyxel(wrenway_fakes::gs1900::Gs1900, Vec<tokio::task::JoinHandle<()>>),
    Netgear(wrenway_fakes::gs108t::Gs108t, tokio::task::JoinHandle<()>),
}

impl SimulatedSwitch {
    fn tasks(self) -> Vec<tokio::task::JoinHandle<()>> {
        match self {
            Self::Zyxel(_, tasks) => tasks,
            Self::Netgear(_, task) => vec![task],
        }
    }
}

/// The signal a device on an access point's Wi-Fi is heard at until `lease --signal` says otherwise,
/// in dBm: close to the access point.
const SIGNAL_DBM: i32 = -50;

/// The speeds a simulated port and the far end advertise, fastest first: each port advertises
/// those up to what it was given (`speed --can`).
const SPEEDS: [u32; 6] = [10000, 5000, 2500, 1000, 100, 10];

#[derive(Debug)]
pub struct World {
    inner: Mutex<Inner>,
    /// Where the core serves HTTPS, which a device's browser reaches through `browse`.
    core_https: SocketAddr,
    /// The port its switches, access points and printers answer SNMP on.
    snmp_port: u16,
    /// The ports a GS1900 serves its web UI on, HTTPS and HTTP: the core's `--switch-https-port`
    /// and `--switch-http-port`.
    switch_web: (u16, u16),
    /// The port a Zyxel NWA serves its CLI on over SSH: the core's `--access-point-ssh-port`.
    access_point_ssh: u16,
    /// Observations as they happen, to every core that is observing.
    live: broadcast::Sender<Observation>,
    /// Told whenever the alarm or the clock changes, so the alarm is set again (`run_alarm`).
    rearm: Notify,
    /// What the core asked of the box's power last: nothing yet, a restart, or off.
    power: watch::Sender<Power>,
    /// The plugins it publishes and runs (`run --plugins`).
    plugins: std::sync::OnceLock<SimPlugins>,
    /// The releases of Wrenway it publishes (`run --releases`).
    releases: std::sync::OnceLock<Releases>,
    /// What the makers of switches and access points publish (`run --device-firmware`).
    makers: std::sync::OnceLock<Makers>,
    /// The lists of names a plugin has refused, as their makers publish them (`run --name-lists`).
    name_lists: std::sync::OnceLock<NameLists>,
}

#[derive(Debug)]
struct Inner {
    /// Every lease handed out so far. A core that connects hears them first.
    leases: Vec<Lease>,
    /// The hardware addresses of the devices on the network now, each with the address it is heard
    /// at. A core that connects hears them after the leases.
    online: BTreeMap<String, Option<String>>,
    /// The VLAN each switch or access point the simulator runs has its management on, by its hardware
    /// address, as `management` moved it (#199): the HAL hears it answer on that VLAN from then on.
    /// Every other address answers on the LAN untagged.
    management: BTreeMap<String, u16>,
    /// The lease on each port with an upstream. A core that connects hears them first, with the
    /// times they were obtained and first reached the internet, so it picks the same WAN again.
    upstreams: BTreeMap<u32, UpstreamLease>,
    /// The phones plugged into the box (#507).
    phones: Phones,
    /// The addresses the box holds in another DHCP server's range before Activate (#318): one on each
    /// port the DHCP area lists in `hold_addresses` whose lease is in private space, for a lease of
    /// [`HELD_LEASE`] from each time the core hands the area, kept to its end once the port isn't.
    held: Vec<HeldAddress>,
    /// The DHCP servers heard on a VLAN behind a port (#319), by port and VLAN, as `upstream --vlan`
    /// put them there. A core that connects hears them first.
    vlan_servers: Vec<VlanServer>,
    /// The simulated clock: the OS's clock, moved by this much since someone set it.
    offset: SignedDuration,
    /// The desired state the core last handed each area; `None` until it has.
    areas: Areas,
    /// The name filters the core last handed, whole.
    name_filters: NameFilters,
    /// The port of each device's browser that has one, by the device's hardware address: what
    /// `browse` opened for it.
    browsers: BTreeMap<String, u16>,
    /// What answers SNMP on the network, in the order it started to, each with the task that answers
    /// for it.
    snmp: Vec<Answer>,
    /// What is plugged in behind a switch or an access point the simulator runs, by its hardware
    /// address; anything else is on the box's port it was heard on.
    behind: BTreeMap<String, Behind>,
    /// What a port of a switch the simulator runs is set to run at, and what it and the far end
    /// advertise (`speed --on`), by the switch's hardware address and the port. Others run at 1 Gbit/s
    /// while something is on them, and have no link while nothing is, and answer no MAU-MIB.
    item_speeds: BTreeMap<(String, u32), PortSpeed>,
    /// What the ports of a switch the simulator runs are set to carry (`vlan`), by the switch's hardware
    /// address and the port. A switch listed tells its VLAN settings over Q-BRIDGE-MIB, every port it
    /// doesn't list as switches come; one not listed doesn't tell them.
    item_vlans: BTreeMap<String, BTreeMap<u32, wrenway_snmp::Vlans>>,
    /// The signal each device on an access point's Wi-Fi is heard at, in dBm, where `lease --signal`
    /// set it; [`SIGNAL_DBM`] otherwise.
    signals: BTreeMap<String, i32>,
    /// What each device hears, as it answers an OpenWrt access point that asks it (`hears`, #421): the
    /// signal of each access point's radio on 5 GHz (`true`) or 2.4 GHz.
    hears: BTreeMap<String, BTreeMap<(String, bool), i32>>,
    /// What each device's DHCP client sends as it asks (#224), by its hardware address, where `lease
    /// --vendor-class` or `--asks-for` set it: its leases carry it from then on. A device it isn't set
    /// for sends nothing the HAL reports.
    clients: BTreeMap<String, DhcpClient>,
    /// How many times the box restarted since the simulator started (`reboot`).
    reboots: u32,
    /// Every port the core had the box drop the link of (`bounce_port`), in order, since the simulator
    /// started.
    bounced: Vec<u32>,
    /// Every RADIUS Disconnect the core had the box send (`radius_disconnect`), in order, since the
    /// simulator started.
    disconnected: Vec<Disconnected>,
    /// Every device the core had the box take off its own Wi-Fi (`drop_from_wifi`), by hardware
    /// address, in order, since the simulator started.
    dropped_from_wifi: Vec<String>,
    /// How long ago the box booted: this much when `booted` was, and it runs on from there.
    since_boot: (SignedDuration, Instant),
    /// Which boot it is: another each time the box starts, and each time the simulator does.
    boot: String,
    /// Every hardware address the HAL heard since the box booted, in the order it first did, with the
    /// port it was last heard on. A core that connects hears them first.
    heard: Vec<HeardAddress>,
    /// The switches the box can't reach (`unreachable`, #207): the LLDP the HAL hears from each, and
    /// the tagged frames it drops of each, on its port. A core that connects hears them first.
    lldp: Vec<LldpNeighbour>,
    dropped: Vec<DroppedVlan>,
    /// What each device last announced of itself (`announce`, #506), by its hardware address. A core
    /// that connects hears them first.
    announced: BTreeMap<String, Announced>,
    /// What each port runs at, as `speed` set it: a port it never set has no link the NIC tells of.
    /// A core that connects hears every port's first.
    speeds: BTreeMap<u32, PortSpeed>,
    /// What each port carries, as `port-traffic` set it (#344): its byte counters when it was set, and
    /// the bits per second each rises by since; a port it never set counts nothing.
    carried: BTreeMap<u32, Carried>,
    /// The bits per second each device receives from and sends to the internet, by its hardware
    /// address, as `device-traffic` set it (#386).
    device_traffic: BTreeMap<String, [u64; 2]>,
    /// What each device carries to and from each server on the internet, by its hardware address and
    /// the server's name, as `site-traffic` set it (#390), and how much of it the core was told.
    site_traffic: BTreeMap<(String, String), (Carried, [u64; 2])>,
    /// What each device carried in each access group it was in, by its hardware address and the group.
    device_carried: BTreeMap<(String, String), Carried>,
    /// Whether the box runs live, from the install stick.
    live: bool,
    /// How many Ethernet ports the box has, numbered from 1 (`run --ports`).
    ports: u32,
    /// The box's own radio (`run --radio`).
    radio: Radio,
    /// The disks put in the box (`disk`), in the order of their slots.
    disks: Vec<Disk>,
    /// The disk an install made ready, waiting for the stick to be pulled.
    installing: Option<String>,
    /// The disk the box was installed on, once it restarted from it.
    installed_on: Option<String>,
    /// The box's two slots and the upgrade files on its sticks (`upgrade-stick`, `trial`).
    slots: Slots,
    /// The devices at each factory address, by the address. None yet: fake OpenWrt switches at
    /// `192.168.1.1` go here, each with its web server's listeners (`wrenway-sim openwrt`, #213).
    factory: BTreeMap<String, Vec<AtFactory>>,
    /// The hardware addresses that answered the latest probe of each factory address, which a relay
    /// goes by.
    probed: BTreeMap<String, Vec<String>>,
    /// The OpenWrt switches it runs (`openwrt`), in the order they started.
    openwrt: Vec<OpenWrtSwitch>,
    /// The Zyxel NWA access points it runs (`zyxel-nwa`), in the order they started.
    zyxel_nwa: Vec<ZyxelUnit>,
    /// What the speed tests measure, or why they fail, by `internet` or a hardware address, as
    /// `speed-test` set it.
    speed_tests: BTreeMap<String, Result<Measures, String>>,
    /// How many Zyxel NWAs it started: the next one listens at the address after theirs.
    zyxel_started: u32,
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            leases: Vec::new(),
            online: BTreeMap::new(),
            management: BTreeMap::new(),
            upstreams: BTreeMap::new(),
            phones: Phones::default(),
            held: Vec::new(),
            vlan_servers: Vec::new(),
            offset: SignedDuration::ZERO,
            name_filters: NameFilters::default(),
            areas: Areas::default(),
            browsers: BTreeMap::new(),
            snmp: Vec::new(),
            behind: BTreeMap::new(),
            item_speeds: BTreeMap::new(),
            item_vlans: BTreeMap::new(),
            signals: BTreeMap::new(),
            hears: BTreeMap::new(),
            clients: BTreeMap::new(),
            reboots: 0,
            bounced: Vec::new(),
            disconnected: Vec::new(),
            dropped_from_wifi: Vec::new(),
            since_boot: (SignedDuration::ZERO, Instant::now()),
            boot: another_boot(),
            heard: Vec::new(),
            lldp: Vec::new(),
            dropped: Vec::new(),
            announced: BTreeMap::new(),
            speeds: BTreeMap::new(),
            carried: BTreeMap::new(),
            device_traffic: BTreeMap::new(),
            site_traffic: BTreeMap::new(),
            device_carried: BTreeMap::new(),
            live: false,
            ports: DEFAULT_PORTS,
            radio: Radio::None,
            disks: Vec::new(),
            installing: None,
            installed_on: None,
            slots: Slots::running(env!("CARGO_PKG_VERSION")),
            factory: BTreeMap::new(),
            probed: BTreeMap::new(),
            openwrt: Vec::new(),
            zyxel_nwa: Vec::new(),
            zyxel_started: 0,
            speed_tests: BTreeMap::new(),
        }
    }
}

/// Why a device has no browser.
#[derive(Debug)]
pub enum NoBrowser {
    /// No device with that hardware address ever asked for an address.
    NoSuchDevice,
    /// Its port couldn't be opened.
    CantOpen(std::io::Error),
}

/// The core has handed the box no networks yet, so it serves no subnet a device could get an address
/// from (`lease --in-subnet`).
#[derive(Debug)]
pub struct NotServedYet;

/// What the core asked of the box's power.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    /// Nothing: the box runs on.
    On,
    /// A restart, the how-manyth since the simulator started.
    Reboot(u32),
    /// Off: the simulator stops, as a box that is turned off.
    Off,
}

/// The desired state the core last handed each area.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, zlink::introspect::Type)]
pub struct Areas {
    pub networks: Option<Networks>,
    // The name filters, with how many names each refuses.
    pub name_filters: Option<HandedNameFilters>,
    pub reachability: Option<Reachability>,
    pub rate_limits: Option<RateLimits>,
    pub dhcp: Option<Dhcp>,
    pub internet_off: Option<InternetOff>,
    pub radius: Option<Radius>,
    // The Wi-Fi the core last handed the box's own radio: null until it handed one.
    pub wifi: Option<HandedWifi>,
    // The plugins area the core last handed.
    pub plugins: Option<Plugins>,
    // The alarm the core set last. Once it has gone off it is null again, until the core sets one.
    pub alarm: Option<Alarm>,
}

/// The name filters the core handed, without the names they refuse: there may be a million of those.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, zlink::introspect::CustomType)]
pub struct HandedNameFilters {
    pub filters: Vec<HandedNameFilter>,
}

/// One of them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, zlink::introspect::CustomType)]
pub struct HandedNameFilter {
    // The ids of the access groups it is for.
    pub groups: Vec<String>,
    // How many names it refuses.
    pub refused: u32,
    pub allowed: Vec<String>,
    pub instead: Vec<NameInstead>,
    pub unreachable: Vec<String>,
}

impl From<&NameFilters> for HandedNameFilters {
    fn from(handed: &NameFilters) -> Self {
        let filter = |filter: &NameFilter| HandedNameFilter {
            groups: filter.groups.clone(),
            refused: u32::try_from(filter.refused.lines().count()).unwrap_or(u32::MAX),
            allowed: filter.allowed.clone(),
            instead: filter.instead.clone(),
            unreachable: filter.unreachable.clone(),
        };
        HandedNameFilters { filters: handed.filters.iter().map(filter).collect() }
    }
}

/// The Wi-Fi the core handed the box's own radio.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, zlink::introspect::CustomType)]
pub struct HandedWifi {
    // The household Wi-Fi's name. Null while the radio is to serve the setup Wi-Fi, before Activate.
    pub name: Option<String>,
    // The country the radio follows the rules of (ISO 3166-1): null for the setup Wi-Fi, and until the
    // owner answered it.
    pub country: Option<String>,
    // Whether the box's screen shows it, as a QR code that joins it.
    pub on_screen: bool,
    // Whether the radio serves it: false once the owner turned the box's own Wi-Fi off.
    pub on_router: bool,
}

/// The box has no radio of its own, so nothing joins its Wi-Fi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoRadio;

/// A RADIUS Disconnect the core had the box send.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, zlink::introspect::CustomType)]
pub struct Disconnected {
    // The switch or access point it went to, by the address it asks RADIUS from.
    pub client: String,
    // The hardware address it named, lowercase.
    pub hardware_address: String,
}

impl World {
    /// A world whose appliance serves HTTPS at `core_https`, and whose switches, access points and
    /// printers answer SNMP on `snmp_port`.
    pub fn new(core_https: SocketAddr, snmp_port: u16) -> Self {
        World {
            inner: Mutex::new(Inner::default()),
            core_https,
            snmp_port,
            switch_web: (1443, 1080),
            access_point_ssh: 1022,
            live: broadcast::channel(256).0,
            rearm: Notify::new(),
            power: watch::channel(Power::On).0,
            plugins: std::sync::OnceLock::new(),
            releases: std::sync::OnceLock::new(),
            makers: std::sync::OnceLock::new(),
            name_lists: std::sync::OnceLock::new(),
        }
    }

    /// The box runs plugins from now on, and the example's are published in `folder`, which is the
    /// simulator's own.
    pub fn takes_plugins(&self, folder: &std::path::Path) -> std::io::Result<()> {
        let live = self.live.clone();
        // Nobody may be observing.
        let plugins = SimPlugins::in_folder(folder, move |states| drop(live.send(Observation::plugins(states))))?;
        let _ = self.plugins.set(plugins);
        Ok(())
    }

    /// Its plugins; `None` on a box that takes none.
    pub fn plugins(&self) -> Option<&SimPlugins> {
        self.plugins.get()
    }

    /// What plugin `id` keeps, saved into `file`, or put back from it.
    pub fn plugin_data(&self, id: &str, file: &str, back: bool) -> Result<(), String> {
        let host = &self.plugins().ok_or("this box runs no plugins")?.host;
        if back { host.restore_data(id, file.as_ref()) } else { host.save_data(id, file.as_ref()) }
    }

    /// The core handed over the plugins area.
    pub fn handed_plugins(&self, desired: Plugins) -> Result<(), String> {
        if let Some(plugins) = self.plugins() {
            plugins.host.apply(desired.clone())?;
        }
        self.lock().areas.plugins = Some(desired);
        Ok(())
    }

    /// A device asked for an address and got a lease: an address on the computer's loopback, one per
    /// device, from 127.0.2.100 up, so that a browser can come from it (`browse`). A device asking
    /// again gets its lease again, with its new hostname.
    /// A device that asks is on the network, so it is online from then on, and the core hears that
    /// too, after the lease.
    /// It is plugged into `box_port` when that is given, or behind a switch or an access point the
    /// simulator runs (`on`, [`World::plug_check`]), which moves it there; otherwise it stays where it
    /// was heard, or is heard on [`HEARD_ON`] when new. Plugged in, it asked again for an address
    /// (`asked_again`, #182); otherwise it renewed its lease.
    #[cfg(test)]
    pub fn lease(
        &self,
        hardware_address: String,
        hostname: Option<String>,
        box_port: Option<u32>,
        on: Option<Behind>,
    ) -> Lease {
        self.lease_from(hardware_address, hostname, box_port, on, false).expect("the loopback is always there")
    }

    /// As [`World::lease`], but with `in_subnet` the address is one from the subnet the box serves the
    /// device from now, as the core last handed the networks and DHCP areas ([`served_subnet`]): its
    /// access group's subnet, the newcomers' group's for a device it lists in no group (#206), or the
    /// LAN subnet.
    /// That is the address a real device gets, and how a test sees a device follow a move (or not
    /// yet); a browser can't come from it, since it isn't on the computer's loopback. The host part is
    /// 100 up, one per device, as on the loopback, but for a device with a reserved address, which
    /// gets that one (#496). Refused while the core has handed no networks.
    pub fn lease_from(
        &self,
        hardware_address: String,
        hostname: Option<String>,
        box_port: Option<u32>,
        on: Option<Behind>,
        in_subnet: bool,
    ) -> Result<Lease, NotServedYet> {
        let mut inner = self.lock();
        let known = inner.leases.iter().position(|l| l.hardware_address == hardware_address);
        let n = known.unwrap_or(inner.leases.len());
        let nth = |first: Ipv4Addr| Ipv4Addr::from(u32::from(first) + n as u32);
        let address = if in_subnet {
            let first = served_subnet(&inner.areas, &hardware_address).ok_or(NotServedYet)?;
            reserved_address(&inner.areas, &hardware_address).unwrap_or(nth(first))
        } else {
            nth(FIRST_DEVICE_ADDRESS)
        };
        // Kept as a lease the server holds, which a core that connects later hears again; the core
        // observing now hears it granted, by the simulated clock.
        let lease = Lease {
            hardware_address: hardware_address.clone(),
            ip_address: address.to_string(),
            hostname,
            granted: None,
            asked_again: false,
            client: inner.clients.get(&hardware_address).cloned(),
        };
        match known {
            Some(n) => inner.leases[n] = lease.clone(),
            None => inner.leases.push(lease.clone()),
        }
        // Plugged in somewhere, even where it was, its link came up and it asked again (#182);
        // otherwise it renewed.
        let asked_again = box_port.is_some() || on.is_some();
        let granted = Lease { granted: Some(Time(inner.now())), asked_again, ..lease.clone() };
        let _ = self.live.send(Observation::lease(granted));
        self.plug(&mut inner, &hardware_address, box_port, on);
        // Heard where it answers SNMP, when it does, and otherwise at its lease.
        let answering = inner.snmp.iter().find(|a| a.answering.hardware_address == hardware_address);
        let at = answering.map_or_else(|| lease.ip_address.clone(), |a| a.answering.ip_address.clone());
        self.heard_at(&mut inner, hardware_address, at);
        self.settle(&mut inner);
        Ok(lease)
    }

    /// A device is on the network at `address`, which it didn't get from the box: another DHCP server
    /// handed it out (#321), or it was set by hand. It is plugged in as [`World::lease_from`] plugs one
    /// in, and heard online at that address, as a HAL hears any address on the network, with no lease
    /// from the box. It asks the box for an address with a lease, and is heard at that one from then on.
    pub fn online_at(&self, hardware_address: String, address: Ipv4Addr, box_port: Option<u32>, on: Option<Behind>) {
        let mut inner = self.lock();
        self.plug(&mut inner, &hardware_address, box_port, on);
        self.heard_at(&mut inner, hardware_address, address.to_string());
        self.settle(&mut inner);
    }

    /// The device, switch, access point or printer with this hardware address left the network: it is
    /// offline. A device keeps its lease, as a real device does for hours, and comes back by asking
    /// for an address again; something that answered SNMP stops answering, as when it is unplugged,
    /// and comes back when told to answer again. `None` when nothing with that address ever asked for
    /// an address or answers SNMP.
    pub async fn leave(&self, hardware_address: String) -> Option<Presence> {
        let (presence, stopped) = {
            let mut inner = self.lock();
            let leased = inner.leases.iter().any(|l| l.hardware_address == hardware_address)
                || inner.online.contains_key(&hardware_address);
            let (stopped, answering) = std::mem::take(&mut inner.snmp)
                .into_iter()
                .partition::<Vec<_>, _>(|answer| answer.answering.hardware_address == hardware_address);
            inner.snmp = answering;
            // An OpenWrt switch stops serving, and is at no factory address any more.
            let (unplugged, running) = std::mem::take(&mut inner.openwrt)
                .into_iter()
                .partition::<Vec<_>, _>(|o| o.hardware_address == hardware_address);
            inner.openwrt = running;
            // A Zyxel NWA stops serving: plugged in again, it is another at its factory settings.
            let (gone, running) = std::mem::take(&mut inner.zyxel_nwa)
                .into_iter()
                .partition::<Vec<_>, _>(|z| z.hardware_address == hardware_address);
            inner.zyxel_nwa = running;
            for there in inner.factory.values_mut() {
                there.retain(|(answer, _)| answer.hardware_address != hardware_address);
            }
            for unit in gone {
                inner.management.remove(&unit.hardware_address);
                unit.task.abort();
            }
            if !leased && stopped.is_empty() && unplugged.is_empty() {
                return None;
            }
            for openwrt in unplugged {
                // Plugged in again, it is another at its first boot.
                inner.management.remove(&openwrt.hardware_address);
                openwrt.task.abort();
            }
            let presence = Presence::offline(hardware_address);
            if inner.online.remove(&presence.hardware_address).is_some() {
                let _ = self.live.send(Observation::presence(presence.clone()));
            }
            self.settle(&mut inner);
            (presence, stopped)
        };
        // Its socket is closed once the task has stopped, so it can answer there again at once.
        let tasks: Vec<_> = stopped
            .into_iter()
            .flat_map(|answer| {
                answer.switch.map(SimulatedSwitch::tasks).unwrap_or_default().into_iter().chain(answer.task)
            })
            .collect();
        for task in tasks {
            task.abort();
            let _ = task.await;
        }
        Some(presence)
    }

    /// The address the device with this hardware address leased, if it has.
    /// A browser on the device with this hardware address: the device's address, and the port on
    /// `127.0.0.1` whose connections reach the core from that address. A device has one port, opened
    /// the first time it is asked for.
    pub async fn browser(&self, hardware_address: &str) -> Result<(Ipv4Addr, u16), NoBrowser> {
        let (address, kept) = {
            let inner = self.lock();
            let lease =
                inner.leases.iter().find(|l| l.hardware_address == hardware_address).ok_or(NoBrowser::NoSuchDevice)?;
            let address = lease.ip_address.parse::<Ipv4Addr>().expect("the simulator leases IPv4 addresses");
            (address, inner.browsers.get(hardware_address).copied())
        };
        if let Some(port) = kept {
            return Ok((address, port));
        }
        let opened = crate::browsers::open(address, self.core_https).await.map_err(NoBrowser::CantOpen)?;
        // Two asking at once may both have opened one: both get the one kept.
        Ok((address, *self.lock().browsers.entry(hardware_address.to_string()).or_insert(opened)))
    }

    /// Something with a fixed address starts answering SNMP at `address` on the computer's
    /// loopback, on the simulator's SNMP port, as `answering` says (its address and port are filled
    /// in here). It never asks for an address, but it is on the network: the core hears that it is
    /// online, at `address`, as a HAL sees any hardware address on the network. It answers until it
    /// leaves (`leave`) or the simulator stops. A socket can be bound to any address of
    /// `127.0.0.0/8` on Linux, so no setup and no privileges are needed.
    ///
    /// A switch or an access point answers for its wiring too, as it is now and as it changes: each
    /// port's speed, what it learned there, and its LLDP neighbour there ([`ports_of`]). It is plugged
    /// into `box_port`, or behind another (`answering.on`), as a device is.
    pub async fn answer_snmp(
        &self,
        kind: wrenway_snmp::Kind,
        address: Ipv4Addr,
        answering: Answering,
        box_port: Option<u32>,
    ) -> std::io::Result<Answering> {
        self.answer_as(kind, address, answering, box_port, wrenway_snmp::Agent::default(), None).await
    }

    /// As [`World::answer_snmp`], with `agent`, and the fake GS1900 it is the agent of, if any.
    async fn answer_as(
        &self,
        kind: wrenway_snmp::Kind,
        address: Ipv4Addr,
        mut answering: Answering,
        box_port: Option<u32>,
        agent: wrenway_snmp::Agent,
        switch: Option<SimulatedSwitch>,
    ) -> std::io::Result<Answering> {
        bytes(&answering.hardware_address).ok_or_else(|| std::io::Error::other("a hardware address of six bytes"))?;
        let socket = tokio::net::UdpSocket::bind((address, self.snmp_port)).await?;
        answering.kind = kind.name().to_string();
        answering.ip_address = address.to_string();
        answering.port = self.snmp_port;
        let hardware_address = answering.hardware_address.clone();
        let on = answering.on.clone().map(|item| (item, answering.on_port));
        let mut inner = self.lock();
        self.plug(&mut inner, &hardware_address, box_port, on);
        // Plugged in where it was before, when nothing says where.
        if let Some((item, port)) = inner.behind.get(&hardware_address) {
            (answering.on, answering.on_port) = (Some(item.clone()), *port);
        }
        if matches!(switch, Some(SimulatedSwitch::Netgear(..))) {
            inner.management.remove(&hardware_address);
            self.factory_device(&mut inner, &hardware_address, address, GS108T_FALLBACK_ADDRESS, self.switch_web.1);
        } else {
            self.heard_at(&mut inner, hardware_address, address.to_string());
        }
        inner.snmp.push(Answer { answering: answering.clone(), agent: agent.clone(), task: None, switch });
        self.settle(&mut inner);
        // It answers once its agent holds what it is.
        if let Some(answer) = inner.snmp.last_mut() {
            answer.task = Some(tokio::spawn(agent.serve(socket)));
        }
        Ok(answering)
    }

    /// A GS1900-10HP as it comes from the factory (`wrenway-fakes`) answers at `address`, as
    /// [`World::answer_snmp`] has a switch answer, its wiring as the simulator has it: its system group,
    /// firmware, VLANs and `public` read-write as the factory leaves them, so the core offers to adopt
    /// it; and its web UI on the switch web ports (HTTPS and HTTP), which the core adopts it through.
    /// Its management moving to a VLAN by its web UI is heard there, as by `management`; a power cycle
    /// ([`World::power_cycle`]) brings back what it last saved. It tells it runs `firmware`, or the
    /// version adoption was tested on.
    pub async fn answer_gs1900(
        self: &Arc<Self>,
        address: Ipv4Addr,
        answering: Answering,
        box_port: Option<u32>,
        firmware: Option<&str>,
    ) -> std::io::Result<Answering> {
        use wrenway_fakes::gs1900::{Gs1900, TESTED_FIRMWARE};
        let hardware_address = bytes(&answering.hardware_address)
            .ok_or_else(|| std::io::Error::other("a hardware address of six bytes"))?;
        let ports = answering.ports.unwrap_or(10);
        // A real one's writes show 0.5 to 4 seconds later; the simulator's a little sooner.
        let firmware = firmware.unwrap_or(TESTED_FIRMWARE);
        let switch = Gs1900::factory(hardware_address, &answering.model, firmware, ports, Duration::from_millis(300));
        let (https, http) = self.switch_web;
        let https = tokio::net::TcpListener::bind((address, https)).await?;
        let http = tokio::net::TcpListener::bind((address, http)).await?;
        let tasks =
            vec![tokio::spawn(switch.clone().serve_https(https)), tokio::spawn(switch.clone().serve_http(http))];
        let (world, item) = (Arc::downgrade(self), answering.hardware_address.clone());
        switch.on_management(move |vlan| {
            if let Some(world) = world.upgrade() {
                world.set_management(&item, (vlan != 1).then_some(vlan));
            }
        });
        let agent = switch.agent();
        let kind = wrenway_snmp::Kind::Switch;
        self.answer_as(kind, address, answering, box_port, agent, Some(SimulatedSwitch::Zyxel(switch, tasks))).await
    }

    /// A GS108T starts at its fallback address. Its HTTP listener is reached through the
    /// factory relay until the restart adoption gives it takes a lease on the LAN, where it is
    /// managed (#257), and SNMP starts answering.
    pub async fn answer_gs108t(
        self: &Arc<Self>,
        address: Ipv4Addr,
        answering: Answering,
        box_port: Option<u32>,
        ignore_station_once: bool,
        hold_lease: bool,
    ) -> std::io::Result<Answering> {
        let mac =
            bytes(&answering.hardware_address).ok_or_else(|| std::io::Error::other("invalid hardware address"))?;
        let switch = wrenway_fakes::gs108t::Gs108t::factory(mac, 8);
        if ignore_station_once {
            switch.ignore_station_once();
        }
        if hold_lease {
            switch.hold_lease();
        }
        let listener = tokio::net::TcpListener::bind((address, self.switch_web.1)).await?;
        let task = tokio::spawn(switch.clone().serve_http(listener));
        let (world, item) = (Arc::downgrade(self), answering.hardware_address.clone());
        switch.on_lease(move || {
            if let Some(world) = world.upgrade() {
                let mut inner = world.lock();
                world.management_lease(&mut inner, &item, address, None, GS108T_FALLBACK_ADDRESS, None);
            }
        });
        self.answer_as(
            wrenway_snmp::Kind::Switch,
            address,
            answering,
            box_port,
            switch.agent(),
            Some(SimulatedSwitch::Netgear(switch, task)),
        )
        .await
    }

    /// The simulated GS108T `item`, holding its lease, is heard at it: `false` when the simulator
    /// runs no such switch.
    pub fn release_lease(&self, item: &str) -> bool {
        let inner = self.lock();
        let answer = inner.snmp.iter().find(|a| a.answering.hardware_address == item);
        let Some(SimulatedSwitch::Netgear(switch, _)) = answer.and_then(|a| a.switch.as_ref()) else {
            return false;
        };
        let switch = switch.clone();
        drop(inner);
        switch.release_lease();
        true
    }

    /// The simulated switch `item` loses power and starts again on what
    /// it last saved: `false` when the simulator runs no such switch. An OpenWrt whose management
    /// that moves is heard where it is then: back at its factory address, or at its lease.
    pub fn power_cycle(&self, item: &str) -> bool {
        let (gs1900, openwrt) = {
            let inner = self.lock();
            let answer = inner.snmp.iter().find(|a| a.answering.hardware_address == item);
            (
                match answer.and_then(|a| a.switch.as_ref()) {
                    Some(SimulatedSwitch::Zyxel(switch, _)) => Some(switch.clone()),
                    Some(SimulatedSwitch::Netgear(switch, _)) => {
                        switch.power_cycle();
                        return true;
                    }
                    None => None,
                },
                inner.openwrt.iter().find(|o| o.hardware_address == item).map(|o| o.switch.clone()),
            )
        };
        match (gs1900, openwrt) {
            (Some(switch), _) => switch.power_cycle(),
            (None, Some(switch)) => switch.power_cycle(),
            (None, None) => return false,
        }
        true
    }

    /// A device that takes power, of `class`, is plugged into port `port` of the simulated GS1900
    /// `item` (#237); `None` unplugs it. `Err` when the simulator runs no such GS1900, or that port
    /// has no PoE.
    pub fn plug_powered(&self, item: &str, port: u32, class: Option<u8>) -> Result<(), PlugError> {
        let inner = self.lock();
        let answer = inner.snmp.iter().find(|a| a.answering.hardware_address == item);
        let Some(SimulatedSwitch::Zyxel(switch, _)) = answer.and_then(|a| a.switch.as_ref()) else {
            return Err(PlugError::NoSuchItem);
        };
        if !switch.poe_ports().contains(&port) {
            return Err(PlugError::NoSuchPort);
        }
        switch.plug_powered(port, class);
        Ok(())
    }

    /// Port `port` of the simulated GS1900 or GS108T `item` receives `in_bps` and sends `out_bps`
    /// bits per second from now on (#340): its byte counters rise by as much. `Err` when the simulator
    /// runs no such switch, or it has no such port.
    pub fn traffic(&self, item: &str, port: u32, in_bps: u64, out_bps: u64) -> Result<(), PlugError> {
        let inner = self.lock();
        let answer = inner.snmp.iter().find(|a| a.answering.hardware_address == item).ok_or(PlugError::NoSuchItem)?;
        if !(1..=answer.answering.ports.unwrap_or(0)).contains(&port) {
            return Err(PlugError::NoSuchPort);
        }
        match &answer.switch {
            Some(SimulatedSwitch::Zyxel(switch, _)) => switch.traffic(port, in_bps, out_bps),
            Some(SimulatedSwitch::Netgear(switch, _)) => switch.traffic(port, in_bps, out_bps),
            None => return Err(PlugError::NoSuchItem),
        }
        Ok(())
    }

    /// An OpenWrt switch at its first boot (`wrenway-fakes`), with the hardware address
    /// `hardware_address`, is plugged in, into `box_port` or behind a switch or an access point (`on`),
    /// as a device is (#213). It sits at its factory address, [`OPENWRT_FACTORY_ADDRESS`], asks for no
    /// address and answers SNMP not at all: the HAL hears it online at no address, and finds it there
    /// when the core probes that address, relaying to it on the loopback, where it serves its ubus over
    /// HTTPS on the switch HTTPS port. Its management moving onto a VLAN, it leaves its factory
    /// address for a lease at that loopback address, heard on that VLAN; moving back (OpenWrt put its
    /// changes back, or a power cycle brought back its first boot), it is at its factory address again.
    /// Gives where it listens, and the box's port it is heard on. Plugged in again, it moves. Behind
    /// another OpenWrt it runs, what reaches it crosses that one's port, so the core's bursts place it
    /// there (#221); a device behind one isn't placed, since the core's datagrams toward a device's
    /// address reach nothing of the simulator's.
    pub async fn answer_openwrt(
        self: &Arc<Self>,
        hardware_address: &str,
        wifi_router: bool,
        box_port: Option<u32>,
        on: Option<Behind>,
    ) -> std::io::Result<(Ipv4Addr, Option<u32>)> {
        let running = {
            let inner = self.lock();
            inner.openwrt.iter().find(|o| o.hardware_address == hardware_address).map(|o| o.address)
        };
        let address = match running {
            Some(address) => address,
            None => {
                let n = self.lock().openwrt.len() as u32;
                let address = Ipv4Addr::from(u32::from(FIRST_OPENWRT_ADDRESS) + n);
                let listener = tokio::net::TcpListener::bind((address, self.switch_web.0)).await?;
                // A real one puts its changes back within 90 seconds unless confirmed; the fake too.
                let switch = wrenway_fakes::openwrt::OpenWrt::first_boot().keeping_time();
                switch.restarts_in(UPGRADES_IN);
                if wifi_router {
                    switch.lay_out_as_wifi_router();
                    switch.add_a_5_ghz_radio();
                }
                switch.radios_from(hardware_address);
                let task = tokio::spawn(switch.clone().serve_https(listener));
                let (world, item) = (Arc::downgrade(self), hardware_address.to_string());
                switch.on_management(move |vlan| {
                    if let Some(world) = world.upgrade() {
                        world.openwrt_moved(&item, vlan);
                    }
                });
                let at = OpenWrtSwitch { hardware_address: hardware_address.to_string(), address, switch, task };
                self.lock().openwrt.push(at);
                address
            }
        };
        let mut inner = self.lock();
        // Behind another OpenWrt it runs, what the core sends it crosses that one's port (#221), as
        // the core's bursts that locate it watch.
        let upstream = on.as_ref().and_then(|(item, port)| {
            let upstream = inner.openwrt.iter().find(|o| o.hardware_address.eq_ignore_ascii_case(item))?;
            Some((upstream.switch.clone(), (*port)?))
        });
        if let (Some((upstream, port)), Some(me)) =
            (upstream, inner.openwrt.iter().find(|o| o.hardware_address == hardware_address))
        {
            me.switch.plug_into(&upstream, port);
        }
        self.plug(&mut inner, hardware_address, box_port, on);
        let port = box_port_of(&inner, hardware_address);
        if !inner.management.contains_key(hardware_address) {
            self.at_its_factory_address(&mut inner, hardware_address, address);
        }
        self.settle(&mut inner);
        Ok((address, port))
    }

    /// The OpenWrt switch `item` moved its management onto `vlan`, or back onto the LAN untagged
    /// (`None`), at its first boot's address again.
    fn openwrt_moved(&self, item: &str, vlan: Option<u16>) {
        let mut inner = self.lock();
        let Some(address) = inner.openwrt.iter().find(|o| o.hardware_address == item).map(|o| o.address) else {
            return;
        };
        let Some(vlan) = vlan else {
            inner.management.remove(item);
            self.at_its_factory_address(&mut inner, item, address);
            return;
        };
        self.management_lease(&mut inner, item, address, Some(vlan), OPENWRT_FACTORY_ADDRESS, Some("OpenWrt".into()));
    }

    /// A Zyxel NWA50AX PRO at its factory settings (`wrenway-fakes`), with the hardware address
    /// `hardware_address` and the password on its label `label`, is plugged in, into `box_port` or
    /// behind a switch or an access point (`on`), as a device is (#251). It asks for a lease with its
    /// hostname at once, at an address of the loopback of its own, where it serves its CLI over SSH
    /// on the access point SSH port: the core recognises it by that hostname and offers to adopt it.
    /// Its management moved onto a VLAN (by hand: its adoption leaves it on the LAN, #291), its lease
    /// is heard there. Gives where it listens, and the box's port it is heard on. Plugged in again, it
    /// moves.
    pub async fn answer_zyxel_nwa(
        self: &Arc<Self>,
        hardware_address: &str,
        label: &str,
        box_port: Option<u32>,
        on: Option<Behind>,
    ) -> std::io::Result<(Ipv4Addr, Option<u32>)> {
        let running = {
            let inner = self.lock();
            inner.zyxel_nwa.iter().find(|z| z.hardware_address == hardware_address).map(|z| z.address)
        };
        let address = match running {
            Some(address) => address,
            None => {
                let n = self.lock().zyxel_started;
                self.lock().zyxel_started += 1;
                let address = Ipv4Addr::from(u32::from(FIRST_ZYXEL_NWA_ADDRESS) + n);
                let listener = tokio::net::TcpListener::bind((address, self.access_point_ssh)).await?;
                let unit = wrenway_fakes::zyxel_nwa::ZyxelNwa::factory(label, n as u8 + 1);
                unit.restarts_in(UPGRADES_IN);
                let task = tokio::spawn(unit.clone().serve(listener));
                let (world, item) = (Arc::downgrade(self), hardware_address.to_string());
                unit.on_management(move |vlan| {
                    if let Some(world) = world.upgrade() {
                        world.zyxel_nwa_moved(&item, vlan);
                    }
                });
                let at = ZyxelUnit { hardware_address: hardware_address.to_string(), address, unit, task };
                self.lock().zyxel_nwa.push(at);
                address
            }
        };
        let mut inner = self.lock();
        self.plug(&mut inner, hardware_address, box_port, on);
        let port = box_port_of(&inner, hardware_address);
        if !inner.management.contains_key(hardware_address) {
            self.management_lease(&mut inner, hardware_address, address, None, "", Some(ZYXEL_NWA_HOSTNAME.into()));
        }
        self.settle(&mut inner);
        Ok((address, port))
    }

    /// The Zyxel NWA `item` moved its management onto `vlan`, or back onto the LAN untagged (`None`).
    fn zyxel_nwa_moved(&self, item: &str, vlan: Option<u16>) {
        let mut inner = self.lock();
        let Some(address) = inner.zyxel_nwa.iter().find(|z| z.hardware_address == item).map(|z| z.address) else {
            return;
        };
        self.management_lease(&mut inner, item, address, vlan, "", Some(ZYXEL_NWA_HOSTNAME.into()));
    }

    /// `item` is at a lease at `address`, its management on `vlan` (`None`: untagged), and no longer
    /// at its `factory` address.
    fn management_lease(
        &self,
        inner: &mut Inner,
        item: &str,
        address: Ipv4Addr,
        vlan: Option<u16>,
        factory: &str,
        hostname: Option<String>,
    ) {
        match vlan {
            Some(vlan) => inner.management.insert(item.to_string(), vlan),
            None => inner.management.remove(item),
        };
        if let Some(there) = inner.factory.get_mut(factory) {
            there.retain(|(answer, _)| answer.hardware_address != item);
        }
        let lease = Lease {
            hardware_address: item.to_string(),
            ip_address: address.to_string(),
            hostname,
            granted: None,
            asked_again: false,
            client: None,
        };
        inner.leases.retain(|l| l.hardware_address != item);
        inner.leases.push(lease.clone());
        let granted = Lease { granted: Some(Time(inner.now())), asked_again: true, ..lease };
        let _ = self.live.send(Observation::lease(granted));
        inner.online.insert(item.to_string(), Some(address.to_string()));
        let _ = self.live.send(Observation::presence(presence_of(inner, item, Some(address.to_string()))));
    }

    /// The OpenWrt switch `item`, listening at `address`, is at its factory address: a probe finds it
    /// there, and the HAL hears it online at no address. Called under the lock.
    fn at_its_factory_address(&self, inner: &mut Inner, item: &str, address: Ipv4Addr) {
        self.factory_device(inner, item, address, OPENWRT_FACTORY_ADDRESS, self.switch_web.0);
        let _ = self.live.send(Observation::presence(presence_of(inner, item, None)));
    }

    fn factory_device(&self, inner: &mut Inner, item: &str, address: Ipv4Addr, factory: &str, port: u16) {
        let there = inner.factory.entry(factory.to_string()).or_default();
        if !there.iter().any(|(answer, _)| answer.hardware_address == item) {
            let answer = FactoryAnswer { hardware_address: item.to_string(), port: None };
            there.push((answer, BTreeMap::from([(port, SocketAddr::from((address, port)))])));
        }
        // Other switches learn it, even when only the factory relay can reach it.
        inner.online.insert(item.to_string(), None);
    }

    /// Its Zyxel NWAs serve their CLI over SSH on this port.
    pub fn with_access_point_ssh(mut self, port: u16) -> Self {
        self.access_point_ssh = port;
        self
    }

    /// Its GS1900s serve their web UI on these ports, HTTPS and HTTP.
    pub fn with_switch_web(mut self, https: u16, http: u16) -> Self {
        self.switch_web = (https, http);
        self
    }

    /// What answers SNMP on the network.
    pub fn answering_snmp(&self) -> Vec<Answering> {
        self.lock().snmp.iter().map(|answer| answer.answering.clone()).collect()
    }

    /// Whether `hardware_address` may be plugged in at `on`: behind a switch or an access point the
    /// simulator runs (an OpenWrt switch among them), at one of a switch's ports, or on an access point's Wi-Fi (no port), and not
    /// behind itself.
    pub fn plug_check(&self, hardware_address: &str, (item, port): &Behind) -> Result<(), PlugError> {
        let inner = self.lock();
        let answer = inner.snmp.iter().find(|a| a.answering.hardware_address == *item && a.answering.ports.is_some());
        // An OpenWrt switch it runs has its four ports (#221), and a Wi-Fi router its Wi-Fi too (#421).
        let openwrt = inner.openwrt.iter().find(|o| o.hardware_address == *item);
        let fits = match (answer.map(|a| (a.answering.kind.as_str(), a.answering.ports)), port) {
            (Some(("access_point", _)), None) => true,
            (Some(("switch", ports)), Some(port)) => (1..=ports.unwrap_or(0)).contains(port),
            (None, Some(port)) if openwrt.is_some() => (1..=wrenway_fakes::openwrt::PORTS).contains(port),
            (None, None) if openwrt.is_some_and(|o| o.switch.has_wifi()) => true,
            (None, _) if openwrt.is_none() => return Err(PlugError::NoSuchItem),
            _ => false,
        };
        if !fits {
            return Err(PlugError::NoSuchPort);
        }
        if item == hardware_address || under(&inner, hardware_address).contains(item.as_str()) {
            return Err(PlugError::BehindItself);
        }
        Ok(())
    }

    /// The device with this hardware address is heard at `signal_dbm` on an access point's Wi-Fi, from
    /// its next `lease` on.
    pub fn set_signal(&self, hardware_address: &str, signal_dbm: i32) {
        self.lock().signals.insert(hardware_address.to_string(), signal_dbm);
    }

    /// The device with this hardware address hears each access point's radio on 5 GHz (`true`) or
    /// 2.4 GHz at the signal given, and nothing else, from now on (#421).
    pub fn set_hears(&self, hardware_address: &str, hears: BTreeMap<(String, bool), i32>) {
        let mut inner = self.lock();
        inner.hears.insert(hardware_address.to_string(), hears);
        self.settle(&mut inner);
    }

    /// The device with `hardware_address` has a DHCP client that sends `sent` as it asks (#224): its
    /// leases carry it from now on, as the HAL reports what a real one sent.
    pub fn set_dhcp_client(&self, hardware_address: &str, sent: DhcpClient) {
        self.lock().clients.insert(hardware_address.to_string(), sent);
    }

    /// A device announces a name for itself on the network, and what it is (#506), which the simulator
    /// reports as a HAL does.
    pub fn announce(&self, announced: Announced) {
        let mut inner = self.lock();
        inner.announced.insert(announced.hardware_address.clone(), announced.clone());
        let _ = self.live.send(Observation::announced(announced));
    }

    /// Port `port` of the switch `item` the simulator runs runs at `speed_mbps` (`None`: it has no
    /// link), and it and the far end both advertise the speeds up to `can_mbps`, which its agent tells
    /// over MAU-MIB (`None`: it answers no MAU-MIB for the port): its agent says so from now on.
    /// `None` when the simulator runs no such switch, or it has no such port.
    pub fn set_item_speed(
        &self,
        item: &str,
        port: u32,
        speed_mbps: Option<u32>,
        can_mbps: Option<u32>,
    ) -> Option<PortSpeed> {
        let mut inner = self.lock();
        let answer =
            inner.snmp.iter().find(|a| a.answering.hardware_address == item && a.answering.kind == "switch")?;
        if !(1..=answer.answering.ports.unwrap_or(0)).contains(&port) {
            return None;
        }
        let speed = advertising(port, speed_mbps, can_mbps);
        inner.item_speeds.insert((item.to_string(), port), speed.clone());
        self.settle(&mut inner);
        Some(speed)
    }

    /// The switch or access point `item` the simulator runs answers `communities` from now on, each
    /// as it may, and no other, as its owner sets it up by hand (#194): until then it answers
    /// `public`, read-write, as many come. `false` when the simulator runs no such switch or access
    /// point.
    pub fn set_communities(&self, item: &str, communities: &[(String, wrenway_snmp::Access)]) -> bool {
        let inner = self.lock();
        let Some(answer) =
            inner.snmp.iter().find(|a| a.answering.hardware_address == item && a.answering.kind != "printer")
        else {
            return false;
        };
        answer.agent.communities(communities.iter().map(|(c, access)| (c.as_str(), *access)));
        true
    }

    /// The switch or access point `item` the simulator runs has its management moved onto `vlan`, as
    /// its owner does by its last step (#199), or back onto the LAN untagged (`None`): the HAL hears
    /// it answer there from now on, and every observing core hears so at once while it is online.
    /// `false` when the simulator runs no such switch or access point.
    pub fn set_management(&self, item: &str, vlan: Option<u16>) -> bool {
        let mut inner = self.lock();
        if !inner.snmp.iter().any(|a| a.answering.hardware_address == item && a.answering.kind != "printer") {
            return false;
        }
        let before = match vlan {
            Some(vlan) => inner.management.insert(item.to_string(), vlan),
            None => inner.management.remove(item),
        };
        if before != vlan
            && let Some(at) = inner.online.get(item).cloned()
        {
            let _ = self.live.send(Observation::presence(presence_of(&inner, item, at)));
        }
        true
    }

    /// Port `port` of the switch `item` the simulator runs is set to carry `vlans`: its agent tells
    /// so over Q-BRIDGE-MIB from now on, with every port not set as switches come. `None` when the
    /// simulator runs no such switch, or it has no such port.
    pub fn set_item_vlans(&self, item: &str, port: u32, vlans: wrenway_snmp::Vlans) -> Option<wrenway_snmp::Vlans> {
        let mut inner = self.lock();
        let answer =
            inner.snmp.iter().find(|a| a.answering.hardware_address == item && a.answering.kind == "switch")?;
        if !(1..=answer.answering.ports.unwrap_or(0)).contains(&port) {
            return None;
        }
        inner.item_vlans.entry(item.to_string()).or_default().insert(port, vlans.clone());
        self.settle(&mut inner);
        Some(vlans)
    }

    /// An upstream DHCP server on `port` (a modem, or another router) gave the appliance a lease,
    /// with the internet coming through it or not. Port N gets the documentation address
    /// 198.51.100.(100 + N), with 198.51.100.1 as its gateway, unless `address` names one, whose
    /// /24's first address is then the gateway. A port that has a lease already keeps it, with the
    /// internet as said here; one at another address than `address` is a new lease. `server`: the
    /// hardware address the server's offers come from, as the HAL tells it (#318).
    pub fn upstream(&self, port: u32, internet: bool, address: Option<Ipv4Addr>, server: Option<String>) -> Upstream {
        let mut inner = self.lock();
        let now = inner.now();
        let (address, gateway) = match address {
            Some(address) => {
                let [a, b, c, _] = address.octets();
                (address.to_string(), format!("{a}.{b}.{c}.1"))
            }
            None => (format!("198.51.100.{}", 100 + port), "198.51.100.1".to_string()),
        };
        if inner.upstreams.get(&port).is_some_and(|lease| lease.address != address) {
            inner.upstreams.remove(&port);
        }
        let lease = inner.upstreams.entry(port).or_insert_with(|| UpstreamLease {
            address,
            gateway: Some(gateway),
            obtained: Time(now),
            internet: false,
            reached_internet: None,
            server_hardware_address: server.clone(),
        });
        set_internet(lease, internet, now);
        if server.is_some() {
            lease.server_hardware_address = server;
        }
        let upstream = Upstream { port, lease: Some(lease.clone()), listened: true };
        self.report(upstream)
    }

    /// A DHCP server answers on `vlan` behind `port` (#319), its offers from `server`, as the HAL
    /// hears it on a VLAN it listens on: someone else's network that runs that VLAN. Every observing
    /// core hears every such server now. Gives them.
    pub fn vlan_server(&self, port: u32, vlan: u16, server: String) -> VlanServers {
        let mut inner = self.lock();
        inner.vlan_servers.retain(|s| (s.port, s.vlan) != (port, vlan));
        inner.vlan_servers.push(VlanServer { port, vlan, hardware_address: server });
        inner.vlan_servers.sort_by_key(|s| (s.port, s.vlan));
        let servers = VlanServers { servers: inner.vlan_servers.clone() };
        let _ = self.live.send(Observation::vlan_servers(servers.clone()));
        servers
    }

    /// The cable on `port` was pulled: whatever was upstream there is gone, on its VLANs too.
    pub fn unplug(&self, port: u32) -> Upstream {
        let mut inner = self.lock();
        inner.upstreams.remove(&port);
        if inner.vlan_servers.iter().any(|s| s.port == port) {
            inner.vlan_servers.retain(|s| s.port != port);
            let _ = self.live.send(Observation::vlan_servers(VlanServers { servers: inner.vlan_servers.clone() }));
        }
        self.report(Upstream { port, lease: None, listened: true })
    }

    /// The phone `name` is plugged into the box like this from now on, or pulled out (`None`), and carries
    /// `traffic`, received first, in bits per second. Every observing core hears it. Gives every phone
    /// plugged in now.
    pub fn phone(&self, name: &str, how: Option<PluggedIn>, traffic: [u64; 2]) -> MobileConnections {
        let mut inner = self.lock();
        let number = inner.phones.plug(name, how);
        inner.carried.entry(number).or_default().go_on_at(traffic);
        self.phones_changed(&mut inner);
        inner.phones.connections()
    }

    /// Tells every observing core what changed of the phones, as the core has the box use them now.
    fn phones_changed(&self, inner: &mut Inner) {
        let now = inner.now();
        let changed = inner.phones.settle(inner.areas.networks.as_ref(), now);
        let _ = self.live.send(Observation::mobile(inner.phones.connections()));
        for upstream in changed {
            self.report(upstream);
        }
    }

    /// The internet beyond the upstream on `port` came up or went down. `None`: the port has no
    /// upstream, so there is no internet to come or go.
    pub fn internet(&self, port: u32, up: bool) -> Option<Upstream> {
        let mut inner = self.lock();
        let now = inner.now();
        let lease = inner.upstreams.get_mut(&port)?;
        set_internet(lease, up, now);
        let upstream = Upstream { port, lease: Some(lease.clone()), listened: true };
        Some(self.report(upstream))
    }

    /// Every hardware address the HAL has heard since the box booted, as a core that connects asks
    /// it before it hands any area.
    pub fn heard(&self) -> Heard {
        told(&self.lock().heard)
    }

    /// What a core that starts observing now hears first, and the live feed after it.
    pub fn observe(&self) -> (Vec<Observation>, broadcast::Receiver<Observation>) {
        let inner = self.lock();
        // The plugins' host has a thread of its own, so what it tells meanwhile is heard twice, not missed.
        let live = self.live.subscribe();
        let plugins = self.plugins().map(|plugins| Observation::plugins(plugins.host.states()));
        let leases = inner.leases.iter().cloned().map(Observation::lease);
        // A GS108T at its fallback address never appeared in the LAN neighbour table.
        let relayed = inner.factory.get(GS108T_FALLBACK_ADDRESS);
        let online = inner.online.iter().filter_map(|(address, at)| {
            if relayed.is_some_and(|there| there.iter().any(|(a, _)| a.hardware_address == *address)) {
                return None;
            }
            Some(Observation::presence(presence_of(&inner, address, at.clone())))
        });
        // The simulated box has listened on every port from the start: it has no links, and its
        // listening takes no time.
        let ports = 1..=inner.ports;
        let upstreams = ports.clone().map(|port| {
            Observation::upstream(Upstream { port, lease: inner.upstreams.get(&port).cloned(), listened: true })
        });
        let phones = inner.phones.upstreams().into_iter().map(Observation::upstream);
        let phones = [Observation::mobile(inner.phones.connections())].into_iter().chain(phones);
        // It has listened from the start too, and says what it heard, nobody included.
        let heard = Observation::heard(told(&inner.heard));
        let speeds = ports.map(|port| Observation::port_speed(speed_of(&inner, port)));
        let lldp = Observation::lldp(LldpNeighbours { neighbours: inner.lldp.clone() });
        let dropped = Observation::dropped_vlans(DroppedVlans { dropped: inner.dropped.clone() });
        let held = Observation::held(HeldAddresses { addresses: inner.held.clone() });
        let on_vlans = Observation::vlan_servers(VlanServers { servers: inner.vlan_servers.clone() });
        let announced = inner.announced.values().cloned().map(Observation::announced);
        let first = leases
            .chain(online)
            .chain(announced)
            .chain(upstreams)
            .chain(phones)
            .chain([heard])
            .chain(speeds)
            .chain([lldp, dropped, held, on_vlans]);
        (first.chain(plugins).collect(), live)
    }

    /// A switch the box can't reach is on box port `port` (#207): its management `hardware_address`
    /// has no address on the LAN, and the HAL hears it on the port, by its LLDP when it speaks it
    /// (`lldp`, named `name`), and by its frames tagged with `vlan` when given, which the port doesn't
    /// carry. Every observing core hears each. Gives its LLDP and its dropped frames, as reported.
    pub fn unreachable_switch(
        &self,
        hardware_address: &str,
        port: u32,
        lldp: bool,
        name: Option<String>,
        vlan: Option<u16>,
    ) -> (Option<LldpNeighbour>, Option<DroppedVlan>) {
        let mut inner = self.lock();
        self.plug(&mut inner, hardware_address, Some(port), None);
        // A real switch sends its LLDP from its port's own hardware address, its chassis ID being its
        // management's (a GS1900: the last octet 10 higher on its port 10), so the simulator does too.
        let neighbour = lldp.then(|| LldpNeighbour {
            port,
            hardware_address: port_address(hardware_address),
            chassis_id: hardware_address.into(),
            port_id: "10".into(),
            system_name: name,
            system_description: None,
            management_address: None,
            capabilities: None,
            med_endpoint: false,
        });
        inner.lldp.retain(|n| n.chassis_id != hardware_address);
        inner.lldp.extend(neighbour.clone());
        inner.lldp.sort_by(|a, b| (a.port, &a.hardware_address).cmp(&(b.port, &b.hardware_address)));
        let _ = self.live.send(Observation::lldp(LldpNeighbours { neighbours: inner.lldp.clone() }));
        let dropped = vlan.map(|vlan| DroppedVlan { port, vlan, hardware_address: hardware_address.into() });
        inner.dropped.retain(|d| d.hardware_address != hardware_address);
        inner.dropped.extend(dropped.clone());
        inner.dropped.sort_by_key(|d| (d.port, d.vlan));
        let _ = self.live.send(Observation::dropped_vlans(DroppedVlans { dropped: inner.dropped.clone() }));
        self.settle(&mut inner);
        (neighbour, dropped)
    }

    /// Port `port` runs at `speed_mbps` (`None`: it has no link), and it and the far end both
    /// advertise the speeds up to `can_mbps`, which the NIC tells (`None`: it tells none, as a virtual
    /// NIC). The core hears it at once.
    pub fn set_speed(&self, port: u32, speed_mbps: Option<u32>, can_mbps: Option<u32>) -> PortSpeed {
        let mut inner = self.lock();
        let speed = advertising(port, speed_mbps, can_mbps);
        inner.speeds.insert(port, speed.clone());
        let _ = self.live.send(Observation::port_speed(speed.clone()));
        speed
    }

    /// Port `port` receives `in_bps` and sends `out_bps` bits per second from now on (#344): its byte
    /// counters rise by as much, from where they are, as the core reads them ([`World::port_counters`]).
    pub fn set_port_traffic(&self, port: u32, in_bps: u64, out_bps: u64) {
        let mut inner = self.lock();
        inner.carried.entry(port).or_default().go_on_at([in_bps, out_bps]);
    }

    /// Every port's byte counters now, lowest port first, then each phone's that shares its internet: from 0, rising as `port-traffic` set.
    pub fn port_counters(&self) -> Vec<PortCounters> {
        let inner = self.lock();
        (1..=inner.ports)
            .chain(inner.phones.numbers())
            .map(|port| {
                let [received_bytes, sent_bytes] = inner.carried.get(&port).map_or([0, 0], Carried::now);
                PortCounters { port, received_bytes, sent_bytes }
            })
            .collect()
    }

    /// The device at `hardware_address` receives `received_bps` from the internet and sends `sent_bps`
    /// to it from now on (#386): its byte counters rise by as much, in the access group the core has it
    /// in, as the core reads them ([`World::device_counters`]). In no group, it counts nothing until
    /// the core places it in one.
    pub fn set_device_traffic(&self, hardware_address: String, received_bps: u64, sent_bps: u64) {
        let mut inner = self.lock();
        inner.device_traffic.insert(hardware_address, [received_bps, sent_bps]);
        count_in_groups(&mut inner);
    }

    /// The device at `hardware_address` receives `received_bps` from `server` on the internet, by its
    /// name, and sends `sent_bps` to it from now on (#390), on top of what
    /// [`World::set_device_traffic`] has it carry.
    pub fn set_site_traffic(&self, hardware_address: String, server: String, received_bps: u64, sent_bps: u64) {
        let mut inner = self.lock();
        let (carried, _) = inner.site_traffic.entry((hardware_address, server)).or_default();
        carried.go_on_at([received_bps, sent_bps]);
        count_in_groups(&mut inner);
    }

    /// What each device in a group whose sites are counted carried to and from each server since this
    /// was last asked. `None` until the core handed the reachability area.
    pub fn server_counters(&self) -> Option<Vec<ServerCounters>> {
        let mut inner = self.lock();
        inner.areas.reachability.as_ref()?;
        let counted = with_sites_counted(&inner);
        let mut servers = Vec::new();
        for ((device, server), (carried, told)) in &mut inner.site_traffic {
            let now = carried.now();
            let [received_bytes, sent_bytes] = [now[0] - told[0], now[1] - told[1]];
            *told = now;
            if let Some(group) = counted.get(device).filter(|_| received_bytes > 0 || sent_bytes > 0) {
                let (hardware_address, group, server) = (device.clone(), group.clone(), server.clone());
                servers.push(ServerCounters { hardware_address, group, server, sent_bytes, received_bytes });
            }
        }
        Some(servers)
    }

    /// Each device's byte counters now, by hardware address, then by access group: one that moved is
    /// there for each group it was in, but for groups the core no longer lists. `None` until the core
    /// handed the reachability area.
    pub fn device_counters(&self) -> Option<Vec<DeviceCounters>> {
        let inner = self.lock();
        let groups = &inner.areas.reachability.as_ref()?.groups;
        let counted = inner.device_carried.iter().filter(|((_, group), _)| groups.iter().any(|g| &g.id == group));
        let counters = counted.map(|((hardware_address, group), carried)| {
            let [received_bytes, sent_bytes] = carried.now();
            let (hardware_address, group) = (hardware_address.clone(), group.clone());
            DeviceCounters { hardware_address, group, sent_bytes, received_bytes }
        });
        Some(counters.filter(|c| c.received_bytes > 0 || c.sent_bytes > 0).collect())
    }

    // ---- the clock ----

    /// The simulated clock now. The box runs on UTC.
    pub fn clock(&self) -> ClockReading {
        self.lock().reading()
    }

    /// The clock jumps to `now` and runs on from there. The core hears it at once, as from a box
    /// whose clock NTP set.
    pub fn set_clock(&self, now: Timestamp) -> ClockReading {
        let mut inner = self.lock();
        inner.offset = now.duration_since(Timestamp::now());
        let reading = inner.reading();
        let _ = self.live.send(Observation::clock(reading.clone()));
        // A held address whose lease ended is gone.
        self.hold(&mut inner);
        self.rearm.notify_one();
        reading
    }

    /// The box booted `since_boot` ago, and its clock since boot runs on from there; the core hears
    /// it at once, with a clock reading. A real box's never jumps: this is how a test makes the time
    /// since boot pass, or turns it back as if the box had just started.
    pub fn set_since_boot(&self, since_boot: SignedDuration) -> ClockReading {
        let mut inner = self.lock();
        if since_boot < inner.reading().since_boot() {
            start_counters_over(&mut inner);
            inner.boot = another_boot();
        }
        inner.since_boot = (since_boot, Instant::now());
        let reading = inner.reading();
        let _ = self.live.send(Observation::clock(reading.clone()));
        reading
    }

    /// The core's alarm: the simulator wakes it once the clock reaches it.
    pub fn handed_alarm(&self, desired: Alarm) {
        self.lock().areas.alarm = Some(desired);
        self.rearm.notify_one();
    }

    /// Wakes the core whenever the clock reaches the alarm it set, with a clock reading, and then
    /// holds no alarm until the core sets another. A clock set past the alarm wakes it at once. It
    /// runs for as long as the simulator does.
    pub async fn run_alarm(&self) {
        loop {
            let wait = {
                let mut inner = self.lock();
                let alarm = inner.areas.alarm.as_ref().and_then(|a| a.wake_at);
                match alarm {
                    Some(at) if at.0 <= inner.now() => {
                        let reading = inner.reading();
                        println!("the alarm went off: {}", serde_json::to_string(&reading).unwrap_or_default());
                        inner.areas.alarm = Some(Alarm { wake_at: None });
                        let _ = self.live.send(Observation::clock(reading));
                        continue;
                    }
                    Some(at) => Some(at.0.duration_since(inner.now()).unsigned_abs()),
                    None => None,
                }
            };
            match wait {
                Some(wait) => {
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = self.rearm.notified() => {}
                    }
                }
                None => self.rearm.notified().await,
            }
        }
    }

    pub fn handed_networks(&self, desired: Networks) {
        let mut inner = self.lock();
        inner.areas.networks = Some(desired);
        // One the internet goes over now, or that is to be checked, is.
        self.phones_changed(&mut inner);
    }

    /// The core handed the name filters: how many names each refuses, and the rest of them.
    pub fn handed_name_filters(&self, desired: NameFilters) -> HandedNameFilters {
        let handed = HandedNameFilters::from(&desired);
        let mut inner = self.lock();
        inner.areas.name_filters = Some(handed.clone());
        inner.name_filters = desired;
        handed
    }

    /// What the box's resolver answers the device `hardware_address` for `name`, by the group it is in as
    /// the reachability area the core last handed has it. `None` for one that has no address yet.
    pub fn answered(&self, hardware_address: &str, name: &str) -> Option<NameAnswer> {
        let inner = self.lock();
        inner.leases.iter().find(|lease| lease.hardware_address == hardware_address)?;
        let Some(reachability) = &inner.areas.reachability else { return Some(NameAnswer::AsEver) };
        let has = |group: &&AccessGroup| group.devices.iter().any(|device| device == hardware_address);
        let group = reachability.groups.iter().find(has).map_or(&reachability.default_group, |group| &group.id);
        Some(inner.name_filters.answer(group, name))
    }

    pub fn handed_reachability(&self, desired: Reachability) {
        let mut inner = self.lock();
        let counted = with_sites_counted(&inner);
        inner.areas.reachability = Some(desired);
        // What a device carried before its group's sites were counted is never told.
        let counts = with_sites_counted(&inner);
        let new =
            inner.site_traffic.iter_mut().filter(|((d, _), _)| counts.contains_key(d) && !counted.contains_key(d));
        new.for_each(|(_, (carried, told))| *told = carried.now());
        count_in_groups(&mut inner);
    }

    pub fn handed_rate_limits(&self, desired: RateLimits) {
        self.lock().areas.rate_limits = Some(desired);
    }

    pub fn handed_dhcp(&self, desired: Dhcp) {
        let mut inner = self.lock();
        inner.areas.dhcp = Some(desired);
        self.hold(&mut inner);
    }

    /// The addresses the box holds in another DHCP server's range (#318), as the DHCP area the core
    /// last handed lists them, by the simulated clock now; every observing core hears a change.
    fn hold(&self, inner: &mut Inner) {
        let now = inner.now();
        let dhcp = inner.areas.dhcp.clone().unwrap_or_default();
        let mut held: Vec<HeldAddress> =
            inner.held.iter().filter(|h| h.until.0 > now && dhcp.ports.contains(&h.port)).cloned().collect();
        for port in &dhcp.hold_addresses {
            let Some(lease) = inner.upstreams.get(port) else { continue };
            let Ok(address) = lease.address.parse::<Ipv4Addr>() else { continue };
            if !address.is_private() {
                continue;
            }
            held.retain(|h| h.port != *port);
            let until = Time(now.checked_add(HELD_LEASE).unwrap_or(Timestamp::MAX));
            held.push(HeldAddress { port: *port, address: lease.address.clone(), prefix: 24, until });
        }
        held.sort_by_key(|h| h.port);
        if held != inner.held {
            inner.held = held;
            let _ = self.live.send(Observation::held(HeldAddresses { addresses: inner.held.clone() }));
        }
    }

    /// The core asked the box to drop the link of `port` for a moment. Refused unless the DHCP area
    /// the core last handed serves it. A simulated device keeps its lease: it is only recorded.
    pub fn bounce_port(&self, port: u32) -> Result<(), String> {
        let mut inner = self.lock();
        let served = inner.areas.dhcp.as_ref().is_some_and(|dhcp| dhcp.ports.contains(&port));
        if !served {
            return Err(format!("port {port} isn't served, so its link isn't dropped"));
        }
        inner.bounced.push(port);
        Ok(())
    }

    /// Every port the core had the box drop the link of, in order, since the simulator started.
    pub fn bounced(&self) -> Vec<u32> {
        self.lock().bounced.clone()
    }

    /// The device with `hardware_address` joined the box's own Wi-Fi (`join`), from wherever it was:
    /// the HAL hears it on the box's radio from now, and every observing core hears that. Refused on
    /// a box with no radio of its own.
    pub fn join_wifi(&self, hardware_address: &str) -> Result<(), NoRadio> {
        let mut inner = self.lock();
        if !inner.radio.serves() {
            return Err(NoRadio);
        }
        inner.behind.remove(hardware_address);
        self.hear_at(&mut inner, hardware_address, None);
        self.settle(&mut inner);
        Ok(())
    }

    /// The core asked the box to take `hardware_address` off its own Wi-Fi. Refused on a box with no
    /// radio of its own, and for a device that isn't on its Wi-Fi now. A simulated device keeps its
    /// lease: it is only recorded.
    pub fn drop_from_wifi(&self, hardware_address: String) -> Result<(), String> {
        let mut inner = self.lock();
        if !inner.radio.serves() {
            return Err("this box has no radio of its own".into());
        }
        let hardware_address = hardware_address.to_ascii_lowercase();
        let there = inner.heard.iter().any(|h| h.hardware_address == hardware_address && h.port.is_none());
        if !there {
            return Err(format!("{hardware_address} isn't on the box's Wi-Fi"));
        }
        inner.dropped_from_wifi.push(hardware_address);
        Ok(())
    }

    /// Every device the core had the box take off its own Wi-Fi, in order, since the simulator
    /// started.
    pub fn dropped_from_wifi(&self) -> Vec<String> {
        self.lock().dropped_from_wifi.clone()
    }

    /// The core asked the box to send a RADIUS Disconnect for `hardware_address` to `client`. Refused
    /// unless `client` is one of the RADIUS area's clients the core last handed. Nothing answers it:
    /// it is only recorded.
    pub fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), String> {
        let mut inner = self.lock();
        let known = inner.areas.radius.as_ref().is_some_and(|radius| radius.clients.contains(&client));
        if !known {
            return Err(format!("{client} isn't a client of the RADIUS area, so it gets no Disconnect"));
        }
        inner.disconnected.push(Disconnected { client, hardware_address: hardware_address.to_ascii_lowercase() });
        Ok(())
    }

    /// The core probed the factory address `address`: every device there ([`AtFactory`]), as the HAL
    /// heard each, kept as the latest probe of it.
    pub fn probe_factory(&self, address: String) -> Vec<FactoryAnswer> {
        let mut inner = self.lock();
        // Each on the box's port it is heard on now, where nothing said which.
        let answers: Vec<FactoryAnswer> = inner
            .factory
            .get(&address)
            .into_iter()
            .flatten()
            .map(|(answer, _)| FactoryAnswer {
                port: answer.port.or_else(|| box_port_of(&inner, &answer.hardware_address)),
                ..answer.clone()
            })
            .collect();
        inner.probed.insert(address, answers.iter().map(|a| a.hardware_address.clone()).collect());
        answers
    }

    /// The core asked for a relay to `address:port` at `hardware_address`: that device's own listener
    /// for `port`, on the loopback. Refused unless the device answered the latest probe of `address`,
    /// and when it doesn't listen on `port`.
    pub fn relay(&self, hardware_address: &str, address: &str, port: u16) -> Result<Relay, String> {
        let hardware_address = hardware_address.to_ascii_lowercase();
        let inner = self.lock();
        if !inner.probed.get(address).is_some_and(|probed| probed.contains(&hardware_address)) {
            return Err(format!("{hardware_address} didn't answer for {address} in the latest probe of it"));
        }
        let device =
            inner.factory.get(address).into_iter().flatten().find(|(a, _)| a.hardware_address == hardware_address);
        match device.and_then(|(_, listeners)| listeners.get(&port)) {
            Some(listener) => Ok(Relay { socket: None, address: Some(listener.to_string()) }),
            None => Err(format!("{hardware_address} at {address} listens on no port {port}")),
        }
    }

    /// Every RADIUS Disconnect the core had the box send, in order, since the simulator started.
    pub fn disconnected(&self) -> Vec<Disconnected> {
        self.lock().disconnected.clone()
    }

    pub fn handed_internet_off(&self, desired: InternetOff) {
        self.lock().areas.internet_off = Some(desired);
    }

    pub fn handed_radius(&self, desired: Radius) {
        self.lock().areas.radius = Some(desired);
    }

    /// The core handed the box's own radio its Wi-Fi: the household's, by its name and with the
    /// country it follows, or the setup Wi-Fi (no name), whether the screen shows it, and whether the radio serves it.
    pub fn handed_wifi(&self, name: Option<String>, country: Option<String>, on_screen: bool, on_router: bool) {
        self.lock().areas.wifi = Some(HandedWifi { name, country, on_screen, on_router });
    }

    // ---- the box itself: its ports and its radio ----

    /// The box's Ethernet ports, by the numbers printed on it: 1 to however many it has.
    pub fn ports(&self) -> std::ops::RangeInclusive<u32> {
        1..=self.lock().ports
    }

    /// Gives the box `ports` Ethernet ports, numbered from 1 (`run --ports`): one at least.
    pub fn set_ports(&self, ports: u32) {
        self.lock().ports = ports.max(1);
    }

    /// The box's own radio, as its handshake tells of it.
    pub fn radio(&self) -> Radio {
        self.lock().radio
    }

    /// Gives the box a radio of its own (`run --radio`), or none.
    pub fn set_radio(&self, radio: Radio) {
        self.lock().radio = radio;
    }

    // ---- the install stick, the box's disks, and installing ----

    /// Whether the box runs live, from the install stick, as its handshake says.
    pub fn live(&self) -> bool {
        self.lock().live
    }

    /// Says the box runs live from its stick (`run --live`), or not.
    pub fn set_live(&self, live: bool) {
        self.lock().live = live;
    }

    /// A disk is put in the box (`disk`): an NVMe disk, in the next slot on the board. It gives the
    /// disk as the HAL lists it.
    pub fn add_disk(&self, model: String, size_bytes: u64, serial: Option<String>) -> Disk {
        let mut inner = self.lock();
        let n = inner.disks.len();
        let disk = Disk {
            id: format!("nvme{n}n1"),
            model,
            size_bytes,
            serial: serial.unwrap_or_else(|| format!("SIM{:04}", n + 1)),
            transport: Transport::Nvme,
            bus_position: format!("pci-0000:{:02x}:00.0-nvme-1", n + 1),
            device_path: format!("/dev/nvme{n}n1"),
            removable: false,
            upgradeable: false,
            has_partitions: false,
            boot: false,
        };
        inner.disks.push(disk.clone());
        disk
    }

    /// The disks the HAL lists while the box runs live: the stick it runs from, then each disk put in
    /// the box. None once it is installed.
    pub fn disks(&self) -> Vec<Disk> {
        let inner = self.lock();
        if !inner.live {
            return vec![];
        }
        std::iter::once(stick()).chain(inner.disks.iter().cloned()).collect()
    }

    /// An install onto `disk` started: refused unless the box runs live and the disk can take it.
    /// From then on `stick out` restarts the box from that disk.
    pub fn install(&self, disk: &str) -> Result<(), String> {
        if !self.live() {
            return Err("not_live: the box doesn't run live".into());
        }
        if !self.disks().iter().any(|d| d.id == disk && d.can_take_an_install()) {
            return Err(format!("no_such_disk: no disk {disk} can take an install"));
        }
        self.lock().installing = Some(disk.to_owned());
        Ok(())
    }

    /// The stick is pulled (`stick out`), once an install made a disk ready: the box restarts from that
    /// disk, installed. `None` when no install is waiting for it.
    pub fn stick_out(&self) -> Option<String> {
        let disk = {
            let mut inner = self.lock();
            let disk = inner.installing.take()?;
            inner.live = false;
            inner.installed_on = Some(disk.clone());
            disk
        };
        self.power(Power::Reboot(0));
        Some(disk)
    }

    /// The disk the last install was made onto, once the box restarted from it.
    pub fn installed_on(&self) -> Option<String> {
        self.lock().installed_on.clone()
    }

    // ---- speed tests ----

    /// A speed test of `target`, `internet` or a hardware address, `measures` this from now on, or fails.
    pub fn set_speed_test(&self, target: &str, measures: Result<Measures, String>) {
        self.lock().speed_tests.insert(target.into(), measures);
    }

    /// What a speed test of the internet measures, or why it fails.
    pub fn internet_speed(&self) -> Result<Measures, String> {
        let told = self.lock().speed_tests.get("internet").cloned();
        told.unwrap_or(Ok(Measures { download_bps: 250_000_000, upload_bps: 100_000_000, delay_us: 9_000 }))
    }

    /// What a speed test of the OpenWrt at `address` measures, or why it fails: nothing else serves one.
    pub fn node_speed(&self, address: &str) -> Result<Measures, String> {
        let inner = self.lock();
        let node = inner.openwrt.iter().find(|o| o.address.to_string() == address);
        let node = node.ok_or("no_answer: nothing serves a test there")?;
        let told = inner.speed_tests.get(&node.hardware_address).cloned();
        told.unwrap_or(Ok(Measures { download_bps: 940_000_000, upload_bps: 940_000_000, delay_us: 0 }))
    }

    // ---- upgrades: the box's two slots and the upgrade files on its sticks ----

    /// The box runs `version` (`run --firmware`), kept, with nothing in its other slot.
    pub fn set_firmware(&self, version: &str) {
        self.lock().slots = Slots::running(version);
    }

    /// The box's firmware, as its HAL tells it: upgradeable unless it runs live.
    pub fn firmware(&self) -> Firmware {
        let inner = self.lock();
        inner.slots.firmware(inner.live)
    }

    /// A stick holding one upgrade file is plugged in (`upgrade-stick in`).
    pub fn plug_upgrade(&self, version: &str, name: Option<String>, refused: Option<FileRefusal>) -> Firmware {
        self.lock().slots.plug(version, name, refused);
        self.firmware()
    }

    /// Every stick holding upgrade files is pulled (`upgrade-stick out`).
    pub fn unplug_upgrades(&self) -> Firmware {
        self.lock().slots.unplug();
        self.firmware()
    }

    /// Releases of Wrenway are published in `folder` from now on, none at first.
    pub fn publishes_releases(&self, folder: &std::path::Path) -> std::io::Result<()> {
        let _ = self.releases.set(Releases::in_folder(folder)?);
        Ok(())
    }

    /// The releases of Wrenway it publishes; `None` before it has a folder for them.
    pub fn releases(&self) -> Option<&Releases> {
        self.releases.get()
    }

    /// What the makers of switches and access points publish is in `folder` from now on, nothing at first.
    pub fn publishes_device_firmware(&self, folder: &std::path::Path) -> std::io::Result<()> {
        let _ = self.makers.set(Makers::in_folder(folder)?);
        Ok(())
    }

    /// The lists of names are in `folder` from now on, each of a few made-up ones at first.
    pub fn publishes_name_lists(&self, folder: &std::path::Path) -> std::io::Result<()> {
        let lists = NameLists::in_folder(folder)?;
        lists.family_filter(0)?;
        let _ = self.name_lists.set(lists);
        Ok(())
    }

    /// The lists of names; `None` before it has a folder for them.
    pub fn name_lists(&self) -> Option<&NameLists> {
        self.name_lists.get()
    }

    /// What the makers publish; `None` before it has a folder for it.
    pub fn makers(&self) -> Option<&Makers> {
        self.makers.get()
    }

    /// How the next upgrades of the OpenWrt switch or the Zyxel NWA `item` go: `false` when the
    /// simulator runs no such one.
    pub fn upgrade_goes(&self, item: &str, goes: UpgradeGoes) -> bool {
        use wrenway_fakes::{openwrt, zyxel_nwa};
        let inner = self.lock();
        if let Some(openwrt) = inner.openwrt.iter().find(|o| o.hardware_address.eq_ignore_ascii_case(item)) {
            use openwrt::Fault::{BrokenByUpgrade, KeepsOldFirmware, RefusesImage};
            for fault in [BrokenByUpgrade, KeepsOldFirmware, RefusesImage] {
                openwrt.switch.heal(fault);
            }
            match goes {
                UpgradeGoes::Well => {}
                UpgradeGoes::Refused => openwrt.switch.fail_at(RefusesImage),
                UpgradeGoes::Back => openwrt.switch.fail_at(KeepsOldFirmware),
                UpgradeGoes::Broken => openwrt.switch.fail_at(BrokenByUpgrade),
            }
            return true;
        }
        let Some(nwa) = inner.zyxel_nwa.iter().find(|u| u.hardware_address.eq_ignore_ascii_case(item)) else {
            return false;
        };
        nwa.unit.heal();
        match goes {
            UpgradeGoes::Well => {}
            UpgradeGoes::Refused => nwa.unit.fail_at(zyxel_nwa::Fault::RefusesImage),
            UpgradeGoes::Back => nwa.unit.fail_at(zyxel_nwa::Fault::KeepsOldFirmware),
            UpgradeGoes::Broken => nwa.unit.fail_at(zyxel_nwa::Fault::BrokenByUpgrade),
        }
        true
    }

    /// An upgrade starts, from a stick's `file` or from one the core fetched, by its path: refused as a
    /// HAL refuses it, otherwise the version it writes.
    pub fn start_upgrade(&self, file: &str) -> Result<String, String> {
        let path = std::path::Path::new(file);
        let fetched = match self.releases() {
            Some(releases) if path.is_absolute() => {
                Some(releases.version_of(path).map_err(|why| format!("refused: {why}"))?)
            }
            _ => None,
        };
        let mut inner = self.lock();
        let live = inner.live;
        inner.slots.start_upgrade(file, fetched, live)
    }

    /// The upgrade being written is cancelled; refused while none is.
    pub fn cancel_upgrade(&self) -> Result<(), String> {
        self.lock().slots.cancel()
    }

    /// Whether an upgrade is being written: not once cancelled.
    pub fn writing_upgrade(&self) -> bool {
        self.lock().slots.writing()
    }

    /// The upgrade running is written whole: the box restarts into it, on trial.
    pub fn upgrade_written(&self) {
        self.lock().slots.written();
        self.power(Power::Reboot(0));
    }

    /// The owner goes back: the box restarts, into the previous version or, on trial, falling back.
    pub fn go_back(&self) -> Result<(), String> {
        self.lock().slots.go_back()?;
        self.power(Power::Reboot(0));
        Ok(())
    }

    /// The trial ends (`trial passed`, `trial failed`): passed, the version is kept; failed, the box
    /// restarts, back on the other slot's version. Refused while no trial runs.
    pub fn end_trial(&self, passed: bool) -> Result<Firmware, String> {
        let restarts = self.lock().slots.end_trial(passed)?;
        if restarts {
            self.power(Power::Reboot(0));
        }
        Ok(self.firmware())
    }

    // ---- the box's power ----

    /// The OS's part of a factory reset: the box's DHCP server forgets every lease it handed out, so
    /// a core that connects later hears none, and every plugin is erased. The devices stay on the
    /// network.
    pub fn factory_reset(&self) {
        self.lock().leases.clear();
        if let Some(plugins) = self.plugins() {
            plugins.host.is_erased();
        }
    }

    /// The core asked the box to restart (`Power::Reboot`) or to turn off (`Power::Off`): the
    /// simulator does it once its answer has gone out (`main.rs`).
    pub fn power(&self, power: Power) {
        let power = match power {
            Power::Reboot(_) => {
                let mut inner = self.lock();
                inner.reboots += 1;
                Power::Reboot(inner.reboots)
            }
            other => other,
        };
        self.power.send_replace(power);
    }

    /// What the core asks of the box's power, as it asks it.
    pub fn power_asked(&self) -> watch::Receiver<Power> {
        self.power.subscribe()
    }

    /// The box has started again: a fresh HAL, which has been handed nothing and holds no alarm. The
    /// world around it (the devices and their leases, the upstreams, the clock, what answers SNMP)
    /// is as it was.
    /// It booted just now, and its HAL hears again every device, switch and access point on the
    /// network, since they go on talking. It runs the version an upgrade wrote or going back asked
    /// for, on trial; or, restarted on trial, falls back.
    pub fn booted(&self) {
        let mut inner = self.lock();
        inner.areas = Areas::default();
        if let Some(plugins) = self.plugins() {
            plugins.host.boots();
        }
        // Into a version on trial, or back from one (`docs/design/upgrades.md`).
        inner.slots.boot();
        inner.since_boot = (SignedDuration::ZERO, Instant::now());
        inner.boot = another_boot();
        start_counters_over(&mut inner);
        let was = std::mem::take(&mut inner.heard);
        inner.heard = inner
            .online
            .keys()
            .map(|address| {
                let port = was.iter().find(|h| h.hardware_address == *address).map_or(Some(HEARD_ON), |h| h.port);
                HeardAddress { hardware_address: address.clone(), port }
            })
            .collect();
        // A switch it can't reach goes on talking on its port too (#207).
        let unreachable: Vec<HeardAddress> = (inner.lldp.iter().map(|n| (&n.hardware_address, n.port)))
            .chain(inner.dropped.iter().map(|d| (&d.hardware_address, d.port)))
            .map(|(address, port)| HeardAddress::on_port(address.clone(), port))
            .collect();
        for address in unreachable {
            if !inner.heard.iter().any(|h| h.hardware_address == address.hardware_address) {
                inner.heard.push(address);
            }
        }
        rehear(&mut inner);
        self.rearm.notify_one();
    }

    /// How many times the box restarted since the simulator started.
    pub fn reboots(&self) -> u32 {
        self.lock().reboots
    }

    pub fn areas(&self) -> Areas {
        self.lock().areas.clone()
    }

    /// The hardware simulator found drift in `area`, as a real HAL does when it reads an area back and
    /// the OS no longer matches, and repaired it or not: the cores observing now hear it, stamped
    /// with the simulated clock. Nothing in the world changes, and a core that observes later
    /// doesn't hear it.
    pub fn drift(&self, area: String, detail: String, repaired: bool) -> Drift {
        let inner = self.lock();
        let drift = Drift { area, detail, seen: Time(inner.now()), repaired };
        let _ = self.live.send(Observation::drift(drift.clone()));
        drift
    }

    /// The switch or access point at `client` asked the box's RADIUS server for `hardware_address`, on
    /// its `port`, and was answered: every observing core hears it. Refused, with `client`, unless it is
    /// one of the RADIUS area's clients the core last handed, as the box answers no one else.
    pub fn radius_request(
        &self,
        client: String,
        hardware_address: String,
        port: Option<u32>,
    ) -> Result<RadiusRequest, String> {
        let inner = self.lock();
        if !inner.areas.radius.as_ref().is_some_and(|radius| radius.clients.contains(&client)) {
            return Err(client);
        }
        let hardware_address = hardware_address.to_ascii_lowercase();
        let request = RadiusRequest { client, hardware_address, port, port_id: None, seen: Time(inner.now()) };
        let _ = self.live.send(Observation::radius(request.clone()));
        Ok(request)
    }

    /// The HAL heard `hardware_address` on `box_port`, or where it was heard before when that isn't
    /// given, or on [`HEARD_ON`] when it is new ([`World::hear_at`]). Called under the lock, as
    /// [`World::report`] is.
    fn hear(&self, inner: &mut Inner, hardware_address: &str, box_port: Option<u32>) {
        let known = inner.heard.iter().any(|h| h.hardware_address == hardware_address);
        match box_port {
            Some(port) => self.hear_at(inner, hardware_address, Some(port)),
            None if known => {}
            None => self.hear_at(inner, hardware_address, Some(HEARD_ON)),
        }
    }

    /// The HAL heard `hardware_address` at `place`, a port of the box, or none: the box's own Wi-Fi.
    /// Every observing core hears what it heard, when it is new or somewhere else (it moved). Called
    /// under the lock, as [`World::report`] is.
    fn hear_at(&self, inner: &mut Inner, hardware_address: &str, place: Option<u32>) {
        match inner.heard.iter_mut().find(|h| h.hardware_address == hardware_address) {
            Some(heard) if heard.port == place => return,
            Some(heard) => heard.port = place,
            None => inner.heard.push(HeardAddress { hardware_address: hardware_address.to_string(), port: place }),
        }
        let _ = self.live.send(Observation::heard(told(&inner.heard)));
    }

    /// Plugs `hardware_address` in behind a switch or an access point (`on`), or into `box_port`, or
    /// leaves it where it was: either way the HAL hears it on the box's port it is behind. Called under
    /// the lock; [`World::settle`] follows.
    fn plug(&self, inner: &mut Inner, hardware_address: &str, box_port: Option<u32>, on: Option<Behind>) {
        match (on, box_port) {
            (Some(on), _) => {
                inner.behind.insert(hardware_address.to_string(), on);
                let place = box_port_of(inner, hardware_address);
                self.hear_at(inner, hardware_address, place);
            }
            (None, Some(port)) => {
                inner.behind.remove(hardware_address);
                self.hear(inner, hardware_address, Some(port));
            }
            (None, None) => self.hear(inner, hardware_address, None),
        }
    }

    /// `hardware_address` is on the network, heard at `at`: every observing core hears it once it
    /// came, and again when it is heard at another address, as a HAL reports it. Called under the
    /// lock.
    fn heard_at(&self, inner: &mut Inner, hardware_address: String, at: String) {
        let at = Some(at);
        if inner.online.insert(hardware_address.clone(), at.clone()) != Some(at.clone()) {
            let _ = self.live.send(Observation::presence(presence_of(inner, &hardware_address, at)));
        }
    }

    /// After anything was plugged in, moved or left: everything behind a switch or an access point
    /// is heard on the box's port that one is behind (every observing core hears it when that
    /// changed), and every switch's and access point's agent answers for its wiring as it is now.
    /// Called under the lock.
    fn settle(&self, inner: &mut Inner) {
        if rehear(inner) {
            let _ = self.live.send(Observation::heard(told(&inner.heard)));
        }
        for answer in &inner.snmp {
            if let Some(SimulatedSwitch::Netgear(switch, _)) = &answer.switch {
                switch.wire(&ports_of(inner, &answer.answering));
            } else {
                answer.agent.replace(&agent_of(inner, &answer.answering));
            }
        }
        // An adopted OpenWrt reads who is behind which port from its forwarding table (#214).
        for openwrt in &inner.openwrt {
            openwrt.switch.forwards(forwarding_of(inner, &openwrt.hardware_address));
            openwrt.switch.on_its_wifi(phones_of(inner, &openwrt.hardware_address));
        }
    }

    /// Sends what a port sees upstream to every observing core. Called under the lock, so that a
    /// core that starts observing sees each report exactly once.
    fn report(&self, upstream: Upstream) -> Upstream {
        let _ = self.live.send(Observation::upstream(upstream.clone()));
        upstream
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Inner {
    /// The simulated clock. The simulator stands in for the HAL, so it is the one part that reads
    /// the OS's clock, moved by however much someone set it.
    fn now(&self) -> Timestamp {
        Timestamp::now().checked_add(self.offset).unwrap_or(Timestamp::MAX)
    }

    fn reading(&self) -> ClockReading {
        let (since_boot, at) = self.since_boot;
        let since_boot = since_boot.checked_add(SignedDuration::try_from(at.elapsed()).unwrap_or_default());
        ClockReading::new(self.now(), since_boot.unwrap_or(SignedDuration::MAX)).in_boot(&self.boot)
    }
}

/// `hardware_address` online, heard at `at`, on the VLAN its management was moved onto, or on the LAN
/// untagged.
fn presence_of(inner: &Inner, hardware_address: &str, at: Option<String>) -> Presence {
    Presence::online(hardware_address, at).on_vlan(inner.management.get(hardware_address).copied())
}

/// The internet comes through `lease`, or stops. The first time it comes through is kept for as
/// long as the lease lasts.
/// The 100th address of the subnet the box serves this device from now, as the core last handed the
/// networks and DHCP areas: its group's subnet when the DHCP area lists it in a group the networks
/// area names; when it lists it in no group, a newcomer, the subnet of the group the area names for
/// newcomers (Untrusted's from Activate on, #206); the LAN subnet otherwise. `None` while no
/// networks were handed.
fn served_subnet(areas: &Areas, hardware_address: &str) -> Option<Ipv4Addr> {
    let networks = areas.networks.as_ref()?;
    let group =
        areas.dhcp.iter().flat_map(|dhcp| &dhcp.groups).find(|g| g.devices.iter().any(|d| d == hardware_address));
    let id = match group {
        Some(group) => Some(&group.id),
        None => areas.dhcp.as_ref().and_then(|dhcp| dhcp.newcomers.as_ref()),
    };
    let named = id.and_then(|id| networks.groups.iter().find(|n| &n.id == id));
    let (address, prefix) = named.map_or((&networks.lan_address, networks.lan_prefix), |n| (&n.address, n.prefix));
    let address = address.parse::<Ipv4Addr>().ok()?;
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
    Some(Ipv4Addr::from((u32::from(address) & mask) + 100))
}

/// The address the core last had the DHCP server keep for this device, if any (#496).
fn reserved_address(areas: &Areas, hardware_address: &str) -> Option<Ipv4Addr> {
    let reserved =
        areas.dhcp.as_ref()?.reserved.iter().find(|r| r.hardware_address.as_deref() == Some(hardware_address))?;
    reserved.ip_address.parse().ok()
}

fn set_internet(lease: &mut UpstreamLease, up: bool, now: Timestamp) {
    lease.internet = up;
    if up && lease.reached_internet.is_none() {
        lease.reached_internet = Some(Time(now));
    }
}

/// The install stick the simulated box runs from while it is live, as the HAL lists it.
fn stick() -> Disk {
    Disk {
        id: "sda".into(),
        model: "Example USB Stick".into(),
        size_bytes: 1_000_000_000,
        serial: "SIMSTICK".into(),
        transport: Transport::Usb,
        bus_position: "pci-0000:00:14.0-usb-0:1:1.0-scsi-0:0:0:0".into(),
        device_path: "/dev/sda".into(),
        removable: true,
        upgradeable: false,
        has_partitions: true,
        boot: true,
    }
}

/// A port running at `speed_mbps` (`None`: no link) whose NIC and the far end both advertise every
/// speed up to `can_mbps` (`None`: it tells none). With no link it hears nothing from a far end.
fn advertising(port: u32, speed_mbps: Option<u32>, can_mbps: Option<u32>) -> PortSpeed {
    let up_to = |most: u32| SPEEDS.into_iter().filter(|s| *s <= most).collect::<Vec<_>>();
    let advertised_mbps = can_mbps.map(|can| up_to(can.max(speed_mbps.unwrap_or(0)))).unwrap_or_default();
    let partner_mbps = match speed_mbps {
        Some(_) => can_mbps.map(up_to).unwrap_or_default(),
        None => Vec::new(),
    };
    PortSpeed { port, speed_mbps, advertised_mbps, partner_mbps }
}

/// What one of the box's ports, or a device, carries: its byte counters at `since`, and the bits per
/// second each rises by from then; received first, then sent.
#[derive(Debug, Clone, Copy)]
struct Carried {
    since: Instant,
    at: [u64; 2],
    bps: [u64; 2],
}

impl Default for Carried {
    fn default() -> Self {
        Carried { since: Instant::now(), at: [0, 0], bps: [0, 0] }
    }
}

impl Carried {
    /// From now on the counters rise by `bps`, from where they are.
    fn go_on_at(&mut self, bps: [u64; 2]) {
        *self = Carried { since: Instant::now(), at: self.now(), bps };
    }

    fn now(&self) -> [u64; 2] {
        let nanos = self.since.elapsed().as_nanos();
        let grown = |at: u64, bps: u64| at + u64::try_from(u128::from(bps) * nanos / 8_000_000_000).unwrap_or(0);
        [grown(self.at[0], self.bps[0]), grown(self.at[1], self.bps[1])]
    }
}

/// Every device's traffic counts in the group the core has it in now, and no longer in one it left.
fn count_in_groups(inner: &mut Inner) {
    let groups = inner.areas.reachability.iter().flat_map(|r| &r.groups);
    let mut placed: BTreeMap<(String, String), [u64; 2]> = groups
        .flat_map(|g| g.devices.iter().map(|device| (device.to_ascii_lowercase(), g.id.clone())))
        .filter_map(|at| carries(inner, &at.0).map(|bps| (at.clone(), bps)))
        .collect();
    for (at, carried) in &mut inner.device_carried {
        carried.go_on_at(placed.remove(at).unwrap_or_default());
    }
    inner.device_carried.extend(placed.into_iter().map(|(at, bps)| (at, Carried { bps, ..Carried::default() })));
}

/// The devices whose sites the core has counted, each with its access group.
fn with_sites_counted(inner: &Inner) -> BTreeMap<String, String> {
    let groups = inner.areas.reachability.iter().flat_map(|r| &r.groups).filter(|g| g.sites);
    groups.flat_map(|g| g.devices.iter().map(|d| (d.to_ascii_lowercase(), g.id.clone()))).collect()
}

/// What `device` receives from and sends to the internet, in bits per second: what `device-traffic` set,
/// and to each server `site-traffic` did. `None` for one nobody set any for.
fn carries(inner: &Inner, device: &str) -> Option<[u64; 2]> {
    let sites = inner.site_traffic.iter().filter(|((of, _), _)| of == device).map(|(_, (carried, _))| carried.bps);
    inner.device_traffic.get(device).copied().into_iter().chain(sites).reduce(|a, b| [a[0] + b[0], a[1] + b[1]])
}

/// A name for a boot that no other has: when the simulated box started, by the OS's clock.
fn another_boot() -> String {
    Timestamp::now().as_nanosecond().to_string()
}

/// The box started: its byte counters count from 0 again, and the traffic goes on, a device's once
/// the core has placed it.
fn start_counters_over(inner: &mut Inner) {
    for carried in inner.carried.values_mut() {
        *carried = Carried { bps: carried.bps, ..Carried::default() };
    }
    inner.device_carried.clear();
    count_in_groups(inner);
}

/// What `port` runs at, as `speed` last set it: with no link until it has.
fn speed_of(inner: &Inner, port: u32) -> PortSpeed {
    inner.speeds.get(&port).cloned().unwrap_or(PortSpeed { port, ..PortSpeed::default() })
}

/// Why something can't be plugged in where it was asked to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlugError {
    /// The simulator runs no switch or access point with that hardware address.
    NoSuchItem,
    /// The switch has no such port, or none was given; an access point takes things on its Wi-Fi
    /// only, with no port.
    NoSuchPort,
    /// It would be behind itself.
    BehindItself,
}

/// A hardware address written `02:00:00:00:00:21`, as its six bytes.
fn bytes(hardware_address: &str) -> Option<[u8; 6]> {
    let bytes: Vec<u8> = hardware_address.split(':').filter_map(|b| u8::from_str_radix(b, 16).ok()).collect();
    bytes.try_into().ok()
}

/// The box's port `hardware_address` is heard on: its own, or for something behind a switch or an
/// access point, the port the first of them is on. None on the box's own Wi-Fi.
fn box_port_of(inner: &Inner, hardware_address: &str) -> Option<u32> {
    let mut at = hardware_address;
    // A chain no longer than everything behind anything: a loop can't hold it.
    for _ in 0..=inner.behind.len() {
        match inner.behind.get(at) {
            Some((item, _)) => at = item,
            None => break,
        }
    }
    inner.heard.iter().find(|h| h.hardware_address == at).map_or(Some(HEARD_ON), |h| h.port)
}

/// Everything behind a switch or an access point heard on the box's port it is behind; whether any
/// of it moved.
fn rehear(inner: &mut Inner) -> bool {
    let mut moved = false;
    let behind: Vec<String> = inner.behind.keys().cloned().collect();
    for address in behind {
        let port = box_port_of(inner, &address);
        match inner.heard.iter_mut().find(|h| h.hardware_address == address) {
            Some(heard) if heard.port == port => {}
            Some(heard) => {
                heard.port = port;
                moved = true;
            }
            None => {
                inner.heard.push(HeardAddress { hardware_address: address, port });
                moved = true;
            }
        }
    }
    moved
}

/// What `item`'s forwarding table holds: everything online behind each of its ports.
fn forwarding_of(inner: &Inner, item: &str) -> BTreeMap<String, u32> {
    let mut table = BTreeMap::new();
    for (address, (on, port)) in &inner.behind {
        let Some(port) = port.filter(|_| on == item) else { continue };
        for behind in std::iter::once(address.clone()).chain(under(inner, address)) {
            if inner.online.contains_key(&behind) {
                table.insert(behind, port);
            }
        }
    }
    table
}

/// Who is online on the Wi-Fi of the OpenWrt access point `item`, and what each hears (`hears`): each on
/// the radio it hears best, or on 5 GHz where it wasn't said, and it answers nothing then.
fn phones_of(inner: &Inner, item: &str) -> BTreeMap<String, wrenway_fakes::openwrt::Phone> {
    let on_wifi = inner
        .behind
        .iter()
        .filter(|(address, (on, port))| on == item && port.is_none() && inner.online.contains_key(*address));
    on_wifi
        .map(|(address, _)| {
            let hears = inner.hears.get(address);
            let best = [true, false]
                .into_iter()
                .filter_map(|five| Some((*hears?.get(&(item.to_string(), five))?, five)))
                .max_by_key(|(signal, _)| *signal);
            let signal_dbm = best.map(|(signal, _)| signal).or(inner.signals.get(address).copied());
            let bssid = |(on, five): &(String, bool)| wrenway_fakes::openwrt::bssid(on, *five);
            let phone = wrenway_fakes::openwrt::Phone {
                radio: usize::from(best.is_none_or(|(_, five)| five)),
                signal_dbm: signal_dbm.unwrap_or(SIGNAL_DBM),
                hears: hears.map(|hears| hears.iter().map(|(radio, dbm)| (bssid(radio), *dbm)).collect()),
            };
            (address.clone(), phone)
        })
        .collect()
}

/// Everything behind `item`, however far.
fn under(inner: &Inner, item: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut next = vec![item.to_string()];
    while let Some(at) = next.pop() {
        for (address, (on, _)) in &inner.behind {
            if *on == at && found.insert(address.clone()) {
                next.push(address.clone());
            }
        }
    }
    found
}

/// What `answering` says of itself.
fn kind_of(answering: &Answering) -> wrenway_snmp::Kind {
    wrenway_snmp::Kind::named(&answering.kind).unwrap_or(wrenway_snmp::Kind::Printer)
}

/// The agent `answering` answers with now: a printer's, of itself only; a switch's or an access
/// point's, of its wiring too ([`ports_of`]).
fn agent_of(inner: &Inner, answering: &Answering) -> wrenway_snmp::Agent {
    let (kind, address) = (kind_of(answering), bytes(&answering.hardware_address).unwrap_or_default());
    match kind {
        wrenway_snmp::Kind::Printer => {
            wrenway_snmp::Agent::answering_as(kind, address, &answering.name, &answering.model)
        }
        _ => wrenway_snmp::Agent::wired(kind, address, &answering.name, &answering.model, &ports_of(inner, answering)),
    }
}

/// The ports of a switch or an access point the simulator runs, as its agent tells of them: its
/// Ethernet ports, and an access point's radio after them.
///
/// - Its **uplink** runs at 1 Gbit/s (or what `speed --on` set), and learned the box's own address
///   and everyone online that isn't behind it; its LLDP neighbour is the switch or access point it is
///   plugged into, when both speak LLDP.
/// - Each **other port** runs at 1 Gbit/s while something is plugged in there (or what `speed --on`
///   set), and learned everyone online plugged in there and behind them; its LLDP neighbour is the
///   first switch or access point plugged in there, when both speak LLDP.
/// - An access point's **radio** learned everyone online on its Wi-Fi, and behind them, and lists
///   everyone online on its Wi-Fi as its Wi-Fi clients, each with its signal (`lease --signal`), as
///   RouterOS does: an access point on its Wi-Fi too (`snmp access-point --on` with no port), an
///   extender (#174).
/// - An **extender** reaches the network over its radio, so that is its uplink instead: it learned
///   the box's own address and everyone online elsewhere there too, with no LLDP neighbour, and its
///   Ethernet port has nothing plugged in.
/// - Once `vlan` set any port of a switch, it tells **each port's VLAN settings** over Q-BRIDGE-MIB:
///   what `vlan` set, or as switches come (the LAN untagged, nothing else).
fn ports_of(inner: &Inner, answering: &Answering) -> Vec<wrenway_snmp::Port> {
    let me = answering.hardware_address.as_str();
    let mine = under(inner, me);
    let online = |address: &&String| inner.online.contains_key(*address);
    let address = |a: &String| bytes(a);
    let answering_at = |address: &str| inner.snmp.iter().map(|a| &a.answering).find(|a| a.hardware_address == address);
    let lldp = |other: &Answering| answering.lldp && other.lldp;
    let neighbour = |other: &Answering, port: Option<u32>| {
        Some(wrenway_snmp::Neighbour {
            chassis: bytes(&other.hardware_address)?,
            port: port?,
            name: other.name.clone(),
        })
    };
    let plugged = |port: Option<u32>| -> Vec<&String> {
        inner.behind.iter().filter(|(_, (on, at))| on == me && *at == port).map(|(address, _)| address).collect()
    };
    let behind_them = |them: &[&String]| -> Vec<[u8; 6]> {
        let mut all: BTreeSet<String> = them.iter().map(|a| (*a).clone()).collect();
        for one in them {
            all.extend(under(inner, one));
        }
        all.iter().filter(online).filter_map(address).collect()
    };
    // What a port runs at, and what it and the far end advertise, which it tells over MAU-MIB.
    let running = |port: u32, on: bool| match inner.item_speeds.get(&(me.to_string(), port)) {
        Some(set) => wrenway_snmp::Port {
            speed_mbps: set.speed_mbps,
            advertised_mbps: set.advertised_mbps.clone(),
            partner_mbps: set.partner_mbps.clone(),
            ..wrenway_snmp::Port::default()
        },
        None => wrenway_snmp::Port { speed_mbps: on.then_some(1000), ..wrenway_snmp::Port::default() },
    };
    // What each port is set to carry, where the switch tells its VLAN settings.
    let vlans = |port: u32| inner.item_vlans.get(me).map(|set| set.get(&port).cloned().unwrap_or_default());
    // An access point on another's Wi-Fi reaches the network over its radio, not its uplink port.
    let extender = answering.kind == "access_point" && inner.behind.get(me).is_some_and(|(_, at)| at.is_none());
    let away = || {
        let elsewhere = inner.online.keys().filter(|a| a.as_str() != me && !mine.contains(*a));
        std::iter::once(THE_BOX.to_string()).chain(elsewhere.cloned()).filter_map(|a| bytes(&a)).collect::<Vec<_>>()
    };
    let uplink = answering.uplink.unwrap_or(1);
    let mut ports: Vec<wrenway_snmp::Port> = (1..=answering.ports.unwrap_or(1))
        .map(|port| {
            if port == uplink && !extender {
                let parent = inner.behind.get(me).and_then(|(on, at)| Some((answering_at(on)?, *at)));
                return wrenway_snmp::Port {
                    learned: away(),
                    neighbour: parent.filter(|(p, _)| lldp(p)).and_then(|(p, at)| neighbour(p, at)),
                    vlans: vlans(port),
                    ..running(port, true)
                };
            }
            // A port `speed --on` took the link of (disabled by hand) carries nothing: it learns
            // nobody, and hears no LLDP neighbour.
            let down = inner.item_speeds.get(&(me.to_string(), port)).is_some_and(|set| set.speed_mbps.is_none());
            let here: Vec<&String> = if down { Vec::new() } else { plugged(Some(port)) };
            let child = here.iter().filter_map(|a| answering_at(a)).find(|a| lldp(a));
            wrenway_snmp::Port {
                learned: behind_them(&here),
                neighbour: child.and_then(|c| neighbour(c, c.uplink)),
                vlans: vlans(port),
                ..running(port, !here.is_empty())
            }
        })
        .collect();
    if answering.kind == "access_point" {
        let on_wifi = plugged(None);
        ports.push(wrenway_snmp::Port {
            speed_mbps: None,
            wifi: true,
            learned: [behind_them(&on_wifi), if extender { away() } else { Vec::new() }].concat(),
            neighbour: None,
            stations: on_wifi
                .iter()
                .filter(|a| inner.online.contains_key(**a))
                .filter_map(|a| Some((bytes(a)?, inner.signals.get(a.as_str()).copied().unwrap_or(SIGNAL_DBM))))
                .collect(),
            ..wrenway_snmp::Port::default()
        });
    }
    ports
}

/// The hardware address a switch whose management is `management` sends its LLDP from on its port
/// 10: the last octet 10 higher, as a GS1900's (#207).
fn port_address(management: &str) -> String {
    let (head, last) = management.rsplit_once(':').unwrap_or(("", management));
    let last = u8::from_str_radix(last, 16).unwrap_or(0).wrapping_add(10);
    format!("{head}:{last:02x}")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wrenway_core::readings::{self, ItemReading, Learned, Neighbour, PortVlans, ReadPort, Station};

    use super::*;

    const HALL: &str = "02:00:00:00:00:21";
    const DESK: &str = "02:00:00:00:00:22";
    const ATTIC: &str = "02:00:00:00:00:23";
    const TABLET: &str = "02:00:00:00:00:01";
    const LAPTOP: &str = "02:00:00:00:00:02";
    const PHONE: &str = "02:00:00:00:00:05";

    /// A world whose agents answer on a port of their own of the computer's loopback.
    fn world() -> World {
        let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        World::new(([127, 0, 0, 1], 8443).into(), port)
    }

    fn switch(hardware_address: &str, name: &str, ports: u32, uplink: u32, on: Option<Behind>) -> Answering {
        Answering {
            hardware_address: hardware_address.into(),
            name: name.into(),
            model: "Example GS".into(),
            on_port: on.as_ref().and_then(|(_, port)| *port),
            on: on.map(|(item, _)| item),
            ports: Some(ports),
            uplink: Some(uplink),
            lldp: true,
            ..Answering::default()
        }
    }

    /// What the switch at `address` tells of its wiring, read as the core reads it.
    async fn read(world: &World, address: Ipv4Addr) -> ItemReading {
        let client = wrenway_snmp::Client::connect(
            (address, world.snmp_port).into(),
            wrenway_snmp::PUBLIC,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        readings::read(&client).await.unwrap()
    }

    fn learned(reading: &ItemReading) -> Vec<(String, u32)> {
        let mut learned: Vec<(String, u32)> = reading
            .learned
            .iter()
            .map(|Learned { hardware_address, port }| (hardware_address.clone(), *port))
            .collect();
        learned.sort();
        learned
    }

    fn heard_on(world: &World, address: &str) -> Option<u32> {
        world.lock().heard.iter().find(|h| h.hardware_address == address).and_then(|h| h.port)
    }

    #[test]
    fn a_device_that_joins_the_boxs_wifi_is_heard_there_until_plugged_in_and_only_one_there_is_dropped_from_it() {
        let world = world();
        assert_eq!(world.join_wifi(TABLET), Err(NoRadio), "the box has no radio yet");
        world.set_radio(Radio::OneNetwork);
        world.lease(TABLET.into(), None, Some(2), None);
        world.lease(LAPTOP.into(), None, Some(3), None);
        let place = |address: &str| world.lock().heard.iter().find(|h| h.hardware_address == address).map(|h| h.port);

        world.join_wifi(TABLET).unwrap();

        assert_eq!(place(TABLET), Some(None), "heard on no port: on the radio");
        world.lease(TABLET.into(), None, None, None);
        assert_eq!(place(TABLET), Some(None), "a renewal leaves it there");
        assert!(world.drop_from_wifi(LAPTOP.into()).is_err(), "the laptop is on a port");
        world.drop_from_wifi(TABLET.to_ascii_uppercase()).unwrap();
        assert_eq!(world.dropped_from_wifi(), [TABLET]);
        world.lease(TABLET.into(), None, Some(2), None);
        assert_eq!(place(TABLET), Some(Some(2)), "plugged in again");
        assert!(world.drop_from_wifi(TABLET.into()).is_err());
    }

    #[test]
    fn each_ports_byte_counters_rise_by_the_traffic_set_from_where_they_were() {
        let world = world();
        let counted = |port: u32| {
            let c = world.port_counters()[port as usize - 1];
            (c.received_bytes, c.sent_bytes)
        };
        assert_eq!(world.port_counters().len(), 4, "every port");
        assert_eq!(counted(2), (0, 0), "nothing set: nothing counted");

        // 8 Mbit/s in and 0.8 out: a megabyte and 100 kB a second.
        world.set_port_traffic(2, 8_000_000, 800_000);
        std::thread::sleep(Duration::from_millis(100));
        let (received, sent) = counted(2);
        assert!((100_000..200_000).contains(&received) && (10_000..20_000).contains(&sent), "{received} {sent}");

        world.set_port_traffic(2, 0, 0);
        std::thread::sleep(Duration::from_millis(20));
        assert!(counted(2).0 >= received, "stopped, it keeps what it counted");
        assert_eq!(counted(2), counted(2), "and counts no more");
        assert_eq!(counted(3), (0, 0));

        world.set_port_traffic(3, 80_000_000, 0);
        std::thread::sleep(Duration::from_millis(20));
        world.booted();
        assert_eq!(counted(2), (0, 0), "a restart starts them over");
        std::thread::sleep(Duration::from_millis(20));
        assert!(counted(3).0 > 0, "and the traffic goes on");
    }

    /// The core has each device in the group beside it, of the groups `home`, `iot` and
    /// `infrastructure`.
    fn placed(devices: &[(&str, &str)]) -> Reachability {
        let group = |id: &str| wrenway_hal::AccessGroup {
            id: id.into(),
            devices: devices.iter().filter(|(_, g)| *g == id).map(|(d, _)| (*d).into()).collect(),
            reaches: vec![],
            internet: true,
            management: false,
            captive: false,
            sites: false,
        };
        let groups = ["home", "iot", "infrastructure"].map(group).into();
        Reachability { groups, default_group: "iot".into(), ..Reachability::default() }
    }

    /// What a device counted in a group so far, received and sent, in whole megabytes: a test takes
    /// far less than one's time. `None` when it isn't told.
    fn counted(world: &World, device: &str, group: &str) -> Option<(u64, u64)> {
        let counters = world.device_counters().expect("the core handed the groups");
        let of = counters.iter().find(|c| c.hardware_address == device && c.group == group)?;
        Some((of.received_bytes / 1_000_000, of.sent_bytes / 1_000_000))
    }

    /// The devices' traffic goes on for 100 seconds.
    fn a_while(world: &World) {
        for carried in world.lock().device_carried.values_mut() {
            carried.at = [0, 1].map(|way| carried.at[way] + carried.bps[way] / 8 * 100);
        }
    }

    #[test]
    fn a_devices_byte_counters_rise_by_the_traffic_set_in_the_group_the_core_has_it_in() {
        let world = world();
        world.set_device_traffic(TABLET.into(), 80_000, 160_000);
        assert!(world.device_counters().is_none(), "no groups yet");
        world.handed_reachability(placed(&[(LAPTOP, "home"), (HALL, "infrastructure")]));
        world.set_device_traffic(HALL.into(), 80_000, 0);
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "iot"), None, "in no group: nothing, not in the default one either");
        assert_eq!(counted(&world, HALL, "infrastructure"), Some((1, 0)));

        world.handed_reachability(placed(&[(TABLET, "home"), (LAPTOP, "home")]));
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((1, 2)), "from when it was placed");
        assert_eq!(counted(&world, LAPTOP, "home"), None, "none set: not told");

        world.set_device_traffic(TABLET.into(), 0, 0);
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((1, 2)), "stopped, it keeps what it counted");
    }

    #[test]
    fn what_a_device_carries_with_a_server_is_told_once_and_only_while_its_groups_sites_are_counted() {
        let world = world();
        let counting = |counting: bool| {
            let mut placed = placed(&[(TABLET, "home"), (LAPTOP, "iot")]);
            placed.groups[0].sites = counting;
            world.handed_reachability(placed);
        };
        let on_for_a_while = || {
            for (carried, _) in world.lock().site_traffic.values_mut() {
                carried.at = [0, 1].map(|way| carried.at[way] + carried.bps[way] / 8 * 100);
            }
        };
        let told = || {
            let megabytes = |s: ServerCounters| (s.group, s.server, s.received_bytes / 1_000_000);
            world.server_counters().expect("the core handed the groups").into_iter().map(megabytes).collect::<Vec<_>>()
        };
        assert!(world.server_counters().is_none(), "no groups yet");
        world.set_site_traffic(TABLET.into(), "www.example.com".into(), 80_000, 0);
        world.set_site_traffic(LAPTOP.into(), "www.example.com".into(), 80_000, 0);
        counting(false);
        on_for_a_while();
        counting(true);
        on_for_a_while();

        assert_eq!(told(), [("home".into(), "www.example.com".into(), 1)], "only since its sites are counted");
        on_for_a_while();
        on_for_a_while();
        assert_eq!(told(), [("home".into(), "www.example.com".into(), 2)]);
        counting(false);
        on_for_a_while();
        assert_eq!(told(), []);

        world.set_device_traffic(LAPTOP.into(), 80_000, 0);
        a_while(&world);
        assert_eq!(counted(&world, LAPTOP, "iot"), Some((2, 0)), "a device's own counters have both");
    }

    #[test]
    fn a_device_that_moves_counts_on_in_its_new_group_and_keeps_what_it_counted_in_the_old() {
        let world = world();
        world.handed_reachability(placed(&[(TABLET, "home")]));
        world.set_device_traffic(TABLET.into(), 80_000, 160_000);
        a_while(&world);

        world.handed_reachability(placed(&[(TABLET, "iot")]));
        a_while(&world);
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((1, 2)), "what it counted there stays");
        assert_eq!(counted(&world, TABLET, "iot"), Some((2, 4)));

        let mut without_iot = placed(&[(TABLET, "home")]);
        without_iot.groups.retain(|g| g.id != "iot");
        world.handed_reachability(without_iot);
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((2, 4)), "back, it counts on from there");
        assert_eq!(counted(&world, TABLET, "iot"), None, "a group that is gone is left out");
    }

    #[test]
    fn a_restart_starts_the_devices_byte_counters_over_and_their_traffic_goes_on() {
        let world = world();
        world.set_since_boot(SignedDuration::from_hours(1));
        world.handed_reachability(placed(&[(TABLET, "home")]));
        world.set_device_traffic(TABLET.into(), 80_000, 160_000);
        a_while(&world);
        world.set_since_boot(SignedDuration::from_hours(2));
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((2, 4)), "time that passes starts nothing over");

        let before = world.clock().boot;
        world.booted();
        assert_ne!(world.clock().boot, before);
        assert!(world.device_counters().is_none(), "a fresh HAL has been handed no groups");
        world.handed_reachability(placed(&[(TABLET, "home")]));
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((1, 2)));

        world.set_since_boot(SignedDuration::from_hours(1));
        a_while(&world);
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((3, 6)));
        let before = world.clock().boot;
        world.set_since_boot(SignedDuration::ZERO);
        assert_ne!(world.clock().boot, before);
        a_while(&world);
        assert_eq!(counted(&world, TABLET, "home"), Some((1, 2)), "as if it had just started");
    }

    #[tokio::test]
    async fn a_device_online_at_an_address_another_server_handed_out_is_heard_there_until_it_asks_the_box() {
        let world = world();
        let mut live = world.live.subscribe();

        world.online_at(TABLET.into(), "192.168.1.50".parse().unwrap(), Some(3), None);

        let presence = Observation::presence(Presence::online(TABLET, Some("192.168.1.50".into())));
        let observed: Vec<Observation> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(observed.contains(&presence), "{observed:?}");
        assert!(!observed.iter().any(|o| o.lease.is_some()), "no lease from the box");
        assert_eq!(heard_on(&world, TABLET), Some(3));
        let leased = world.lease(TABLET.into(), None, None, None);
        assert_eq!(world.lock().online.get(TABLET), Some(&Some(leased.ip_address)), "heard at the box's address");
        world.online_at(LAPTOP.into(), "192.168.1.51".parse().unwrap(), None, None);
        assert!(world.leave(LAPTOP.into()).await.is_some(), "it leaves with no lease too");
    }

    #[test]
    fn a_devices_leases_carry_what_its_dhcp_client_sends_once_set_and_anothers_carry_nothing() {
        let world = world();
        let windows = DhcpClient { vendor_class: Some("MSFT 5.0".into()), parameter_request_list: vec![1, 3, 6] };
        assert_eq!(world.lease(TABLET.into(), None, None, None).client, None);

        world.set_dhcp_client(TABLET, windows.clone());

        assert_eq!(world.lease(TABLET.into(), None, None, None).client, Some(windows.clone()));
        assert_eq!(world.lease(TABLET.into(), None, None, None).client, Some(windows), "and every later one");
        assert_eq!(world.lease(LAPTOP.into(), None, None, None).client, None);
    }

    #[test]
    fn a_device_leased_in_its_subnet_gets_an_address_from_where_the_box_serves_it_now() {
        let world = world();
        assert!(world.lease_from(TABLET.into(), None, None, None, true).is_err(), "no networks handed yet");
        world.handed_networks(Networks {
            lan_address: "192.0.2.1".into(),
            lan_prefix: 24,
            groups: vec![wrenway_hal::GroupNetwork {
                id: "home".into(),
                address: "198.51.100.1".into(),
                prefix: 24,
                vlan: None,
            }],
            ..Networks::default()
        });
        let on_the_lan = world.lease_from(TABLET.into(), None, None, None, true).unwrap();
        assert_eq!(on_the_lan.ip_address, "192.0.2.100");
        world.handed_dhcp(Dhcp {
            ports: vec![1],
            groups: vec![wrenway_hal::DhcpGroup { id: "home".into(), devices: vec![TABLET.into()] }],
            ..Dhcp::default()
        });
        assert_eq!(world.lease(LAPTOP.into(), None, None, None).ip_address, "127.0.2.101", "the loopback still");
        let in_home = world.lease_from(TABLET.into(), None, None, None, true).unwrap();
        assert_eq!(in_home.ip_address, "198.51.100.100");
        assert_eq!(world.lease_from(LAPTOP.into(), None, None, None, true).unwrap().ip_address, "192.0.2.101");
        world.handed_dhcp(Dhcp {
            ports: vec![1],
            groups: vec![wrenway_hal::DhcpGroup { id: "home".into(), devices: vec![TABLET.into()] }],
            reserved: vec![wrenway_hal::DhcpReservation {
                hardware_address: Some(TABLET.into()),
                ip_address: "198.51.100.20".into(),
            }],
            ..Dhcp::default()
        });
        let reserved = world.lease_from(TABLET.into(), None, None, None, true).unwrap();
        assert_eq!(reserved.ip_address, "198.51.100.20", "the address reserved for it");
    }

    #[test]
    fn from_activate_on_a_newcomer_leased_in_its_subnet_gets_an_address_from_untrusteds() {
        let world = world();
        world.handed_networks(Networks {
            lan_address: "192.0.2.1".into(),
            lan_prefix: 24,
            groups: vec![wrenway_hal::GroupNetwork {
                id: "untrusted".into(),
                address: "198.51.100.1".into(),
                prefix: 24,
                vlan: None,
            }],
            ..Networks::default()
        });
        world.handed_dhcp(Dhcp {
            ports: vec![1],
            groups: vec![wrenway_hal::DhcpGroup { id: "recovery".into(), devices: vec![TABLET.into()] }],
            newcomers: Some("untrusted".into()),
            ..Dhcp::default()
        });

        let newcomer = world.lease_from(LAPTOP.into(), None, None, None, true).unwrap();
        let admitted = world.lease_from(TABLET.into(), None, None, None, true).unwrap();

        assert_eq!(newcomer.ip_address, "198.51.100.100", "listed in no group: a newcomer, served from Untrusted's");
        assert_eq!(admitted.ip_address, "192.0.2.101", "in a group with no subnet: the LAN subnet");
    }

    #[tokio::test]
    async fn a_device_is_online_at_its_lease_and_a_switch_at_the_address_it_answers_snmp_at() {
        let world = world();
        let hall_at = Ipv4Addr::new(127, 0, 6, 9);
        let (_, mut live) = world.observe();

        let lease = world.lease(TABLET.into(), None, None, None);
        world
            .answer_snmp(wrenway_snmp::Kind::Switch, hall_at, switch(HALL, "hall-switch", 4, 4, None), None)
            .await
            .unwrap();
        // A switch that asks for an address too is still heard where it answers SNMP.
        world.lease(HALL.into(), None, None, None);

        let mut presences = Vec::new();
        while let Ok(observation) = live.try_recv() {
            presences.extend(observation.presence);
        }
        assert_eq!(
            presences,
            [Presence::online(TABLET, Some(lease.ip_address)), Presence::online(HALL, Some(hall_at.to_string()))]
        );
        let (first, _) = world.observe();
        let told: Vec<Presence> = first.into_iter().filter_map(|o| o.presence).collect();
        assert_eq!(told, presences, "a core that connects later hears the same");
    }

    #[tokio::test]
    async fn a_switch_whose_management_moved_onto_a_vlan_is_heard_there_and_untagged_again_once_moved_back() {
        let world = world();
        let hall_at = Ipv4Addr::new(127, 0, 6, 10);
        world
            .answer_snmp(wrenway_snmp::Kind::Switch, hall_at, switch(HALL, "hall-switch", 4, 4, None), None)
            .await
            .unwrap();
        let (_, mut live) = world.observe();

        assert!(world.set_management(HALL, Some(99)));
        assert!(world.set_management(HALL, Some(99)), "told once");
        let (first, _) = world.observe();
        assert!(world.set_management(HALL, None));
        assert!(!world.set_management(TABLET, Some(99)), "no switch or access point");

        let mut presences = Vec::new();
        while let Ok(observation) = live.try_recv() {
            presences.extend(observation.presence);
        }
        let at = Presence::online(HALL, Some(hall_at.to_string()));
        assert_eq!(presences, [at.clone().on_vlan(Some(99)), at.clone()]);
        let told: Vec<Presence> = first.into_iter().filter_map(|o| o.presence).collect();
        assert_eq!(told, [at.on_vlan(Some(99))], "a core that connects meanwhile hears it on VLAN 99");
    }

    #[tokio::test]
    async fn a_switch_answers_for_what_is_plugged_into_it_as_the_core_reads_it() {
        // The hall switch on the box's port 3 by its port 4; the desk switch on its port 2, by its
        // port 1; the laptop on the hall switch's port 1; the tablet on the desk switch's port 2.
        let world = world();
        let hall_at = Ipv4Addr::new(127, 0, 6, 2);
        let desk_at = Ipv4Addr::new(127, 0, 6, 3);
        world
            .answer_snmp(wrenway_snmp::Kind::Switch, hall_at, switch(HALL, "hall-switch", 4, 4, None), Some(3))
            .await
            .unwrap();
        let desk = switch(DESK, "desk-switch", 2, 1, Some((HALL.into(), Some(2))));
        world.answer_snmp(wrenway_snmp::Kind::Switch, desk_at, desk, None).await.unwrap();
        world.lease(LAPTOP.into(), None, None, Some((HALL.into(), Some(1))));
        world.lease(TABLET.into(), None, None, Some((DESK.into(), Some(2))));
        // The laptop's cable runs at 100 Mbit/s, although both ends advertise 1 Gbit/s (MAU-MIB).
        world.set_item_speed(HALL, 1, Some(100), Some(1000)).unwrap();

        let hall = read(&world, hall_at).await;

        assert_eq!(
            hall.ports,
            vec![
                ReadPort { port: 1, speed_mbps: Some(100), both_can_mbps: Some(1000), wifi: false },
                ReadPort { port: 2, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
                ReadPort { port: 3, speed_mbps: None, both_can_mbps: None, wifi: false },
                ReadPort { port: 4, speed_mbps: Some(1000), both_can_mbps: None, wifi: false },
            ]
        );
        assert_eq!(
            hall.neighbours,
            vec![Neighbour {
                port: 2,
                chassis: Some(DESK.into()),
                far_port: Some(1),
                name: Some("desk-switch".into())
            }]
        );
        assert_eq!(
            learned(&hall),
            [(TABLET.into(), 2), (LAPTOP.into(), 1), (DESK.into(), 2), (THE_BOX.into(), 4)],
            "everyone behind each port, and the box on its uplink"
        );
        let desk = read(&world, desk_at).await;
        assert_eq!(
            desk.neighbours[0],
            Neighbour { port: 1, chassis: Some(HALL.into()), far_port: Some(2), name: Some("hall-switch".into()) }
        );
        assert_eq!(learned(&desk), [(TABLET.into(), 2), (LAPTOP.into(), 1), (HALL.into(), 1), (THE_BOX.into(), 1)]);
        for address in [HALL, DESK, LAPTOP, TABLET] {
            assert_eq!(heard_on(&world, address), Some(3), "the box hears {address} on the port the hall switch is on");
        }
    }

    #[tokio::test]
    async fn a_switch_tells_its_vlan_settings_once_a_port_is_set_as_the_core_reads_them() {
        let world = world();
        let hall_at = Ipv4Addr::new(127, 0, 6, 6);
        world
            .answer_snmp(wrenway_snmp::Kind::Switch, hall_at, switch(HALL, "hall-switch", 4, 4, None), Some(3))
            .await
            .unwrap();
        assert_eq!(read(&world, hall_at).await.vlans, None, "as it came, it doesn't tell them");

        let trunk = wrenway_snmp::Vlans { pvid: 1, tagged: vec![10, 20], untagged: vec![1] };
        world.set_item_vlans(HALL, 4, trunk).unwrap();

        let vlans = read(&world, hall_at).await.vlans.expect("it tells them now");
        let set = |pvid: u16, tagged: &[u16], untagged: &[u16]| PortVlans {
            pvid: Some(pvid),
            tagged: tagged.iter().copied().collect(),
            untagged: untagged.iter().copied().collect(),
        };
        assert_eq!(vlans[&4], set(1, &[10, 20], &[1]));
        assert_eq!(vlans[&1], set(1, &[], &[1]), "every other port as switches come");
        assert_eq!(vlans.len(), 4);
        assert_eq!(world.set_item_vlans(HALL, 5, wrenway_snmp::Vlans::default()), None, "it has four ports");
        assert_eq!(world.set_item_vlans(DESK, 1, wrenway_snmp::Vlans::default()), None, "no such switch");
    }

    #[tokio::test]
    async fn an_access_point_answers_for_its_wifi_and_a_switch_without_lldp_for_no_neighbours() {
        let world = world();
        let hall_at = Ipv4Addr::new(127, 0, 6, 4);
        let attic_at = Ipv4Addr::new(127, 0, 6, 5);
        let hall = Answering { lldp: false, ..switch(HALL, "hall-switch", 4, 4, None) };
        world.answer_snmp(wrenway_snmp::Kind::Switch, hall_at, hall, Some(2)).await.unwrap();
        let attic = Answering { on: Some(HALL.into()), on_port: Some(3), ..Answering::default() };
        let attic = Answering {
            name: "attic-ap".into(),
            hardware_address: ATTIC.into(),
            lldp: true,
            ports: Some(1),
            uplink: Some(1),
            ..attic
        };
        world.answer_snmp(wrenway_snmp::Kind::AccessPoint, attic_at, attic, None).await.unwrap();
        world.lease(PHONE.into(), None, None, Some((ATTIC.into(), None)));

        let attic = read(&world, attic_at).await;
        let hall = read(&world, hall_at).await;

        assert_eq!(attic.ports[1], ReadPort { port: 2, speed_mbps: None, both_can_mbps: None, wifi: true });
        assert!(learned(&attic).contains(&(PHONE.into(), 2)), "on its Wi-Fi");
        assert_eq!(attic.neighbours, vec![], "the hall switch speaks no LLDP");
        assert_eq!(hall.neighbours, vec![]);
        assert!(learned(&hall).contains(&(PHONE.into(), 3)));
        assert_eq!(heard_on(&world, PHONE), Some(2));

        // The phone leaves: no switch learns it any more.
        world.leave(PHONE.into()).await.unwrap();
        assert!(!learned(&read(&world, hall_at).await).iter().any(|(a, _)| a == PHONE));
    }

    #[tokio::test]
    async fn an_access_point_lists_its_wifi_clients_with_their_signal_as_the_core_reads_it() {
        // The attic access point on the box's port 2; the phone far off on its Wi-Fi, the tablet close
        // by at the signal every Wi-Fi client has until told, and the laptop on a cable elsewhere.
        let world = world();
        let attic_at = Ipv4Addr::new(127, 0, 6, 7);
        let attic = Answering {
            name: "attic-ap".into(),
            hardware_address: ATTIC.into(),
            lldp: true,
            ports: Some(1),
            uplink: Some(1),
            ..Answering::default()
        };
        world.answer_snmp(wrenway_snmp::Kind::AccessPoint, attic_at, attic, Some(2)).await.unwrap();
        world.set_signal(PHONE, -78);
        world.lease(PHONE.into(), None, None, Some((ATTIC.into(), None)));
        world.lease(TABLET.into(), None, None, Some((ATTIC.into(), None)));
        world.lease(LAPTOP.into(), None, Some(3), None);

        let stations = read(&world, attic_at).await.stations;

        let station = |address: &str, signal_dbm| Station { hardware_address: address.into(), signal_dbm };
        assert_eq!(stations, [station(TABLET, SIGNAL_DBM), station(PHONE, -78)]);

        // The phone comes closer, and the tablet leaves: it is no Wi-Fi client any more.
        world.set_signal(PHONE, -55);
        world.lease(PHONE.into(), None, None, None);
        world.leave(TABLET.into()).await.unwrap();
        assert_eq!(read(&world, attic_at).await.stations, [station(PHONE, -55)]);
    }

    #[tokio::test]
    async fn an_access_point_on_anothers_wifi_is_its_wifi_client_and_reaches_the_network_over_its_radio() {
        // The attic access point on the box's port 2, with the phone on its Wi-Fi; the landing
        // extender on the attic's Wi-Fi at -67 dBm, with the tablet on its own Wi-Fi; the laptop on the
        // box's port 3.
        const LANDING: &str = "02:00:00:00:00:24";
        let world = world();
        let (attic_at, landing_at) = (Ipv4Addr::new(127, 0, 6, 7), Ipv4Addr::new(127, 0, 6, 8));
        let access_point = |address: &str, on: Option<&str>| Answering {
            hardware_address: address.into(),
            on: on.map(Into::into),
            lldp: true,
            ports: Some(1),
            uplink: Some(1),
            ..Answering::default()
        };
        world.answer_snmp(wrenway_snmp::Kind::AccessPoint, attic_at, access_point(ATTIC, None), Some(2)).await.unwrap();
        world.set_signal(LANDING, -67);
        let landing = access_point(LANDING, Some(ATTIC));
        world.answer_snmp(wrenway_snmp::Kind::AccessPoint, landing_at, landing, None).await.unwrap();
        world.lease(PHONE.into(), None, None, Some((ATTIC.into(), None)));
        world.lease(TABLET.into(), None, None, Some((LANDING.into(), None)));
        world.lease(LAPTOP.into(), None, Some(3), None);

        let station = |address: &str, signal_dbm| Station { hardware_address: address.into(), signal_dbm };
        let attic = read(&world, attic_at).await;
        assert_eq!(attic.stations, [station(PHONE, SIGNAL_DBM), station(LANDING, -67)]);
        let on_radio =
            |r: &ItemReading| learned(r).into_iter().filter(|(_, p)| *p == 2).map(|(a, _)| a).collect::<Vec<_>>();
        assert_eq!(on_radio(&attic), [TABLET, PHONE, LANDING], "the extender and everyone behind it");
        assert_eq!(heard_on(&world, LANDING), Some(2), "heard on the box's port the attic is on");

        let landing = read(&world, landing_at).await;
        assert_eq!(landing.stations, [station(TABLET, SIGNAL_DBM)]);
        assert_eq!(landing.ports[0].speed_mbps, None, "no cable in its Ethernet port");
        assert!(landing.ports[1].wifi);
        assert_eq!(
            on_radio(&landing),
            [TABLET, LAPTOP, PHONE, ATTIC, THE_BOX],
            "its radio is its way up: everyone else is learned there, with its own Wi-Fi clients"
        );
        assert!(landing.neighbours.is_empty(), "no LLDP over Wi-Fi");
    }

    #[test]
    fn nothing_is_plugged_in_behind_itself_or_where_there_is_no_port() {
        let world = world();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let hall = switch(HALL, "hall-switch", 4, 4, None);
            world.answer_snmp(wrenway_snmp::Kind::Switch, Ipv4Addr::new(127, 0, 6, 6), hall, Some(2)).await.unwrap();
            let desk = switch(DESK, "desk-switch", 4, 4, Some((HALL.into(), Some(3))));
            world.answer_snmp(wrenway_snmp::Kind::Switch, Ipv4Addr::new(127, 0, 6, 7), desk, None).await.unwrap();
        });
        world.lease(TABLET.into(), None, None, Some((HALL.into(), Some(1))));

        assert_eq!(world.plug_check(LAPTOP, &(HALL.into(), Some(4))), Ok(()));
        assert_eq!(world.plug_check(LAPTOP, &(HALL.into(), Some(5))), Err(PlugError::NoSuchPort));
        assert_eq!(world.plug_check(LAPTOP, &(HALL.into(), None)), Err(PlugError::NoSuchPort), "a switch's port");
        assert_eq!(world.plug_check(LAPTOP, &(TABLET.into(), Some(1))), Err(PlugError::NoSuchItem));
        assert_eq!(world.plug_check(HALL, &(HALL.into(), Some(1))), Err(PlugError::BehindItself));
        assert_eq!(
            world.plug_check(HALL, &(DESK.into(), Some(1))),
            Err(PlugError::BehindItself),
            "behind what is behind it"
        );
        assert_eq!(
            world.plug_check(TABLET, &(HALL.into(), Some(2))),
            Ok(()),
            "moved to another port of the same switch"
        );
        assert_eq!(world.plug_check(TABLET, &(DESK.into(), Some(1))), Ok(()), "moved behind a switch further out");
    }

    #[test]
    fn nothing_is_at_a_factory_address_yet_so_a_probe_finds_none_and_a_relay_is_refused() {
        let world = world();

        assert_eq!(world.probe_factory("192.168.1.1".into()), vec![]);
        assert!(world.relay("02:00:00:00:00:31", "192.168.1.1", 443).is_err());
    }

    #[test]
    fn a_relay_to_a_device_at_a_factory_address_is_its_own_listener_once_a_probe_found_it() {
        let world = world();
        let answer = FactoryAnswer { hardware_address: "02:00:00:00:00:31".into(), port: Some(2) };
        let listener: SocketAddr = ([127, 0, 0, 1], 40001).into();
        world.lock().factory.insert("192.168.1.1".into(), vec![(answer.clone(), BTreeMap::from([(443, listener)]))]);

        let before = world.relay("02:00:00:00:00:31", "192.168.1.1", 443);
        let probed = world.probe_factory("192.168.1.1".into());

        assert!(before.is_err(), "not probed yet");
        assert_eq!(probed, vec![answer]);
        let relay = world.relay("02:00:00:00:00:31", "192.168.1.1", 443).unwrap();
        assert_eq!(relay, Relay { socket: None, address: Some("127.0.0.1:40001".into()) });
        assert!(world.relay("02:00:00:00:00:31", "192.168.1.1", 80).is_err(), "it listens on no port 80");
        assert!(world.relay("02:00:00:00:00:41", "192.168.1.1", 443).is_err(), "it didn't answer");
    }

    #[tokio::test]
    async fn an_openwrt_is_at_its_factory_address_on_its_port_until_its_management_moves_and_back_after_a_power_cycle()
    {
        const OPENWRT: &str = "02:00:00:00:00:31";
        let https = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let world = Arc::new(world().with_switch_web(https, 0));
        let (_, mut live) = world.observe();

        let (address, port) = world.answer_openwrt(OPENWRT, false, Some(2), None).await.unwrap();
        assert_eq!((address, port), (FIRST_OPENWRT_ADDRESS, Some(2)));
        let observed: Vec<Observation> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(observed.contains(&Observation::presence(Presence::online(OPENWRT, None))), "at no address");
        assert_eq!(heard_on(&world, OPENWRT), Some(2));
        let found = FactoryAnswer { hardware_address: OPENWRT.into(), port: Some(2) };
        assert_eq!(world.probe_factory(OPENWRT_FACTORY_ADDRESS.into()), vec![found]);
        let relay = world.relay(OPENWRT, OPENWRT_FACTORY_ADDRESS, https).unwrap();
        assert_eq!(relay.address, Some(format!("{address}:{https}")), "its own listener");
        assert!(tokio::net::TcpStream::connect((address, https)).await.is_ok(), "which serves");

        // Adopted: its management on VLAN 99, it asks for an address there.
        world.openwrt_moved(OPENWRT, Some(99));
        assert_eq!(world.probe_factory(OPENWRT_FACTORY_ADDRESS.into()), vec![], "it left its factory address");
        let observed: Vec<Observation> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(observed.iter().any(
            |o| *o == Observation::presence(Presence::online(OPENWRT, Some(address.to_string())).on_vlan(Some(99)))
        ));
        assert!(
            world.lock().leases.iter().any(|l| l.hardware_address == OPENWRT && l.ip_address == address.to_string())
        );

        // Nothing saved on it: a power cycle brings back its first boot, at its factory address.
        assert!(world.power_cycle(OPENWRT));
        assert_eq!(world.probe_factory(OPENWRT_FACTORY_ADDRESS.into()).len(), 1);
        let observed: Vec<Observation> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert_eq!(observed, [Observation::presence(Presence::online(OPENWRT, None))]);

        world.leave(OPENWRT.into()).await.unwrap();
        assert_eq!(world.probe_factory(OPENWRT_FACTORY_ADDRESS.into()), vec![], "unplugged");
        assert!(!world.power_cycle(OPENWRT));
    }

    #[test]
    fn a_dhcp_server_on_a_vlan_is_reported_until_its_port_is_unplugged_and_the_untagged_lease_stays() {
        let world = world();
        world.upstream(3, false, None, None);
        let (_, mut live) = world.observe();

        world.vlan_server(3, 20, "02:00:00:00:01:01".into());
        world.vlan_server(2, 99, "02:00:00:00:01:02".into());

        let server = |port, vlan, at: &str| VlanServer { port, vlan, hardware_address: at.into() };
        let both = [server(2, 99, "02:00:00:00:01:02"), server(3, 20, "02:00:00:00:01:01")];
        let (first, _) = world.observe();
        let told = first.into_iter().filter_map(|o| o.vlan_servers).next_back().unwrap();
        assert_eq!(told.servers, both, "a core that connects later hears them");
        assert!(world.lock().upstreams.contains_key(&3), "the lease on the LAN untagged stays");
        world.unplug(3);
        let heard: Vec<VlanServers> =
            std::iter::from_fn(|| live.try_recv().ok()).filter_map(|o| o.vlan_servers).collect();
        assert_eq!(heard.last().unwrap().servers, [both[0].clone()], "unplugged, port 3 has none");
    }

    fn held(world: &World) -> Vec<(u32, String)> {
        world.lock().held.iter().map(|h| (h.port, h.address.clone())).collect()
    }

    #[test]
    fn the_box_holds_another_dhcp_servers_private_lease_while_the_dhcp_area_lists_its_port_and_then_to_its_end() {
        let world = world();
        let upstream =
            world.upstream(3, false, Some("192.168.1.163".parse().unwrap()), Some("02:00:00:00:01:01".into()));
        assert_eq!(upstream.lease.unwrap().server_hardware_address.as_deref(), Some("02:00:00:00:01:01"));
        world.upstream(1, true, None, None);
        let dhcp = |hold: Vec<u32>| Dhcp { ports: vec![2, 3, 4], hold_addresses: hold, ..Dhcp::default() };

        world.handed_dhcp(dhcp(vec![1, 3]));
        assert_eq!(held(&world), [(3, "192.168.1.163".to_string())], "never the WAN's public lease");
        let until = world.lock().held[0].until;

        world.handed_dhcp(dhcp(vec![]));
        assert_eq!(held(&world), [(3, "192.168.1.163".to_string())], "silenced: kept until its lease ends");
        world.set_clock(until.0.checked_add(SignedDuration::from_secs(1)).unwrap());
        assert!(held(&world).is_empty(), "its lease ended");
    }
}
