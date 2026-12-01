//! The simulated world: what the simulator has reported and what the core has handed it. It only
//! knows what some test has needed so far.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv4Addr, SocketAddr},
    sync::{Mutex, MutexGuard},
};

use crate::control::snmp::Answering;
use jiff::{SignedDuration, Timestamp, tz::TimeZone};
use tokio::sync::{Notify, broadcast};
use wrenway_hal::{
    Alarm, ClockReading, Dhcp, Drift, InternetOff, Lease, Networks, Observation, Presence, RateLimits, Reachability,
    Time, Upstream, UpstreamLease,
};

/// The simulated box's Ethernet ports, by the numbers printed on it: four, enough for a modem, an
/// old router and two more. The handshake names them, and a cable goes into one of these only.
pub const PORTS: std::ops::RangeInclusive<u32> = 1..=4;

/// The address the first device to ask gets; each next one gets the next address. They are on the
/// computer's loopback, so a connection can come from each of them (`crate::browsers`), and the
/// core tells devices apart by the source address, as on a real appliance.
const FIRST_DEVICE_ADDRESS: Ipv4Addr = Ipv4Addr::new(127, 0, 2, 100);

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
}

#[derive(Debug, Default)]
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
    /// The box's time zone, by its IANA name: the OS's until someone sets another.
    zone: String,
    /// The desired state the core last handed each area; `None` until it has.
    areas: Areas,
    /// The port of each device's browser that has one, by the device's hardware address: what
    /// `browse` opened for it.
    browsers: BTreeMap<String, u16>,
    /// What answers SNMP on the network, in the order it started to, each with the task that answers
    /// for it.
    snmp: Vec<(Answering, tokio::task::JoinHandle<()>)>,
}

/// Why a device has no browser.
#[derive(Debug)]
pub enum NoBrowser {
    /// No device with that hardware address ever asked for an address.
    NoSuchDevice,
    /// Its port couldn't be opened.
    CantOpen(std::io::Error),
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
        // The box tells the time in the zone of the computer the simulator runs on, as a real box
        // tells it in the zone its OS was set to.
        let zone = TimeZone::system().iana_name().unwrap_or("UTC").to_string();
        World {
            inner: Mutex::new(Inner { zone, ..Inner::default() }),
            core_https,
            snmp_port,
            live: broadcast::channel(256).0,
            rearm: Notify::new(),
        }
    }

    /// A device asked for an address and got a lease: an address on the computer's loopback, one per
    /// device, from 127.0.2.100 up, so that a browser can come from it (`browse`). A device asking
    /// again gets its lease again, with its new hostname.
    /// A device that asks is on the network, so it is online from then on, and the core hears that
    /// too, after the lease.
    pub fn lease(&self, hardware_address: String, hostname: Option<String>) -> Lease {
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
        let upstream = Upstream { port, lease: Some(lease.clone()) };
        self.report(upstream)
    }

    /// The cable on `port` was pulled: whatever was upstream there is gone.
    pub fn unplug(&self, port: u32) -> Upstream {
        let mut inner = self.lock();
        inner.upstreams.remove(&port);
        self.report(Upstream { port, lease: None })
    }

    /// The internet beyond the upstream on `port` came up or went down. `None`: the port has no
    /// upstream, so there is no internet to come or go.
    pub fn internet(&self, port: u32, up: bool) -> Option<Upstream> {
        let mut inner = self.lock();
        let now = inner.now();
        let lease = inner.upstreams.get_mut(&port)?;
        set_internet(lease, up, now);
        let upstream = Upstream { port, lease: Some(lease.clone()) };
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
        let upstreams = inner
            .upstreams
            .iter()
            .map(|(port, lease)| Observation::upstream(Upstream { port: *port, lease: Some(lease.clone()) }));
        (leases.chain(online).chain(upstreams).collect(), self.live.subscribe())
    }

    // ---- the clock ----

    /// The simulated clock now, and the box's time zone.
    pub fn clock(&self) -> ClockReading {
        self.lock().reading()
    }

    /// The clock jumps to `now`, when given, and runs on from there; the box tells the time in
    /// `zone` from now on, when given. Either way the core hears the clock as it is now, at once, as
    /// from a box whose clock NTP set. Refused when the zone isn't in the time zone database.
    pub fn set_clock(&self, now: Option<Timestamp>, zone: Option<String>) -> Result<ClockReading, String> {
        let mut inner = self.lock();
        if let Some(zone) = zone {
            TimeZone::get(&zone).map_err(|e| format!("{zone:?} isn't a time zone: {e}"))?;
            inner.zone = zone;
        }
        if let Some(now) = now {
            inner.offset = now.duration_since(Timestamp::now());
        }
        let reading = inner.reading();
        let _ = self.live.send(Observation::clock(reading.clone()));
        self.rearm.notify_one();
        Ok(reading)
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

    pub fn handed_internet_off(&self, desired: InternetOff) {
        self.lock().areas.internet_off = Some(desired);
    }

    pub fn areas(&self) -> Areas {
        self.lock().areas.clone()
    }

    /// The simulated HAL found drift in `area`, as a real one does when it reads an area back and
    /// the OS no longer matches, and repaired it or not: the cores observing now hear it, stamped
    /// with the simulated clock. Nothing in the world changes, and a core that observes later
    /// doesn't hear it.
    pub fn drift(&self, area: String, detail: String, repaired: bool) -> Drift {
        let inner = self.lock();
        let drift = Drift { area, detail, seen: Time(inner.now()), repaired };
        let _ = self.live.send(Observation::drift(drift.clone()));
        drift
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
        ClockReading { now: Time(self.now()), zone: self.zone.clone() }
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
