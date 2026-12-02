//! The contract, as the Debian HAL answers it.
//!
//! It answers the handshake with its ports and the clock (the time now, and readings on the
//! observation stream when the alarm goes off or the clock jumps), reports what each port sees
//! upstream and whether the internet check passes over each lease, and each lease its DHCP server
//! hands out, and converges the networks area and the DHCP area (the DHCP area's ports form the LAN
//! bridge, which dnsmasq serves), the reachability and internet off areas, in the firewall they
//! share with the networks area, and the rate limits area. Each group's internet comes back on at
//! its `until` by the HAL's own timer ([`DebianHal::keep_internet_off`]). Each area has a module of
//! its own, and its `apply_*` call here.
//!
//! It hears every hardware address a frame comes in from on its ports ([`DebianHal::hear`]), and
//! says how long ago the box booted with each clock reading.
//!
//! The resolver, a standing rule, follows the networks area (Unbound listens on the LAN address)
//! and the DNS servers the WAN lease names, which the HAL sees each time it looks upstream.
//!
//! A new LAN subnet takes the devices cabled to the box along: the call that moves the LAN under
//! dnsmasq ends by dropping the served ports' links for a moment ([`DebianHal::bounce`]).
//!
//! An area is converged under one lock, so two calls never converge at once: each renders the
//! whole desired state, converges, and reads the area back before it answers. The drift loop
//! ([`DebianHal::watch_drift`]) reads every handed area back on its own, under the same lock, and
//! puts back and reports what drifted.
//!
//! The ports are found again each time the HAL renders or looks upstream ([`DebianHal::ports`]):
//! the handshake names every port in the table, plugged in or not, and a NIC unplugged and plugged
//! in again (a USB NIC) is the same port. While it is gone, only what needs its device waits: its
//! place in the bridge, its black hole chains, its HTB when it is the WAN. When it is back, the new
//! link makes the drift loop read those back and put them in place.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    net::Ipv4Addr,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use futures_util::{
    StreamExt,
    future::BoxFuture,
    stream::{BoxStream, FuturesUnordered},
};
use tokio::sync::{Mutex, Notify};
use wrenway_hal::{
    Alarm, CONTRACT_VERSION, ClockReading, Dhcp, Disk, Hal, HalError, Handshake, InstallPhase, InternetOff, Networks,
    Observation, RateLimits, Reachability,
};

use crate::{
    clock::{Clock, Timer},
    converge::{self, Converged},
    drift::{self, Area, Change, Found, Invocations, Scope},
    hearing::{self, Frame, Hearing},
    install, interfaces,
    internet::{self, Schedule},
    internet_off::Off,
    listening::{self, Listening},
    observations::Observations,
    ports::{Port, PortTable},
    power::{self, Power},
    probe::{self, Heard},
    readback,
    render::{self, Desired, Os, nftables::Family},
    tools,
    upstream::{self, Held, LeaseId, Obtained},
};

/// What the HAL tells the core it is.
pub const PRODUCT: &str = "wrenway-debian-hal";

/// How often the HAL looks at what each port sees upstream.
pub const LOOK_UPSTREAM_EVERY: Duration = Duration::from_secs(1);

/// The Debian HAL. It holds no business logic and keeps nothing between boots.
pub struct DebianHal {
    /// The port table, fixed for the run.
    table: PortTable,
    /// Which box this is, as the handshake names it ([`crate::box_id`]); empty when nobody can tell.
    box_id: String,
    /// The box's model, as the handshake names it ([`crate::box_id::model`]); empty when nobody can tell.
    model: String,
    /// Where the HAL finds the interfaces on the box now: normally `/sys`.
    sysfs: PathBuf,
    /// The ports as the HAL last found them, each with the name its interface last had.
    ports: std::sync::Mutex<Vec<Port>>,
    clock: Clock,
    areas: Mutex<Areas>,
    observations: Arc<Observations>,
    /// The offers from another router that the probe heard on the ports it asks on.
    heard: std::sync::Mutex<Heard>,
    /// Which ports the HAL has listened on long enough, since their link came up.
    listening: std::sync::Mutex<Listening>,
    /// Every hardware address heard on the ports since the HAL started, kept here so that a hearing
    /// task started again after a panic goes on from it.
    hearing: std::sync::Mutex<Hearing>,
    /// Tells the probe to ask at once: the bridge may have changed, or a link came up.
    ask_now: Notify,
    /// Whether the LAN bridge reaches sshd too: the debug profile's ([`DebianHal::admitting_ssh`]).
    ssh: bool,
    /// Tells [`Self::keep_internet_off`] the core handed the internet off area again.
    internet_off_handed: Notify,
    /// Whether the box runs live, from the install stick ([`crate::live`]): fixed for the run, since
    /// the box decides it once, at boot.
    live: bool,
}

/// What the core has handed this run, and what the HAL remembers of converging it.
#[derive(Default)]
struct Areas {
    /// The networks area, once handed: nothing is converged before it.
    networks: Option<Networks>,
    /// The DHCP area, once handed: its ports form the LAN bridge. Until then the bridge keeps the
    /// ports it has.
    dhcp: Option<Dhcp>,
    /// The DNS servers the WAN lease named when the HAL last looked: the resolver forwards to them.
    forwarders: Vec<Ipv4Addr>,
    /// The reachability area, once handed: the firewall is converged once it and the networks area
    /// have been. Until then it stays as it is, closed at boot or as the HAL left it before a restart.
    reachability: Option<Reachability>,
    /// The rate limits area, once handed: the shaping is converged once it and the networks area
    /// have been, and the maps that sort traffic into it once the firewall is too.
    rate_limits: Option<RateLimits>,
    /// The internet off area, once handed, as the HAL keeps it: a group leaves it when its `until`
    /// comes. Until it is handed the firewall keeps the groups it has, as after a restart.
    internet_off: Option<Off>,
    converged: Converged,
    /// The `InvocationID` of each daemon's unit when the HAL last converged it or read it back.
    invocations: Invocations,
    /// Whether the LAN moved under dnsmasq since the served ports' links last dropped: the call
    /// converging it drops them before it answers ([`DebianHal::bounce`]).
    moved: bool,
}

impl DebianHal {
    /// The HAL of a box with the ports in `table`, whose interfaces it finds in `sysfs` (normally
    /// [`interfaces::SYSFS`]). Making it changes nothing on the box: the HAL waits for the core.
    pub fn new(table: PortTable, sysfs: impl Into<PathBuf>) -> Self {
        let sysfs = sysfs.into();
        let ports = table.resolve(&interfaces::found(&sysfs).unwrap_or_default());
        DebianHal {
            table,
            box_id: String::new(),
            model: String::new(),
            sysfs,
            ports: std::sync::Mutex::new(ports),
            clock: Clock::default(),
            areas: Mutex::default(),
            observations: Arc::default(),
            heard: std::sync::Mutex::default(),
            listening: std::sync::Mutex::default(),
            hearing: std::sync::Mutex::default(),
            ask_now: Notify::new(),
            ssh: false,
            internet_off_handed: Notify::new(),
            live: false,
        }
    }

    /// The same HAL, naming the box `box_id` and its `model` in its handshake.
    pub fn on_box(self, box_id: String, model: String) -> Self {
        DebianHal { box_id, model, ..self }
    }

    /// The same HAL, letting the LAN bridge reach sshd too: the debug profile's, whose HAL is
    /// started with `--ssh`.
    pub fn admitting_ssh(self) -> Self {
        DebianHal { ssh: true, ..self }
    }

    /// The same HAL, saying in its handshake whether the box runs live ([`crate::live::of`]).
    pub fn running_live(self, live: bool) -> Self {
        DebianHal { live, ..self }
    }

    /// Each port with the interface that is it now, found again each time: a NIC unplugged and
    /// plugged in again (a USB NIC) keeps its port, and the name its interface had. When the
    /// interfaces can't be listed, the ports stand as the HAL last found them.
    pub fn ports(&self) -> Vec<Port> {
        let mut last = self.ports.lock().unwrap_or_else(|p| p.into_inner());
        match interfaces::found(&self.sysfs) {
            Ok(found) => {
                let ports = self.table.resolve_after(&found, &last);
                for (before, now) in last.iter().zip(&ports) {
                    match (&before.interface, &now.interface) {
                        (Some(name), None) => tracing::info!("port {}: {name} is gone", now.number),
                        (None, Some(name)) => tracing::info!("port {}: {name} is there", now.number),
                        _ => {}
                    }
                }
                *last = ports;
            }
            Err(e) => tracing::warn!("can't list the network interfaces: {e}"),
        }
        last.clone()
    }

    /// Its clock, which the program runs on the box's timer ([`Clock::run`]).
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Looks at what each port sees upstream every [`LOOK_UPSTREAM_EVERY`], and as each internet
    /// check ends, for as long as the HAL runs, and reports each change. The internet check runs
    /// over each lease when [`Schedule`] says. What the HAL knows of each lease is kept in `kept` (a
    /// file in its runtime directory) when there is one, so it survives the HAL's restarts.
    pub async fn watch_upstream(&self, kept: Option<PathBuf>) {
        let mut obtained: Obtained = kept
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut saved = obtained.clone();
        let mut schedule = Schedule::default();
        let mut checks: FuturesUnordered<BoxFuture<'static, (Held, Result<(), String>)>> = FuturesUnordered::new();
        // Why each port's check failed last, while it fails.
        let mut failing: BTreeMap<u32, String> = BTreeMap::new();
        let mut every = tokio::time::interval(LOOK_UPSTREAM_EVERY);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                Some((held, result)) = checks.next(), if !checks.is_empty() => {
                    let lease = LeaseId::from(&held.lease);
                    let passed = result.is_ok();
                    schedule.ended(held.port, lease, passed, Instant::now());
                    let changed = obtained.checked(held.port, lease, passed, self.clock.now().now);
                    // Each pass after a failure is logged, and each new reason for a failure.
                    match &result {
                        Ok(()) if changed => tracing::info!("port {}: the internet check passes", held.port),
                        Err(e) if failing.get(&held.port) != Some(e) => {
                            tracing::info!("port {}: the internet check fails: {e}", held.port);
                        }
                        _ => {}
                    }
                    match result {
                        Ok(()) => failing.remove(&held.port),
                        Err(e) => failing.insert(held.port, e),
                    };
                }
            }
            let links = match tools::networkd_links().await {
                Ok(links) => links,
                Err(e) => {
                    // networkd isn't up yet, or is restarting: what the ports saw last stands.
                    tracing::debug!("can't read networkd's links: {e}");
                    continue;
                }
            };
            let ports = self.ports();
            let now = Instant::now();
            let up = ports.iter().map(|port| {
                let link = port.interface.as_ref().and_then(|i| links.iter().find(|l| &l.name == i));
                (port.number, link.is_some_and(|l| l.carrier))
            });
            if self.listening().links(up, now) {
                // A link came up: the probe asks there at once.
                self.ask_now.notify_one();
            }
            for held in schedule.due(&upstream::held(&ports, &links), Instant::now()) {
                checks.push(Box::pin(async move {
                    let result = internet::check(&held).await;
                    (held, result)
                }));
            }
            let offers = self.heard().offers(Instant::now());
            let mut upstreams = obtained.upstreams(&ports, &links, &offers, self.clock.now().now);
            self.listening().mark(&mut upstreams, now);
            if let Some(path) = kept.as_ref().filter(|_| obtained != saved) {
                saved = obtained.clone();
                let json = serde_json::to_string(&obtained).expect("JSON");
                if let Err(e) = std::fs::write(path, json) {
                    tracing::warn!("{}: {e}", path.display());
                }
            }
            self.observations.upstreams(upstreams);
            self.follow_wan_dns(&ports, &links).await;
        }
    }

    /// Asks for an address on each served port every [`probe::ASK_EVERY`], and at once when the
    /// bridge or a link may have changed, and on each port the HAL listens on every
    /// [`listening::ASK_EVERY`], for as long as the HAL runs; and remembers each offer from another
    /// router that answers, for [`Self::watch_upstream`] to report. It never takes one.
    #[cfg(target_os = "linux")]
    pub async fn probe(&self) {
        use crate::{packet::PacketSocket, probe::Look, readback::ip};

        let socket = loop {
            match PacketSocket::open(&crate::packet::DHCP_REPLIES) {
                Ok(socket) => break socket,
                Err(e) => tracing::warn!("can't open the probe's packet socket: {e}"),
            }
            tokio::time::sleep(probe::ASK_EVERY).await;
        };
        let mut look = Look::default();
        let mut every = tokio::time::interval(listening::ASK_EVERY);
        // When it last asked on every port, the served ones too.
        let mut asked_all: Option<Instant> = None;
        let mut xid =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        loop {
            let mut all = false;
            tokio::select! {
                _ = every.tick() => {}
                () = self.ask_now.notified() => all = true,
                received = socket.receive() => {
                    match received {
                        Ok((received, frame)) if !received.outgoing => {
                            let offer = probe::offer(&frame);
                            if let Some((port, offer)) = offer.and_then(|o| Some((look.port_of(received.index, &o)?, o))) {
                                tracing::debug!("port {port}: {} offers {}", offer.server, offer.address);
                                self.heard().heard(port, offer, Instant::now());
                            }
                        }
                        Ok(_) => {}
                        Err(e) => {
                            tracing::warn!("the probe's packet socket: {e}");
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                    continue;
                }
            }
            let now = Instant::now();
            let (listening, up) = {
                let listening = self.listening();
                (listening.listening(now), listening.up())
            };
            match tools::run("ip", &["-j", "address", "show"]).await.and_then(|json| ip::links(&json)) {
                Ok(links) => look = Look::new(&self.ports(), &links, &listening),
                Err(e) => tracing::debug!("can't list the links: {e}"),
            }
            self.heard().keep_only(&up);
            all |= asked_all.is_none_or(|at| now.saturating_duration_since(at) >= probe::ASK_EVERY);
            if all {
                asked_all = Some(now);
            }
            for (index, hardware) in look.asking(all) {
                xid = xid.wrapping_add(1);
                if let Err(e) = socket.send(index, &probe::discover(hardware, xid)).await {
                    tracing::debug!("can't ask for an address as {hardware}: {e}");
                }
            }
        }
    }

    /// Hears every hardware address a frame comes in from on the box's ports, for as long as the HAL
    /// runs, and reports what it heard: once as soon as it listens, with nobody in it, and again each
    /// time it hears someone new ([`crate::hearing`]). The links are listed again when a frame comes
    /// in on an interface the HAL doesn't know, which a NIC plugged in since makes.
    #[cfg(target_os = "linux")]
    pub async fn hear(&self) {
        use crate::{packet::PacketSocket, readback::ip};

        let list = || async {
            match tools::run("ip", &["-j", "address", "show"]).await.and_then(|json| ip::links(&json)) {
                Ok(links) => self.hearing().links(&self.ports(), &links),
                Err(e) => tracing::warn!("hearing can't list the links: {e}"),
            }
        };
        list().await;
        let socket = loop {
            match PacketSocket::open(&self.hearing().filter()) {
                Ok(socket) => break socket,
                Err(e) => tracing::warn!("can't open the packet socket to hear the ports on: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        self.observations.heard(self.hearing().report());
        loop {
            let (received, frame) = match socket.receive().await {
                Ok(received) => received,
                Err(e) => {
                    tracing::warn!("the packet socket the ports are heard on: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            let Some(source) = hearing::source(&frame).filter(|_| !received.outgoing) else { continue };
            let mut heard = self.hearing().frame(received.index, source);
            if heard == Frame::NoPort {
                list().await;
                heard = self.hearing().frame(received.index, source);
                if heard == Frame::NoPort {
                    self.hearing().elsewhere(source);
                }
            }
            if heard == Frame::New {
                tracing::info!("heard {source} on a port");
                self.observations.heard(self.hearing().report());
            }
            if heard != Frame::Known
                && let Err(e) = socket.set_filter(&self.hearing().filter())
            {
                tracing::warn!("can't tell the packet socket whom it has heard: {e}");
            }
        }
    }

    fn hearing(&self) -> std::sync::MutexGuard<'_, Hearing> {
        self.hearing.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn heard(&self) -> std::sync::MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn listening(&self) -> std::sync::MutexGuard<'_, Listening> {
        self.listening.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Follows the leases dnsmasq hands out, for as long as the HAL runs, and reports each one.
    #[cfg(target_os = "linux")]
    pub async fn follow_leases(&self) {
        crate::bus::follow_leases(&self.observations).await
    }

    /// Follows the neighbour table on the LAN, for as long as the HAL runs, and reports each
    /// hardware address that comes onto the LAN or leaves it ([`crate::presence`]).
    #[cfg(target_os = "linux")]
    pub async fn follow_presence(&self) {
        crate::neighbours::follow(&self.observations).await
    }

    /// Points the resolver at the DNS servers the WAN lease names in `links`, when they changed.
    /// A call converging now reads them itself, so this waits for nothing.
    async fn follow_wan_dns(&self, ports: &[Port], links: &[readback::networkd::Link]) {
        let Ok(mut areas) = self.areas.try_lock() else { return };
        let Some(networks) = &areas.networks else { return };
        let forwarders = upstream::wan_dns(ports, networks.wan, links);
        if forwarders == areas.forwarders {
            return;
        }
        areas.forwarders = forwarders;
        // A failure is logged; the next change, or the core's next call, converges it again.
        let _ = self.converge_resolver(&mut areas).await;
    }

    /// Converges the resolver, once the networks area has been handed: Unbound on the LAN address,
    /// forwarding to the WAN lease's DNS servers.
    async fn converge_resolver(&self, areas: &mut Areas) -> Result<(), HalError> {
        let Some(unbound) = resolver(areas)? else { return Ok(()) };
        let converged = converge::unbound::converge(&unbound).await.map_err(failed);
        note_invocation(&mut areas.invocations, render::unbound::UNIT).await;
        converged
    }

    /// Converges what has been handed in `areas`: the networks area, once it has been handed; then
    /// the DHCP server on the LAN bridge, once the DHCP area has been handed too; the firewall, once
    /// the reachability area has been handed too, since NAT and the internet go out of the WAN; and
    /// the shaping, once the rate limits area has, since the WAN port shapes the upload. Before that
    /// the HAL leaves the DHCP server, the firewall and the shaping as they are, so a HAL restart
    /// changes nothing.
    async fn converge(&self, areas: &mut Areas) -> Result<(), HalError> {
        let Some(os) = self.gather_desired(areas, &self.ports()).await? else { return Ok(()) };
        converge::networks(&os).await.map_err(failed)?;
        // The bridge may have new ports: the probe asks on them at once.
        self.ask_now.notify_one();
        if areas.dhcp.is_some() {
            areas.moved |= converge::dnsmasq::moves_lan(&os);
            let converged = converge::dnsmasq::converge(&os).await.map_err(failed);
            note_invocation(&mut areas.invocations, render::dnsmasq::UNIT).await;
            converged?;
        }
        Self::traffic(&os, areas).await
    }

    /// Drops the served ports' links for a moment ([`converge::bounce`]) when the LAN moved under
    /// dnsmasq since they last dropped, so that a device cabled to the box asks for an address in
    /// the new subnet. The call that converged the move does it, last, so the device finds the whole
    /// LAN moved when it asks. The link down is the HAL's own: the ports stay listened on, and the
    /// drift loop, which waits for the same lock, reads them back only once networkd has them
    /// configured again. A failure is logged: the areas are converged all the same.
    async fn bounce(&self, areas: &mut Areas) {
        if !areas.moved {
            return;
        }
        let ports = self.ports();
        let os = match self.gather_desired(areas, &ports).await {
            Ok(Some(os)) => os,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("can't drop the served ports' links: {e}");
                return;
            }
        };
        areas.moved = false;
        let served = ports
            .iter()
            .filter(|p| p.interface.as_ref().is_some_and(|i| os.bridge.members.contains(i)))
            .map(|p| p.number);
        let until = Instant::now() + converge::BOUNCE_FOR + listening::CARRIER_BACK_WITHIN;
        self.listening().bounced(served, until);
        if let Err(e) = converge::bounce(&os).await {
            tracing::warn!("dropping the served ports' links: {e}");
        }
    }

    /// Converges the firewall and the shaping to `areas`, each once the areas it needs have been
    /// handed. Until then the HAL leaves it as it is.
    async fn converge_traffic(&self, areas: &mut Areas) -> Result<(), HalError> {
        match self.gather_desired(areas, &self.ports()).await? {
            Some(os) => Self::traffic(&os, areas).await,
            None => Ok(()),
        }
    }

    /// Converges the firewall, then the shaping, as far as `os` has them.
    async fn traffic(os: &Os, areas: &mut Areas) -> Result<(), HalError> {
        if let Some(firewall) = &os.firewall {
            converge::firewall(firewall, &mut areas.converged).await.map_err(failed)?;
        }
        match &os.shaping {
            Some(shaping) => converge::shaping(shaping).await.map_err(failed),
            None => Ok(()),
        }
    }

    /// Gathers the desired state for `areas` on `ports` as they are now, reading from the box what the
    /// areas handed so far leave open (the bridge's ports, the groups whose internet is off), and
    /// renders it ([`render::render`]): the OS configuration, once the networks area has been
    /// handed.
    async fn gather_desired(&self, areas: &Areas, ports: &[Port]) -> Result<Option<Os>, HalError> {
        let Some(networks) = areas.networks.clone() else { return Ok(None) };
        let dhcp = match &areas.dhcp {
            Some(dhcp) => dhcp.clone(),
            None => Dhcp { ports: readback::bridged(&tools::networkd_files().map_err(HalError::Failed)?, ports) },
        };
        let internet_off = match (&areas.internet_off, &areas.reachability) {
            (Some(off), _) => off.groups().map(render::nftables::mark).collect(),
            // No firewall is rendered yet.
            (None, None) => BTreeSet::new(),
            // Not handed in this run: the groups the firewall has stay off, so a HAL restart turns
            // nobody's internet on before the core hands the area again.
            (None, Some(_)) => kept_internet_off().await.map_err(failed)?,
        };
        let desired = Desired {
            networks,
            dhcp,
            reachability: areas.reachability.clone(),
            internet_off,
            rate_limits: areas.rate_limits.clone(),
            ssh: self.ssh,
        };
        render::render(&desired, ports).map(Some).map_err(HalError::Failed)
    }

    /// Keeps the internet off area by the HAL's own `timer`, for as long as the HAL runs: it wakes
    /// when a group's `until` comes, or the clock jumps past it, and turns that group's internet
    /// back on, with no call from the core. A firewall that fails to converge then is tried again
    /// every [`RETRY_EVERY`]. It ends only when the timer fails.
    pub async fn keep_internet_off(&self, mut timer: impl Timer) -> io::Result<()> {
        let mut failing = false;
        loop {
            let next = {
                let mut areas = self.areas.lock().await;
                let ended = areas.internet_off.as_mut().map(|off| off.end(timer.now())).unwrap_or_default();
                for id in &ended {
                    tracing::info!("the internet of {id:?} is back on: its time came");
                }
                if !ended.is_empty() || failing {
                    failing = self.converge_traffic(&mut areas).await.is_err();
                }
                let next = areas.internet_off.as_ref().and_then(Off::next_end);
                let retry = failing.then(|| timer.now() + RETRY_EVERY);
                next.into_iter().chain(retry).min()
            };
            timer.arm(next)?;
            tokio::select! {
                () = self.internet_off_handed.notified() => {}
                tick = timer.tick() => { tick?; }
            }
        }
    }

    /// The drift loop, for as long as the HAL runs ([`crate::drift`]): it reads back every area the
    /// core has handed in this run `every` so often, the firewall at once on any change to the
    /// ruleset, and the networks area, the firewall and the rate limits when a link appears (a NIC
    /// plugged in again), each event after a second of quiet. What differs is converged back and
    /// reported.
    #[cfg(target_os = "linux")]
    pub async fn watch_drift(&self, every: Duration) {
        use crate::{drift::Pending, events};

        let (sender, mut events) = tokio::sync::mpsc::unbounded_channel();
        let follow = async {
            tokio::join!(events::follow_nftables(&sender), events::follow_links(&sender));
        };
        let watch = async {
            let mut pending = Pending::default();
            let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                let due = pending.due();
                let (scope, by) = tokio::select! {
                    _ = timer.tick() => (Scope::ALL, None),
                    Some(event) = events.recv() => {
                        pending.add(event, Instant::now());
                        continue;
                    }
                    () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now).into()), if due.is_some() => {
                        pending.take()
                    }
                };
                self.read_back(scope, by.as_ref()).await;
            }
        };
        tokio::select! {
            () = follow => {}
            () = watch => {}
        }
    }

    /// Reads back what `scope` names of the areas the core has handed in this run, converges each
    /// tool that differs back, and sends one drift per area that did; `by` changed the ruleset
    /// last, when the kernel said. Under the areas' lock, so it never reads an area half converged,
    /// nor races a call of the core or the internet off area's timer.
    pub async fn read_back(&self, scope: Scope, by: Option<&Change>) {
        let mut areas = self.areas.lock().await;
        let ports = self.ports();
        let os = match self.gather_desired(&areas, &ports).await {
            Ok(Some(os)) => os,
            Ok(None) => return,
            Err(e) => {
                tracing::debug!("can't read back: {e}");
                return;
            }
        };
        let mut found = Found::default();
        if scope.networks {
            match converge::networks_drifted(&os).await {
                Ok(differences) if !differences.is_empty() => {
                    let repaired = converge::networks(&os).await.map_err(failed).is_ok();
                    self.ask_now.notify_one();
                    found.add(Area::Networks, differences, repaired, false);
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("can't read the networks area back: {e}"),
            }
        }
        if scope.dhcp && areas.dhcp.is_some() {
            restarted(&mut areas.invocations, render::dnsmasq::UNIT).await;
            match converge::dnsmasq::drifted(&os).await {
                Ok(differences) if !differences.is_empty() => {
                    let repaired = converge::dnsmasq::converge(&os).await.map_err(failed).is_ok();
                    note_invocation(&mut areas.invocations, render::dnsmasq::UNIT).await;
                    found.add(Area::Dhcp, differences, repaired, false);
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("can't read the DHCP server back: {e}"),
            }
        }
        if scope.resolver
            && let Ok(Some(unbound)) = resolver(&areas)
        {
            restarted(&mut areas.invocations, render::unbound::UNIT).await;
            match converge::unbound::drifted(&unbound).await {
                Ok(differences) if !differences.is_empty() => {
                    let repaired = self.converge_resolver(&mut areas).await.is_ok();
                    found.add(Area::Standing, differences, repaired, false);
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("can't read the resolver back: {e}"),
            }
        }
        if let Some(firewall) = os.firewall.as_ref().filter(|_| scope.firewall) {
            // A gone port's chains wait for its NIC: they are read back once it is there again.
            let held = render::black_hole::gone_chains(&ports);
            match converge::firewall_drifted(firewall, &areas.converged, &held).await {
                Ok(Some(differences)) if !differences.is_empty() => {
                    let repaired = converge::firewall(firewall, &mut areas.converged).await.map_err(failed).is_ok();
                    let mut by_area: BTreeMap<Area, Vec<String>> = BTreeMap::new();
                    for (set, difference) in differences {
                        by_area.entry(drift::firewall_area(set.as_deref())).or_default().push(difference);
                    }
                    for (area, differences) in by_area {
                        found.add(area, differences, repaired, true);
                    }
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("can't read the firewall back: {e}"),
            }
        }
        if let Some(shaping) = os.shaping.as_ref().filter(|_| scope.shaping) {
            match converge::tc::drifted(shaping).await {
                Ok(differences) if !differences.is_empty() => {
                    let repaired = converge::shaping(shaping).await.map_err(failed).is_ok();
                    found.add(Area::RateLimits, differences, repaired, false);
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("can't read the rate limits back: {e}"),
            }
        }
        for drift in found.drifts(self.clock.now().now, by) {
            self.observations.drift(drift);
        }
    }
}

/// The resolver for `areas`, once the networks area has been handed: Unbound on the LAN address,
/// forwarding to the WAN lease's DNS servers.
fn resolver(areas: &Areas) -> Result<Option<render::unbound::Unbound>, HalError> {
    let Some(networks) = &areas.networks else { return Ok(None) };
    let lan = networks
        .lan_address
        .parse()
        .map_err(|_| HalError::Failed(format!("the LAN address {:?} isn't an IPv4 address", networks.lan_address)))?;
    Ok(Some(render::unbound::render(lan, &areas.forwarders)))
}

/// Remembers the run `unit` is in now, after the HAL converged it.
async fn note_invocation(invocations: &mut Invocations, unit: &str) {
    if let Ok(id) = tools::invocation(unit).await {
        invocations.seen(unit, &id);
    }
}

/// Logs it when `unit` was started again since the HAL last looked: by systemd after a crash, or by
/// a person. Not a drift by itself: what it runs is read back next.
async fn restarted(invocations: &mut Invocations, unit: &str) {
    if let Ok(id) = tools::invocation(unit).await
        && invocations.seen(unit, &id)
    {
        tracing::info!("{unit} was started again behind the HAL's back: reading it back");
    }
}

/// How soon [`DebianHal::keep_internet_off`] tries again when the firewall failed to converge.
pub const RETRY_EVERY: Duration = Duration::from_secs(1);

/// The marks of the groups whose internet is off in the firewall now: none before the HAL first
/// converged it.
async fn kept_internet_off() -> Result<BTreeSet<u32>, String> {
    let listing = tools::nft_listing().await?;
    let key =
        (Family::Inet.as_str().to_string(), render::nftables::TABLE.to_string(), render::internet_off::NAME.into());
    let elements = listing.elements.get(&key).into_iter().flatten();
    Ok(elements.filter_map(|e| e.address.parse().ok()).collect())
}

/// Turns the box off or restarts it: its target, started through PID 1 ([`power`]).
#[cfg(target_os = "linux")]
async fn go_down(power: Power) -> Result<(), HalError> {
    let target = power::target(power);
    crate::bus::start_unit(target, power::JOB_MODE).await.map_err(|e| failed(format!("can't start {target}: {e}")))
}

#[cfg(not(target_os = "linux"))]
async fn go_down(_: Power) -> Result<(), HalError> {
    Err(HalError::Failed("the Debian HAL runs on Linux only".into()))
}

#[cfg(target_os = "linux")]
async fn start_install() -> Result<(), HalError> {
    crate::bus::start_unit(install::UNIT, "replace")
        .await
        .map_err(|e| failed(format!("can't start {}: {e}", install::UNIT)))
}

#[cfg(not(target_os = "linux"))]
async fn start_install() -> Result<(), HalError> {
    Err(HalError::Failed("the Debian HAL runs on Linux only".into()))
}

/// How often the HAL looks at the install unit's status.
const LOOK_AT_THE_INSTALL_EVERY: Duration = Duration::from_millis(250);

/// The install unit's phases, from its run after the one `before` (its `InvocationID` then): each new
/// phase once, a failure as the stream's last item. Once the disk is ready it stops looking, since
/// the stick, and `systemctl` with it, goes before the box restarts; the stream ends with the HAL.
fn follow_install(before: String) -> BoxStream<'static, Result<InstallPhase, HalError>> {
    struct Following {
        before: String,
        started: bool,
        last: Option<InstallPhase>,
        over: bool,
    }
    let following = Following { before, started: false, last: None, over: false };
    futures_util::stream::unfold(following, |mut f| async move {
        if f.over {
            return None;
        }
        loop {
            tokio::time::sleep(LOOK_AT_THE_INSTALL_EVERY).await;
            let (invocation, active, status) = match tools::unit_state(install::UNIT).await {
                Ok(state) => state,
                Err(e) => {
                    f.over = true;
                    return Some((Err(failed(e)), f));
                }
            };
            if invocation.is_empty() || invocation == f.before {
                continue;
            }
            f.started = true;
            match install::seen(&active, &status, f.started) {
                install::Seen::Nothing => {}
                install::Seen::Failed(why) => {
                    f.over = true;
                    return Some((Err(failed(format!("the install failed: {why}"))), f));
                }
                install::Seen::Phase(phase) if Some(phase) != f.last => {
                    f.last = Some(phase);
                    if phase == InstallPhase::RemoveMedia {
                        f.over = true;
                    }
                    return Some((Ok(phase), f));
                }
                install::Seen::Phase(_) => {}
            }
        }
    })
    .chain(futures_util::stream::pending())
    .boxed()
}

/// A convergence that failed, logged.
fn failed(e: String) -> HalError {
    tracing::error!("{e}");
    HalError::Failed(e)
}

#[async_trait]
impl Hal for DebianHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        Ok(Handshake {
            contract_version: CONTRACT_VERSION,
            product: PRODUCT.into(),
            ports: self.table.numbers(),
            box_id: self.box_id.clone(),
            model: self.model.clone(),
            live: self.live,
        })
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        Ok(self.clock.now())
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        // The clock's readings are about their moment, so a new observer hears only those after it.
        // The stream stays open until the HAL goes away, or the core falls behind.
        Ok(self.observations.observe(self.clock.readings()).await)
    }

    /// Converges the networks area, then the DHCP server, the firewall and the shaping as far as
    /// the areas they wait for have been handed, and the resolver. A LAN the HAL can't carry is
    /// refused, and the last networks area stands: an address that isn't an IPv4 address, or a
    /// prefix length out of range.
    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        render::lan(&desired).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.networks = Some(desired);
        self.converge(&mut areas).await?;
        // The resolver follows the LAN address, and the DNS servers the WAN lease names now.
        if let Ok(links) = tools::networkd_links().await {
            let wan = areas.networks.as_ref().and_then(|n| n.wan);
            areas.forwarders = upstream::wan_dns(&self.ports(), wan, &links);
        }
        self.converge_resolver(&mut areas).await?;
        self.bounce(&mut areas).await;
        Ok(())
    }

    /// Converges the firewall: who reaches what, the pause, the black hole, and the captive groups'
    /// redirects to the resolver's captive listener and the doorway. It waits for the networks area,
    /// changing nothing before it. A state the firewall can't carry is refused, and the last one
    /// stands: an address that isn't one, or is in two groups. Activate is one such call, and one
    /// convergence: the rules are loaded again in one transaction, with no restart of anything.
    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        render::nftables::ruleset(None, &desired).map_err(HalError::Failed)?;
        render::black_hole::table(&Default::default(), &desired.black_hole).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.reachability = Some(desired);
        self.converge_traffic(&mut areas).await
    }

    /// Converges the shaping (each throttled device's class on the LAN bridge and the WAN port) and
    /// the firewall's maps that sort its traffic into them. It waits for the networks area, and the
    /// maps for the reachability area, changing nothing before them. A state the HAL can't carry is
    /// refused, and the last one stands: an address that isn't one, a device in two throttled
    /// groups, or a limit of 0.
    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        render::rate_limits::throttled(&desired).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.rate_limits = Some(desired);
        self.converge_traffic(&mut areas).await
    }

    /// The DHCP area's ports form the LAN bridge, and dnsmasq serves the bridge from the rest of the
    /// LAN subnet. Both wait for the networks area, which holds the subnet.
    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        let mut areas = self.areas.lock().await;
        areas.dhcp = Some(desired);
        self.converge(&mut areas).await?;
        self.bounce(&mut areas).await;
        Ok(())
    }

    /// Turns the internet of each group listed off, and of every other group on, in the firewall it
    /// shares with the reachability area, open connections included: the connections a group's
    /// devices opened carry its mark. A group whose `until` has come is on at once, and each other
    /// group's comes back on at its `until` by the HAL's own timer. Waits, like the reachability
    /// area, for the networks and reachability areas, changing nothing before them. A group named
    /// twice is refused, and the last state stands.
    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        let off = Off::handed(&desired, self.clock.now().now.0).map_err(HalError::Failed)?;
        let mut areas = self.areas.lock().await;
        areas.internet_off = Some(off);
        self.internet_off_handed.notify_one();
        self.converge_traffic(&mut areas).await
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        self.clock.set_alarm(desired);
        Ok(())
    }

    /// Erases the DHCP server's leases and the journal (the image's unit does), and forgets the
    /// leases it knows, so a core that connects later hears none.
    async fn factory_reset(&self) -> Result<(), HalError> {
        tools::run("systemctl", &power::factory_reset()).await.map_err(failed)?;
        self.observations.leases_in_file(vec![]);
        tracing::info!("factory reset: the leases and the journal are erased");
        Ok(())
    }

    async fn power_off(&self) -> Result<(), HalError> {
        tracing::info!("powering off, as the core asked");
        go_down(Power::Off).await
    }

    async fn reboot(&self) -> Result<(), HalError> {
        tracing::info!("rebooting, as the core asked");
        go_down(Power::Reboot).await
    }

    /// The box's disks, while it runs live from the stick ([`crate::disks`]); none when it doesn't.
    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        if !self.live {
            return Ok(vec![]);
        }
        tools::disks().await.map_err(failed)
    }

    /// Starts the image's install unit through PID 1 ([`crate::install`]) and follows its status.
    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        if !self.live {
            return Err(failed("not_live: the box doesn't run live from the install stick".into()));
        }
        let disks = tools::disks().await.map_err(failed)?;
        if !disks.iter().any(|d| d.id == disk && d.can_take_an_install()) {
            return Err(failed(format!("no_such_disk: no disk {disk:?} can take an install")));
        }
        let request = install::Request { disk: disk.to_owned(), carry: carry.to_owned() };
        let json = serde_json::to_string(&request).map_err(|e| failed(e.to_string()))?;
        std::fs::write(install::REQUEST, json).map_err(|e| failed(format!("{}: {e}", install::REQUEST)))?;
        let (before, _, _) = tools::unit_state(install::UNIT).await.map_err(failed)?;
        start_install().await?;
        tracing::warn!("installing onto {disk}, as the core asked");
        Ok(follow_install(before))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hal() -> DebianHal {
        // No interface is there: the ports wait for their NICs.
        DebianHal::new(PortTable::parse("name wp1\nname wp2\n").unwrap(), "/nonexistent")
    }

    #[tokio::test]
    async fn the_handshake_names_this_contract_and_every_port_plugged_in_or_not() {
        let handshake = hal().handshake().await.unwrap();

        assert_eq!(
            handshake,
            Handshake {
                contract_version: CONTRACT_VERSION,
                product: PRODUCT.into(),
                ports: vec![1, 2],
                box_id: String::new(),
                model: String::new(),
                live: false,
            }
        );
    }

    #[tokio::test]
    async fn the_handshake_says_the_box_runs_live_when_it_does() {
        let handshake = hal().running_live(true).handshake().await.unwrap();

        assert!(handshake.live);
    }

    #[tokio::test]
    async fn a_networks_area_the_hal_cant_carry_is_refused_and_the_last_one_stands() {
        let hal = hal();
        let bad = Networks { wan: None, lan_address: "192.168.37.1".into(), lan_prefix: 31 };

        assert_eq!(
            hal.apply_networks(bad).await,
            Err(HalError::Failed("the LAN prefix length 31 isn't from 1 to 30".into()))
        );
        assert_eq!(hal.areas.lock().await.networks, None, "nothing is converged before a networks area");
        // So the other areas still wait for one, rather than fail on the one refused.
        assert_eq!(hal.apply_reachability(crate::render::nftables::tests::reachability()).await, Ok(()));
    }

    #[tokio::test]
    async fn the_dhcp_areas_ports_wait_for_the_networks_area_and_change_nothing_before_it() {
        assert_eq!(hal().apply_dhcp(Dhcp { ports: vec![1, 2] }).await, Ok(()));
    }

    #[tokio::test]
    async fn the_rate_limits_wait_for_the_networks_area_and_change_nothing_before_it() {
        assert_eq!(hal().apply_rate_limits(crate::render::rate_limits::tests::rate_limits()).await, Ok(()));
    }

    #[tokio::test]
    async fn rate_limits_the_hal_cant_carry_are_refused() {
        let mut zero = crate::render::rate_limits::tests::rate_limits();
        zero.groups[0].upload_kbps = 0;

        assert_eq!(
            hal().apply_rate_limits(zero).await,
            Err(HalError::Failed("the group \"untrusted\" has a limit of 0 kbit/s".into()))
        );
    }

    #[tokio::test]
    async fn the_reachability_area_waits_for_the_networks_area_and_changes_nothing_before_it() {
        assert_eq!(hal().apply_reachability(crate::render::nftables::tests::reachability()).await, Ok(()));
    }

    #[tokio::test]
    async fn an_address_that_isnt_one_is_refused_paused_or_black_holed() {
        let hal = hal();
        let mut paused = crate::render::nftables::tests::reachability();
        paused.paused = vec!["tablet".into()];
        let mut black_holed = crate::render::nftables::tests::reachability();
        black_holed.black_hole = vec!["phone".into()];

        assert_eq!(
            hal.apply_reachability(paused).await,
            Err(HalError::Failed("\"tablet\" isn't a hardware address".into()))
        );
        assert_eq!(
            hal.apply_reachability(black_holed).await,
            Err(HalError::Failed("\"phone\" isn't a hardware address".into()))
        );
    }

    #[tokio::test]
    async fn a_black_holed_device_is_taken() {
        let mut black_holed = crate::render::nftables::tests::reachability();
        black_holed.black_hole = vec!["02:00:00:00:00:09".into()];

        assert_eq!(hal().apply_reachability(black_holed).await, Ok(()));
    }

    fn internet_off(groups: &[(&str, Option<&str>)]) -> InternetOff {
        InternetOff {
            groups: groups
                .iter()
                .map(|(id, until)| wrenway_hal::InternetOffGroup {
                    id: id.to_string(),
                    until: until.map(|t| wrenway_hal::Time(t.parse().unwrap())),
                })
                .collect(),
        }
    }

    #[tokio::test]
    async fn the_internet_off_area_waits_for_the_networks_area_and_refuses_a_group_named_twice() {
        let hal = hal();

        assert_eq!(hal.apply_internet_off(internet_off(&[("kids", None)])).await, Ok(()));
        assert_eq!(
            hal.apply_internet_off(internet_off(&[("kids", None), ("kids", None)])).await,
            Err(HalError::Failed("the group \"kids\" is named twice".into()))
        );
        let kept: Vec<String> =
            hal.areas.lock().await.internet_off.as_ref().unwrap().groups().map(String::from).collect();
        assert_eq!(kept, ["kids"], "the last state stands");
    }

    /// Times far enough ahead to be still to come by the computer's clock, which the HAL reads when
    /// the area is handed. The keeper reads the tests' own.
    #[tokio::test]
    async fn the_internet_comes_back_on_by_the_hals_own_timer_at_its_time_or_on_a_jump_past_it() {
        use crate::clock::{Tick, tests::Fake};
        use std::sync::Mutex;
        use tokio::sync::mpsc;

        let at = |time: &str| -> jiff::Timestamp { time.parse().unwrap() };
        let hal = Arc::new(hal());
        let now = Arc::new(Mutex::new(at("2090-01-01T00:00:00Z")));
        let (ticks, tick_source) = mpsc::unbounded_channel();
        let (armed_sink, mut armed) = mpsc::unbounded_channel();
        tokio::spawn({
            let (hal, now) = (hal.clone(), now.clone());
            async move { hal.keep_internet_off(Fake { now, ticks: tick_source, armed: armed_sink }).await }
        });
        let off = |hal: &Arc<DebianHal>| {
            let hal = hal.clone();
            async move {
                let areas = hal.areas.lock().await;
                areas
                    .internet_off
                    .as_ref()
                    .map(|o| o.groups().map(String::from).collect::<Vec<_>>())
                    .unwrap_or_default()
            }
        };
        assert_eq!(armed.recv().await, Some(None), "nothing to keep yet");

        hal.apply_internet_off(internet_off(&[
            ("kids", Some("2090-01-01T07:00:00Z")),
            ("tv", Some("2090-01-01T06:00:00Z")),
            ("iot", None),
        ]))
        .await
        .unwrap();
        let first = armed.recv().await;
        *now.lock().unwrap() = at("2090-01-01T06:00:00.000001Z");
        ticks.send(Tick::Fired).unwrap();
        let second = armed.recv().await;
        let after_its_time = off(&hal).await;
        *now.lock().unwrap() = at("2090-01-02T00:00:00Z");
        ticks.send(Tick::Jumped).unwrap();
        let after_the_jump = armed.recv().await;

        assert_eq!(first, Some(Some(at("2090-01-01T06:00:00Z"))));
        assert_eq!(second, Some(Some(at("2090-01-01T07:00:00Z"))));
        assert_eq!(after_its_time, ["iot", "kids"]);
        assert_eq!(after_the_jump, Some(None));
        assert_eq!(off(&hal).await, ["iot"], "until the core says");
    }
}
