//! The simulated world: what the simulator has reported and what the core has handed it. It only
//! knows what some test has needed so far.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, SocketAddr},
    sync::{Mutex, MutexGuard},
    time::Instant,
};

use crate::control::snmp::Answering;
use jiff::{SignedDuration, Timestamp};
use tokio::sync::{Notify, broadcast, watch};
use wrenway_hal::{
    Alarm, ClockReading, Dhcp, Disk, Drift, Heard, HeardAddress, InternetOff, Lease, Networks, Observation, PortSpeed,
    Presence, RateLimits, Reachability, Time, Transport, Upstream, UpstreamLease,
};

/// The simulated box's Ethernet ports, by the numbers printed on it: four, enough for a modem, an
/// old router and two more. The handshake names them, and a cable goes into one of these only.
pub const PORTS: std::ops::RangeInclusive<u32> = 1..=4;

/// The address the first device to ask gets; each next one gets the next address. They are on the
/// computer's loopback, so a connection can come from each of them (`crate::browsers`), and the
/// core tells devices apart by the source address, as on a real appliance.
const FIRST_DEVICE_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 2, 100);

/// The port a device, switch, access point or printer the simulator puts on the network is heard on
/// unless it is plugged into another (`--port`): as if all of them were behind one cable. Upstreams
/// have ports of their own.
pub const HEARD_ON: u32 = 1;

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
    /// Observations as they happen, to every core that is observing.
    live: broadcast::Sender<Observation>,
    /// Told whenever the alarm or the clock changes, so the alarm is set again (`run_alarm`).
    rearm: Notify,
    /// What the core asked of the box's power last: nothing yet, a restart, or off.
    power: watch::Sender<Power>,
}

#[derive(Debug)]
struct Inner {
    /// Every lease handed out so far. A core that connects hears them first.
    leases: Vec<Lease>,
    /// The hardware addresses of the devices on the network now. A core that connects hears them
    /// after the leases.
    online: BTreeSet<String>,
    /// The lease on each port with an upstream. A core that connects hears them first, with the
    /// times they were obtained and first reached the internet, so it picks the same WAN again.
    upstreams: BTreeMap<u32, UpstreamLease>,
    /// The simulated clock: the OS's clock, moved by this much since someone set it.
    offset: SignedDuration,
    /// The desired state the core last handed each area; `None` until it has.
    areas: Areas,
    /// The port of each device's browser that has one, by the device's hardware address: what
    /// `browse` opened for it.
    browsers: BTreeMap<String, u16>,
    /// What answers SNMP on the network, in the order it started to, each with the task that answers
    /// for it.
    snmp: Vec<(Answering, tokio::task::JoinHandle<()>)>,
    /// How many times the box restarted since the simulator started (`reboot`).
    reboots: u32,
    /// Every port the core had the box drop the link of (`bounce_port`), in order, since the simulator
    /// started.
    bounced: Vec<u32>,
    /// How long ago the box booted: this much when `booted` was, and it runs on from there.
    since_boot: (SignedDuration, Instant),
    /// Every hardware address the HAL heard since the box booted, in the order it first did, with the
    /// port it was last heard on. A core that connects hears them first.
    heard: Vec<HeardAddress>,
    /// What each port runs at, as `speed` set it: a port it never set has no link the NIC tells of.
    /// A core that connects hears every port's first.
    speeds: BTreeMap<u32, PortSpeed>,
    /// Whether the box runs live, from the install stick.
    live: bool,
    /// The disks put in the box (`disk`), in the order of their slots.
    disks: Vec<Disk>,
    /// The disk an install made ready, waiting for the stick to be pulled.
    installing: Option<String>,
    /// The disk the box was installed on, once it restarted from it.
    installed_on: Option<String>,
}

impl Default for Inner {
    fn default() -> Self {
        Inner {
            leases: Vec::new(),
            online: BTreeSet::new(),
            upstreams: BTreeMap::new(),
            offset: SignedDuration::ZERO,
            areas: Areas::default(),
            browsers: BTreeMap::new(),
            snmp: Vec::new(),
            reboots: 0,
            bounced: Vec::new(),
            since_boot: (SignedDuration::ZERO, Instant::now()),
            heard: Vec::new(),
            speeds: BTreeMap::new(),
            live: false,
            disks: Vec::new(),
            installing: None,
            installed_on: None,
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
    pub reachability: Option<Reachability>,
    pub rate_limits: Option<RateLimits>,
    pub dhcp: Option<Dhcp>,
    pub internet_off: Option<InternetOff>,
    // The alarm the core set last. Once it has gone off it is null again, until the core sets one.
    pub alarm: Option<Alarm>,
}

impl World {
    /// A world whose appliance serves HTTPS at `core_https`, and whose switches, access points and
    /// printers answer SNMP on `snmp_port`.
    pub fn new(core_https: SocketAddr, snmp_port: u16) -> Self {
        World {
            inner: Mutex::new(Inner::default()),
            core_https,
            snmp_port,
            live: broadcast::channel(256).0,
            rearm: Notify::new(),
            power: watch::channel(Power::On).0,
        }
    }

    /// A device asked for an address and got a lease: an address on the computer's loopback, one per
    /// device, from 127.0.2.100 up, so that a browser can come from it (`browse`). A device asking
    /// again gets its lease again, with its new hostname.
    /// A device that asks is on the network, so it is online from then on, and the core hears that
    /// too, after the lease.
    /// It is plugged into `box_port` when that is given, which moves it there; otherwise it stays
    /// where it was heard, or is heard on [`HEARD_ON`] when new.
    pub fn lease(&self, hardware_address: String, hostname: Option<String>, box_port: Option<u32>) -> Lease {
        let mut inner = self.lock();
        let known = inner.leases.iter().position(|l| l.hardware_address == hardware_address);
        let n = known.unwrap_or(inner.leases.len());
        let address = Ipv4Addr::from(u32::from(FIRST_DEVICE_ADDRESS) + n as u32);
        let lease = Lease { hardware_address: hardware_address.clone(), ip_address: address.to_string(), hostname };
        match known {
            Some(n) => inner.leases[n] = lease.clone(),
            None => inner.leases.push(lease.clone()),
        }
        let _ = self.live.send(Observation::lease(lease.clone()));
        self.hear(&mut inner, &hardware_address, box_port);
        if inner.online.insert(hardware_address.clone()) {
            let _ = self.live.send(Observation::presence(Presence { hardware_address, online: true }));
        }
        lease
    }

    /// The device, switch, access point or printer with this hardware address left the network: it is
    /// offline. A device keeps its lease, as a real device does for hours, and comes back by asking
    /// for an address again; something that answered SNMP stops answering, as when it is unplugged,
    /// and comes back when told to answer again. `None` when nothing with that address ever asked for
    /// an address or answers SNMP.
    pub async fn leave(&self, hardware_address: String) -> Option<Presence> {
        let (presence, stopped) = {
            let mut inner = self.lock();
            let leased = inner.leases.iter().any(|l| l.hardware_address == hardware_address);
            let (stopped, answering) = std::mem::take(&mut inner.snmp)
                .into_iter()
                .partition::<Vec<_>, _>(|(answering, _)| answering.hardware_address == hardware_address);
            inner.snmp = answering;
            if !leased && stopped.is_empty() {
                return None;
            }
            let presence = Presence { hardware_address, online: false };
            if inner.online.remove(&presence.hardware_address) {
                let _ = self.live.send(Observation::presence(presence.clone()));
            }
            (presence, stopped)
        };
        // Its socket is closed once the task has stopped, so it can answer there again at once.
        for (_, agent) in stopped {
            agent.abort();
            let _ = agent.await;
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

    /// Something with a fixed address starts answering SNMP at `address` on the computer's loopback,
    /// on the simulator's SNMP port, as `kind` says. It never asks for an address, so only a scan
    /// finds it, but it is on the network: the core hears that it is online, as a HAL sees any
    /// hardware address on the network. It answers until it leaves (`leave`) or the simulator stops.
    /// A socket can be bound to any address of `127.0.0.0/8` on Linux, so no setup and no privileges
    /// are needed.
    pub async fn answer_snmp(
        &self,
        kind: wrenway_snmp::Kind,
        address: Ipv4Addr,
        hardware_address: String,
        name: String,
        model: String,
        box_port: Option<u32>,
    ) -> std::io::Result<Answering> {
        let bytes: Vec<u8> = hardware_address.split(':').filter_map(|b| u8::from_str_radix(b, 16).ok()).collect();
        let bytes: [u8; 6] = bytes.try_into().map_err(|_| std::io::Error::other("a hardware address of six bytes"))?;
        let socket = tokio::net::UdpSocket::bind((address, self.snmp_port)).await?;
        let agent = tokio::spawn(wrenway_snmp::Agent::answering_as(kind, bytes, &name, &model).serve(socket));
        let answering = Answering {
            kind: kind.name().to_string(),
            ip_address: address.to_string(),
            port: self.snmp_port,
            hardware_address: hardware_address.clone(),
            name,
            model,
        };
        let mut inner = self.lock();
        inner.snmp.push((answering.clone(), agent));
        self.hear(&mut inner, &hardware_address, box_port);
        if inner.online.insert(hardware_address.clone()) {
            let _ = self.live.send(Observation::presence(Presence { hardware_address, online: true }));
        }
        Ok(answering)
    }

    /// What answers SNMP on the network.
    pub fn answering_snmp(&self) -> Vec<Answering> {
        self.lock().snmp.iter().map(|(answering, _)| answering.clone()).collect()
    }

    /// An upstream DHCP server on `port` (a modem, or another router) gave the appliance a lease,
    /// with the internet coming through it or not. Port N gets the documentation address
    /// 198.51.100.(100 + N), with 198.51.100.1 as its gateway, unless `address` names one, whose
    /// /24's first address is then the gateway. A port that has a lease already keeps it, with the
    /// internet as said here; one at another address than `address` is a new lease.
    pub fn upstream(&self, port: u32, internet: bool, address: Option<Ipv4Addr>) -> Upstream {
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
        });
        set_internet(lease, internet, now);
        let upstream = Upstream { port, lease: Some(lease.clone()), listened: true };
        self.report(upstream)
    }

    /// The cable on `port` was pulled: whatever was upstream there is gone.
    pub fn unplug(&self, port: u32) -> Upstream {
        let mut inner = self.lock();
        inner.upstreams.remove(&port);
        self.report(Upstream { port, lease: None, listened: true })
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

    /// What a core that starts observing now hears first, and the live feed after it.
    pub fn observe(&self) -> (Vec<Observation>, broadcast::Receiver<Observation>) {
        let inner = self.lock();
        let leases = inner.leases.iter().cloned().map(Observation::lease);
        let online = inner
            .online
            .iter()
            .map(|address| Observation::presence(Presence { hardware_address: address.clone(), online: true }));
        // The simulated box has listened on every port from the start: it has no links, and its
        // listening takes no time.
        let upstreams = PORTS.map(|port| {
            Observation::upstream(Upstream { port, lease: inner.upstreams.get(&port).cloned(), listened: true })
        });
        // It has listened from the start too, and says what it heard, nobody included.
        let heard = Observation::heard(Heard { addresses: inner.heard.clone() });
        let speeds = PORTS.map(|port| Observation::port_speed(speed_of(&inner, port)));
        (leases.chain(online).chain(upstreams).chain([heard]).chain(speeds).collect(), self.live.subscribe())
    }

    /// Port `port` runs at `speed_mbps` (`None`: it has no link), and it and the far end both
    /// advertise the speeds up to `can_mbps`, which the NIC tells (`None`: it tells none, as a virtual
    /// NIC). The core hears it at once.
    pub fn set_speed(&self, port: u32, speed_mbps: Option<u32>, can_mbps: Option<u32>) -> PortSpeed {
        let mut inner = self.lock();
        let up_to = |most: u32| SPEEDS.into_iter().filter(|s| *s <= most).collect::<Vec<_>>();
        let advertised_mbps = can_mbps.map(|can| up_to(can.max(speed_mbps.unwrap_or(0)))).unwrap_or_default();
        let partner_mbps = match speed_mbps {
            Some(_) => can_mbps.map(up_to).unwrap_or_default(),
            None => Vec::new(),
        };
        let speed = PortSpeed { port, speed_mbps, advertised_mbps, partner_mbps };
        inner.speeds.insert(port, speed.clone());
        let _ = self.live.send(Observation::port_speed(speed.clone()));
        speed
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
        self.rearm.notify_one();
        reading
    }

    /// The box booted `since_boot` ago, and its clock since boot runs on from there; the core hears
    /// it at once, with a clock reading. A real box's never jumps: this is how a test makes the time
    /// since boot pass, or turns it back as if the box had just started.
    pub fn set_since_boot(&self, since_boot: SignedDuration) -> ClockReading {
        let mut inner = self.lock();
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
        self.lock().areas.networks = Some(desired);
    }

    pub fn handed_reachability(&self, desired: Reachability) {
        self.lock().areas.reachability = Some(desired);
    }

    pub fn handed_rate_limits(&self, desired: RateLimits) {
        self.lock().areas.rate_limits = Some(desired);
    }

    pub fn handed_dhcp(&self, desired: Dhcp) {
        self.lock().areas.dhcp = Some(desired);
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

    pub fn handed_internet_off(&self, desired: InternetOff) {
        self.lock().areas.internet_off = Some(desired);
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

    // ---- the box's power ----

    /// The OS's part of a factory reset: the box's DHCP server forgets every lease it handed out, so
    /// a core that connects later hears none. The devices stay on the network.
    pub fn factory_reset(&self) {
        self.lock().leases.clear();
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
    /// network, since they go on talking.
    pub fn booted(&self) {
        let mut inner = self.lock();
        inner.areas = Areas::default();
        inner.since_boot = (SignedDuration::ZERO, Instant::now());
        let was = std::mem::take(&mut inner.heard);
        inner.heard = inner
            .online
            .iter()
            .map(|address| {
                let port = was.iter().find(|h| h.hardware_address == *address).map_or(HEARD_ON, |h| h.port);
                HeardAddress { hardware_address: address.clone(), port }
            })
            .collect();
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

    /// The HAL heard `hardware_address` on `box_port`, or where it was heard before when that isn't
    /// given, or on [`HEARD_ON`] when it is new: every observing core hears what it heard, when it is
    /// new or on another port (it moved). Called under the lock, as [`World::report`] is.
    fn hear(&self, inner: &mut Inner, hardware_address: &str, box_port: Option<u32>) {
        match inner.heard.iter_mut().find(|h| h.hardware_address == hardware_address) {
            Some(heard) if box_port.is_none_or(|port| port == heard.port) => return,
            Some(heard) => heard.port = box_port.unwrap_or(HEARD_ON),
            None => inner.heard.push(HeardAddress {
                hardware_address: hardware_address.to_string(),
                port: box_port.unwrap_or(HEARD_ON),
            }),
        }
        let _ = self.live.send(Observation::heard(Heard { addresses: inner.heard.clone() }));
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
        ClockReading::new(self.now(), since_boot.unwrap_or(SignedDuration::MAX))
    }
}

/// The internet comes through `lease`, or stops. The first time it comes through is kept for as
/// long as the lease lasts.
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
        has_partitions: true,
        boot: true,
    }
}

/// What `port` runs at, as `speed` last set it: with no link until it has.
fn speed_of(inner: &Inner, port: u32) -> PortSpeed {
    inner.speeds.get(&port).cloned().unwrap_or(PortSpeed { port, ..PortSpeed::default() })
}
