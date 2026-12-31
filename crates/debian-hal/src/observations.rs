//! The observation stream: what the HAL knows now, for a core that starts observing, and each new
//! thing it sees, for every core observing. So far: what each port sees upstream, the leases the
//! DHCP server hands out, which hardware addresses are on the LAN, every hardware address heard on
//! the ports, what each port runs at, each drift the HAL finds, the tagged frames the box drops on its
//! served ports, what each plugin is doing, and the phones plugged into the box.

use std::{
    collections::BTreeMap,
    net::Ipv4Addr,
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use futures_util::{StreamExt, stream::BoxStream};
use tokio::sync::{broadcast, watch};
use wrenway_hal::{
    Announced, ClockReading, DhcpClient, Drift, DroppedVlans, Heard, HeldAddresses, Lease, LldpNeighbours,
    MobileConnections, Observation, PluginStates, PortSpeed, Presence, RadiusRequest, Time, Upstream, VlanServer,
    VlanServers, live_until_behind,
};

use crate::leases::{self, Held};

/// How long a core that starts observing waits for the HAL's first look at its ports, at the
/// lease file and at the neighbour table, so that it never hears "nothing upstream", "no leases"
/// or "nobody online" from a HAL that just hasn't looked yet.
const FIRST_LOOK_WITHIN: Duration = Duration::from_secs(3);

/// How long after a device asked again for an address (#182, [`crate::renewal::Asking::Again`]) a
/// lease dnsmasq grants it is the answer: the exchange takes a second or two, its retries a few more.
const ASKED_WITHIN: Duration = Duration::from_secs(30);

/// How long after dnsmasq granted a lease the device's asking again may still be heard: the probe's
/// socket and dnsmasq's lease signal are read apart, and the one may come a moment after the other.
const HEARD_LATE_BY: Duration = Duration::from_secs(5);

/// What the HAL knows, and the live feed to every observing core.
pub struct Observations {
    known: Mutex<Known>,
    live: broadcast::Sender<Observation>,
    /// Whether the HAL has looked at its ports once.
    looked: watch::Sender<bool>,
    /// Whether the HAL has read the lease file once.
    read_leases: watch::Sender<bool>,
    /// Whether the HAL has read the neighbour table once.
    read_neighbours: watch::Sender<bool>,
    /// Ends every stream open when it is told ([`Observations::end`]).
    ended: watch::Sender<()>,
}

#[derive(Default)]
struct Known {
    /// What each port sees upstream now, as last reported.
    upstream: BTreeMap<u32, Upstream>,
    /// Each device's lease now, by its hardware address, as held (never granted).
    leases: BTreeMap<String, Lease>,
    /// When each device's lease ends in the lease file, as last read, by its hardware address: a
    /// renewal moves it later.
    ends: BTreeMap<String, i64>,
    /// When each device last asked again for an address, and in which transaction, by its hardware
    /// address, until a lease granted answers it or [`ASKED_WITHIN`] passed.
    asked: BTreeMap<String, (Time, u32)>,
    /// The lease dnsmasq last granted each device, by its hardware address, with the transaction it
    /// answered when the device asked again.
    granted: BTreeMap<String, (Lease, Option<u32>)>,
    /// What each device's DHCP client last sent when it asked (#224), and when, by its hardware
    /// address: kept while the device holds a lease, and for [`ASKED_WITHIN`] before it has one.
    clients: BTreeMap<String, (DhcpClient, Time)>,
    /// The hardware addresses on the LAN now, each as last told: with the address it answered at, and
    /// the VLAN it answered on.
    online: BTreeMap<String, Presence>,
    /// What each device last announced of itself, by its hardware address (#506).
    announced: BTreeMap<String, Announced>,
    /// Every hardware address heard on the ports, once the HAL listens.
    heard: Option<Heard>,
    /// What each port runs at, as last reported.
    speeds: BTreeMap<u32, PortSpeed>,
    /// The tagged frames the box drops on its served ports, as last reported.
    dropped_vlans: Option<DroppedVlans>,
    /// The neighbours heard by LLDP on the ports, as last reported.
    lldp: Option<LldpNeighbours>,
    /// The addresses the box holds in another DHCP server's range, as last reported (#318).
    held: Option<HeldAddresses>,
    /// The DHCP servers heard on a VLAN the box uses, as last reported (#319).
    vlan_servers: Option<VlanServers>,
    /// The plugins, as last reported, once the HAL has looked at its store.
    plugins: Option<PluginStates>,
    /// The phones plugged into the box, as last reported, once one was (#507).
    mobile: Option<MobileConnections>,
}

impl Known {
    /// What the DHCP client of the device with this hardware address last sent, if the HAL heard it.
    fn client_of(&self, hardware_address: &str) -> Option<DhcpClient> {
        self.clients.get(&hardware_address.to_ascii_lowercase()).map(|(sent, _)| sent.clone())
    }
}

impl Default for Observations {
    fn default() -> Self {
        Observations {
            known: Mutex::default(),
            live: broadcast::channel(256).0,
            looked: watch::channel(false).0,
            read_leases: watch::channel(false).0,
            read_neighbours: watch::channel(false).0,
            ended: watch::channel(()).0,
        }
    }
}

impl Observations {
    /// What each port sees upstream now. Each port whose report changed is sent to every observing
    /// core.
    pub fn upstreams(&self, now: Vec<Upstream>) {
        let mut known = self.lock();
        for upstream in now {
            if known.upstream.get(&upstream.port) != Some(&upstream) {
                tracing::info!(
                    "port {}: {}{}",
                    upstream.port,
                    upstream.lease.as_ref().map_or("no lease".into(), |l| format!(
                        "a lease of {}, {}",
                        l.address,
                        if l.internet { "with internet" } else { "no internet" }
                    )),
                    if upstream.listened { "" } else { ", still listening" }
                );
                let _ = self.live.send(Observation::upstream(upstream.clone()));
                known.upstream.insert(upstream.port, upstream);
            }
        }
        self.looked.send_replace(true);
    }

    /// What each port runs at now. Each port whose report changed is sent to every observing core.
    pub fn speeds(&self, now: Vec<PortSpeed>) {
        let mut known = self.lock();
        for speed in now {
            if known.speeds.get(&speed.port) != Some(&speed) {
                match speed.speed_mbps {
                    Some(mbps) => tracing::info!("port {}: runs at {mbps} Mbit/s", speed.port),
                    None => tracing::info!("port {}: no link", speed.port),
                }
                let _ = self.live.send(Observation::port_speed(speed.clone()));
                known.speeds.insert(speed.port, speed);
            }
        }
    }

    /// dnsmasq told of a device's lease (`added`, a new one, or one it held already), which ends at
    /// `ends` in the lease file, when the file has it. One it granted just now ([`leases::granted`]:
    /// new, or renewed) is sent to every observing core, granted at `now`, even when it is the same
    /// lease again, since the device asked again; as `asked_again` when the device was heard asking
    /// again for an address within [`ASKED_WITHIN`] ([`Self::asked_again`]), rather than renewing it.
    /// One it held and only told again, as it does for every lease when it starts or reloads, is
    /// sent, as held, only when it says something new. Either carries what the device's DHCP client
    /// last sent, when the HAL heard it ask ([`Self::client_sent`]).
    pub fn leased(&self, lease: Lease, added: bool, ends: Option<i64>, now: Time) {
        let mut known = self.lock();
        let address = lease.hardware_address.to_ascii_lowercase();
        let granted = leases::granted(added, known.ends.get(&address).copied(), ends);
        if let Some(ends) = ends {
            known.ends.insert(address.clone(), ends);
        }
        let client = known.client_of(&address);
        let held = Lease { granted: None, asked_again: false, client, ..lease };
        let changed = known.leases.get(&address) != Some(&held);
        if granted {
            let answered =
                known.asked.remove(&address).filter(|(at, _)| within(*at, now, ASKED_WITHIN)).map(|(_, xid)| xid);
            let asked_again = answered.is_some();
            // A renewal of the lease it holds is no news for the journal, where dnsmasq logs it anyway.
            match (changed, asked_again) {
                (true, _) => tracing::info!("{address} has a lease of {}", held.ip_address),
                (false, true) => tracing::info!("{address} asked again for its lease of {}", held.ip_address),
                (false, false) => tracing::debug!("{address} renewed its lease of {}", held.ip_address),
            }
            let granted = Lease { granted: Some(now), asked_again, ..held.clone() };
            known.granted.insert(address.clone(), (granted.clone(), answered));
            let _ = self.live.send(Observation::lease(granted));
        } else if changed {
            tracing::info!("{address} has a lease of {} (held already)", held.ip_address);
            let _ = self.live.send(Observation::lease(held.clone()));
        }
        known.leases.insert(address, held);
    }

    /// The device with this hardware address was heard asking again for an address in transaction
    /// `xid` (#182, [`crate::renewal::Asking::Again`]): the lease dnsmasq grants it next, within
    /// [`ASKED_WITHIN`], is sent as `asked_again`. When dnsmasq granted it one already, within
    /// [`HEARD_LATE_BY`], not as asked again, as the probe may read its socket a moment after
    /// dnsmasq signalled, that one answered this: it is sent again, as asked again. The request the
    /// lease answered, heard again (the socket hears one on each interface it crosses, the port and
    /// the bridge, and a DHCPREQUEST that takes an offer shares its DHCPDISCOVER's transaction), is
    /// no new asking.
    pub fn asked_again(&self, hardware_address: &str, xid: u32, now: Time) {
        let mut known = self.lock();
        let address = hardware_address.to_ascii_lowercase();
        known.asked.retain(|_, (at, _)| within(*at, now, ASKED_WITHIN));
        match known.granted.get_mut(&address) {
            Some((_, answered)) if *answered == Some(xid) => {}
            Some((lease, answered))
                if answered.is_none() && lease.granted.is_some_and(|at| within(at, now, HEARD_LATE_BY)) =>
            {
                lease.asked_again = true;
                *answered = Some(xid);
                tracing::info!("{address} asked again for its lease of {}", lease.ip_address);
                let _ = self.live.send(Observation::lease(lease.clone()));
            }
            _ => {
                known.asked.insert(address, (now, xid));
            }
        }
    }

    /// The device with this hardware address asked for an address, renewed or rebound, and its DHCP
    /// client sent `sent` (#224): the leases dnsmasq grants it from now on carry it. A lease it holds
    /// already that doesn't carry it yet, as one read from the lease file, or one dnsmasq signalled a
    /// moment before the HAL read the request, is sent again, as held, with it. A request that sent
    /// neither a vendor class nor a parameter request list, as some clients renew, tells nothing,
    /// and what the client sent before stays.
    pub fn client_sent(&self, hardware_address: &str, sent: DhcpClient, now: Time) {
        if sent == DhcpClient::default() {
            return;
        }
        let mut known = self.lock();
        let address = hardware_address.to_ascii_lowercase();
        let Known { clients, leases, .. } = &mut *known;
        clients.retain(|a, (_, at)| leases.contains_key(a) || within(*at, now, ASKED_WITHIN));
        clients.insert(address.clone(), (sent.clone(), now));
        if let Some((granted, _)) = known.granted.get_mut(&address) {
            granted.client = Some(sent.clone());
        }
        if let Some(held) = known.leases.get_mut(&address)
            && held.client.as_ref() != Some(&sent)
        {
            tracing::info!(
                "{address} asks as {}",
                sent.vendor_class.as_deref().map_or("a DHCP client with no vendor class".into(), |c| format!("{c:?}"))
            );
            held.client = Some(sent);
            let _ = self.live.send(Observation::lease(held.clone()));
        }
    }

    /// The lease of the device with this hardware address ended. The contract has no word for it: a
    /// core that starts observing later just doesn't hear that lease.
    pub fn lease_ended(&self, hardware_address: &str) {
        let mut known = self.lock();
        known.leases.remove(hardware_address);
        known.ends.remove(hardware_address);
        known.clients.remove(hardware_address);
    }

    /// The leases in the lease file now, which are the ones dnsmasq holds. Each that is new or
    /// changed is sent to every observing core, as held: the file doesn't say whether the device
    /// just asked. One the HAL knew and the file no longer has is forgotten. Each carries what the
    /// device's DHCP client last sent, when the HAL heard it ask.
    pub fn leases_in_file(&self, leases: Vec<Held>) {
        let mut known = self.lock();
        let mut now = BTreeMap::new();
        let mut ends = BTreeMap::new();
        for Held { lease, ends: end } in leases {
            let lease = Lease { client: known.client_of(&lease.hardware_address), ..lease };
            if known.leases.get(&lease.hardware_address) != Some(&lease) {
                tracing::info!("{} has a lease of {} (in the lease file)", lease.hardware_address, lease.ip_address);
                let _ = self.live.send(Observation::lease(lease.clone()));
            }
            ends.insert(lease.hardware_address.clone(), end);
            now.insert(lease.hardware_address.clone(), lease);
        }
        known.leases = now;
        known.ends = ends;
        self.read_leases.send_replace(true);
    }

    /// A hardware address came onto the LAN, was heard at another address or on another VLAN, or left
    /// it: sent to every observing core when that changes what the HAL told.
    pub fn presence(&self, presence: Presence) {
        let mut known = self.lock();
        let (changed, before) = match presence.online {
            true => {
                let before = known.online.insert(presence.hardware_address.clone(), presence.clone());
                (before.as_ref() != Some(&presence), before)
            }
            false => (known.online.remove(&presence.hardware_address).is_some(), None),
        };
        if changed {
            let on = presence.vlan.map(|vlan| format!(" on VLAN {vlan}")).unwrap_or_default();
            // Whether a switch's management moved onto its VLAN, or back, shows in the journal (#199).
            let named = |vlan: Option<u16>| vlan.map_or("the LAN untagged".to_string(), |vlan| format!("VLAN {vlan}"));
            let moved = before.filter(|b| b.vlan != presence.vlan);
            match (presence.online, &presence.ip_address, moved) {
                (true, Some(at), Some(before)) => tracing::info!(
                    "{} is online, at {at} on {}, previously reported on {}",
                    presence.hardware_address,
                    named(presence.vlan),
                    named(before.vlan)
                ),
                (true, Some(at), None) => tracing::info!("{} is online, at {at}{on}", presence.hardware_address),
                (true, None, _) => tracing::info!("{} is online", presence.hardware_address),
                (false, _, _) => tracing::info!("{} is offline", presence.hardware_address),
            }
            let _ = self.live.send(Observation::presence(presence));
        }
    }

    /// What a device announced of itself (#506): sent to every observing core when it is another than before.
    pub fn announced(&self, announced: Announced) {
        let mut known = self.lock();
        let Announced { hardware_address, name, kind } = &announced;
        if known.announced.get(hardware_address) != Some(&announced) {
            tracing::info!("{hardware_address} announces itself as {name:?} ({kind:?})");
            let _ = self.live.send(Observation::announced(announced.clone()));
            known.announced.insert(hardware_address.clone(), announced);
        }
    }

    /// The hardware address of the device at `address`: the one that answers there, or else the one that has
    /// the lease of it.
    pub fn device_at(&self, address: Ipv4Addr) -> Option<String> {
        let known = self.lock();
        let at = address.to_string();
        let online = known.online.values().find(|p| p.ip_address.as_deref() == Some(&at)).map(|p| &p.hardware_address);
        let leased = || known.leases.values().find(|l| l.ip_address == at).map(|l| &l.hardware_address);
        online.or_else(leased).map(|address| address.to_ascii_lowercase())
    }

    /// Each hardware address the HAL told is on the LAN now, as it told it.
    pub fn told_online(&self) -> Vec<Presence> {
        self.lock().online.values().cloned().collect()
    }

    /// What the HAL has heard on the ports now: sent to every observing core when it changed.
    pub fn heard(&self, heard: Heard) {
        let mut known = self.lock();
        if known.heard.as_ref() != Some(&heard) {
            let _ = self.live.send(Observation::heard(heard.clone()));
            known.heard = Some(heard);
        }
    }

    /// The box's own hardware address on the LAN now: once the HAL listens, sent to every observing
    /// core with whom it heard when it changed.
    pub fn box_address(&self, address: Option<String>) {
        let mut known = self.lock();
        if let Some(heard) = known.heard.as_mut().filter(|heard| heard.box_address != address) {
            heard.box_address = address;
            let _ = self.live.send(Observation::heard(heard.clone()));
        }
    }

    /// What the HAL has heard on the ports so far, as its latest report says: nobody before it listens. With
    /// a phone plugged in, what every line sees too.
    /// A core asks it as it connects, before it hands any area.
    pub fn heard_so_far(&self) -> Heard {
        let known = self.lock();
        let phones = known.mobile.clone().unwrap_or_default().connections;
        let upstream = if phones.is_empty() { Vec::new() } else { known.upstream.values().cloned().collect() };
        Heard { phones, upstream, ..known.heard.clone().unwrap_or_default() }
    }

    /// The tagged frames the box drops on its served ports now: sent to every observing core when
    /// it changed.
    pub fn dropped_vlans(&self, dropped: DroppedVlans) {
        let mut known = self.lock();
        if known.dropped_vlans.as_ref() != Some(&dropped) {
            let _ = self.live.send(Observation::dropped_vlans(dropped.clone()));
            known.dropped_vlans = Some(dropped);
        }
    }

    /// The neighbours heard by LLDP on the ports now: sent to every observing core when it changed.
    pub fn lldp(&self, neighbours: LldpNeighbours) {
        let mut known = self.lock();
        if known.lldp.as_ref() != Some(&neighbours) {
            let _ = self.live.send(Observation::lldp(neighbours.clone()));
            known.lldp = Some(neighbours);
        }
    }

    /// The addresses the box holds in another DHCP server's range now (#318): sent to every observing
    /// core when they changed.
    pub fn held(&self, held: HeldAddresses) {
        let mut known = self.lock();
        if known.held.as_ref() != Some(&held) {
            let _ = self.live.send(Observation::held(held.clone()));
            known.held = Some(held);
        }
    }

    /// The DHCP servers heard on a VLAN the box uses now (#319): sent to every observing core when
    /// they changed, and each logged as it is heard or goes.
    pub fn vlan_servers(&self, servers: VlanServers) {
        let mut known = self.lock();
        let before = known.vlan_servers.as_ref().map(|s| s.servers.as_slice()).unwrap_or_default();
        if known.vlan_servers.as_ref() == Some(&servers) {
            return;
        }
        for server in servers.servers.iter().filter(|s| !before.contains(s)) {
            let VlanServer { port, vlan, hardware_address } = server;
            tracing::warn!("port {port}: {hardware_address} hands out addresses on VLAN {vlan}, a VLAN the box uses");
        }
        for server in before.iter().filter(|s| !servers.servers.contains(s)) {
            let VlanServer { port, vlan, hardware_address } = server;
            tracing::info!("port {port}: {hardware_address} no longer hands out addresses on VLAN {vlan}");
        }
        let _ = self.live.send(Observation::vlan_servers(servers.clone()));
        known.vlan_servers = Some(servers);
    }

    /// The plugins now, whole: sent to every observing core when they changed.
    pub fn plugins(&self, states: PluginStates) {
        let mut known = self.lock();
        if known.plugins.as_ref() != Some(&states) {
            let _ = self.live.send(Observation::plugins(states.clone()));
            known.plugins = Some(states);
        }
    }

    /// The phones plugged into the box now, once one was: sent to every observing core when they changed.
    pub fn mobile(&self, now: MobileConnections) {
        let mut known = self.lock();
        if known.mobile.clone().unwrap_or_default() != now {
            let _ = self.live.send(Observation::mobile(now.clone()));
            known.mobile = Some(now);
        }
    }

    /// The plugins as last reported.
    pub fn plugins_told(&self) -> Option<PluginStates> {
        self.lock().plugins.clone()
    }

    /// The HAL found an area no longer as the core handed it, and converged it back (or tried to):
    /// sent to every observing core, and logged. It is about its moment, so nothing is kept.
    pub fn drift(&self, drift: Drift) {
        let Drift { area, detail, repaired, .. } = &drift;
        if *repaired {
            tracing::warn!("drift in {area}, put back: {detail}");
        } else {
            tracing::error!("drift in {area}, not put back: {detail}");
        }
        let _ = self.live.send(Observation::drift(drift));
    }

    /// FreeRADIUS accepted a request: sent to every observing core, and logged. It is about its
    /// moment, so nothing is kept.
    pub fn radius(&self, request: RadiusRequest) {
        let RadiusRequest { client, hardware_address, port, port_id, .. } = &request;
        tracing::info!("RADIUS: {client} asked for {hardware_address} (port {port:?}, {port_id:?})");
        let _ = self.live.send(Observation::radius(request));
    }

    /// The HAL has read the neighbour table once, and told each hardware address on the LAN.
    pub fn read_neighbours(&self) {
        self.read_neighbours.send_replace(true);
    }

    /// The stream for a core that starts observing now: first what the HAL knows (each device's
    /// lease, each hardware address on the LAN, the name each device announced, each port with a lease
    /// upstream or listened on, what it heard on the ports, once it listens, what each port runs at, the
    /// tagged frames it drops, the neighbours it hears by LLDP, the plugins, and the phones plugged in), then each new thing it
    /// sees, and each reading of the clock from `clock` (subscribed by the caller, so a reading is heard
    /// only by those observing then). It ends when the core falls behind either, or when the HAL ends it
    /// ([`Observations::end`]): the core then observes again.
    pub async fn observe(&self, clock: broadcast::Receiver<ClockReading>) -> BoxStream<'static, Observation> {
        let mut ended = self.ended.subscribe();
        let (mut looked, mut read) = (self.looked.subscribe(), self.read_leases.subscribe());
        let mut neighbours = self.read_neighbours.subscribe();
        let first_look = async {
            let _ = looked.wait_for(|looked| *looked).await;
            let _ = read.wait_for(|read| *read).await;
            let _ = neighbours.wait_for(|read| *read).await;
        };
        let _ = tokio::time::timeout(FIRST_LOOK_WITHIN, first_look).await;
        // Under the lock, so that a report sent meanwhile is heard exactly once.
        let known = self.lock();
        let leases = known.leases.values().cloned().map(Observation::lease);
        let online = known.online.values().cloned().map(Observation::presence);
        let announced = known.announced.values().cloned().map(Observation::announced);
        let upstream =
            known.upstream.values().filter(|u| u.lease.is_some() || u.listened).cloned().map(Observation::upstream);
        let heard = known.heard.clone().map(Observation::heard);
        let speeds = known.speeds.values().cloned().map(Observation::port_speed);
        let dropped = known.dropped_vlans.clone().map(Observation::dropped_vlans);
        let lldp = known.lldp.clone().map(Observation::lldp);
        let held = known.held.clone().map(Observation::held);
        let vlan_servers = known.vlan_servers.clone().map(Observation::vlan_servers);
        let plugins = known.plugins.clone().map(Observation::plugins);
        let mobile = known.mobile.clone().map(Observation::mobile);
        let first: Vec<Observation> = leases
            .chain(online)
            .chain(announced)
            .chain(upstream)
            .chain(heard)
            .chain(speeds)
            .chain(dropped)
            .chain(lldp)
            .chain(held)
            .chain(vlan_servers)
            .chain(mobile)
            .chain(plugins)
            .collect();
        let known_then_live = futures_util::stream::iter(first).chain(live_until_behind(self.live.subscribe()));
        drop(known);
        let readings = live_until_behind(clock).map(Observation::clock);
        // Either part ending ends the whole stream, so a core that missed something observes again.
        let end = || futures_util::stream::once(std::future::ready(None));
        futures_util::stream::select(known_then_live.map(Some).chain(end()), readings.map(Some).chain(end()))
            .take_while(|observation| std::future::ready(observation.is_some()))
            .filter_map(std::future::ready)
            .take_until(async move {
                let _ = ended.changed().await;
            })
            .boxed()
    }

    /// Ends the stream of every core observing now, so that it connects again.
    pub fn end(&self) {
        self.ended.send_replace(());
    }

    fn lock(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Whether `then` is at most `within` before `now` (and not after it).
fn within(then: Time, now: Time, within: Duration) -> bool {
    let since = now.0.duration_since(then.0);
    !since.is_negative() && since.unsigned_abs() <= within
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{ClockReading, Time, UpstreamLease};

    use super::*;

    /// A clock that sends no reading, and stays, as the HAL's does.
    fn no_clock() -> broadcast::Receiver<ClockReading> {
        let (clock, readings) = broadcast::channel(1);
        std::mem::forget(clock);
        readings
    }

    fn presence(n: u8, online: bool) -> Presence {
        let hardware_address = format!("02:00:00:00:00:{n:02x}");
        match online {
            true => Presence::online(hardware_address, Some(format!("192.168.37.{n}"))),
            false => Presence::offline(hardware_address),
        }
    }

    /// Observations that have looked at everything once, with nothing to tell.
    fn looked() -> Observations {
        let observations = Observations::default();
        observations.upstreams(vec![]);
        observations.leases_in_file(vec![]);
        observations.read_neighbours();
        observations
    }

    #[tokio::test]
    async fn a_core_that_falls_behind_sees_its_stream_end_so_it_observes_again() {
        let observations = looked();
        let mut stream = observations.observe(no_clock()).await;

        // More than the HAL keeps for a slow observer, with nobody reading: a device that went
        // offline among them would be lost.
        for n in 0..300 {
            observations.presence(presence(1, n % 2 == 0));
        }

        assert_eq!(stream.next().await, None);
    }

    #[tokio::test]
    async fn every_core_observing_sees_its_stream_end_when_the_hal_ends_them_and_may_observe_again() {
        let observations = looked();
        let mut stream = observations.observe(no_clock()).await;

        observations.end();

        assert_eq!(stream.next().await, None);
        let mut again = observations.observe(no_clock()).await;
        observations.presence(presence(1, true));
        assert_eq!(again.next().await, Some(Observation::presence(presence(1, true))));
    }

    #[tokio::test]
    async fn a_core_that_falls_behind_the_clocks_readings_sees_its_stream_end_too() {
        let observations = looked();
        let (clock, readings) = broadcast::channel(2);
        let mut stream = observations.observe(readings).await;

        // A missed reading may be the alarm that wakes the core.
        for hours in 1..=3 {
            let reading =
                ClockReading::new("2030-01-01T00:00:00Z".parse().unwrap(), jiff::SignedDuration::from_hours(hours));
            clock.send(reading).unwrap();
        }

        assert_eq!(stream.next().await, None);
    }

    #[tokio::test]
    async fn a_core_hears_the_name_each_device_last_announced_and_each_new_one_once() {
        let observations = looked();
        let named =
            |name: &str| Announced { hardware_address: "02:00:00:00:00:01".into(), name: name.into(), kind: None };
        observations.announced(named("Living Room"));

        let mut stream = observations.observe(no_clock()).await;
        observations.announced(named("Living Room"));
        observations.announced(named("Loft"));

        assert_eq!(stream.next().await, Some(Observation::announced(named("Living Room"))));
        assert_eq!(stream.next().await, Some(Observation::announced(named("Loft"))));
    }

    #[test]
    fn the_device_at_an_address_is_the_one_that_answers_there_before_the_one_with_its_lease() {
        let observations = looked();
        let at = "192.168.37.10".parse().unwrap();
        assert_eq!(observations.device_at(at), None);

        observations.leased(lease(1, "192.168.37.10"), true, None, time("12:00:00"));
        assert_eq!(observations.device_at(at).as_deref(), Some("02:00:00:00:00:01"));
        observations.presence(Presence::online("02:00:00:00:00:02", Some("192.168.37.10".into())));
        assert_eq!(observations.device_at(at).as_deref(), Some("02:00:00:00:00:02"));
    }

    #[tokio::test]
    async fn a_core_hears_the_clocks_readings_beside_what_the_hal_sees() {
        let observations = looked();
        let (clock, readings) = broadcast::channel(2);
        let mut stream = observations.observe(readings).await;
        let reading = ClockReading::new("2030-01-01T00:00:00Z".parse().unwrap(), jiff::SignedDuration::from_hours(1));

        clock.send(reading.clone()).unwrap();
        observations.presence(presence(1, true));

        let mut heard = vec![stream.next().await, stream.next().await];
        heard.sort_by_key(|o| o.as_ref().is_some_and(|o| o.clock.is_none()));
        assert_eq!(heard, vec![Some(Observation::clock(reading)), Some(Observation::presence(presence(1, true)))]);
    }

    fn leased(port: u32) -> Upstream {
        let lease = UpstreamLease {
            address: "198.51.100.150".into(),
            gateway: Some("198.51.100.1".into()),
            obtained: Time("2030-01-01T10:00:00Z".parse().unwrap()),
            internet: false,
            reached_internet: None,
            server_hardware_address: None,
        };
        Upstream { port, lease: Some(lease), listened: true }
    }

    fn lease(n: u8, ip_address: &str) -> Lease {
        Lease {
            hardware_address: format!("02:00:00:00:00:{n:02x}"),
            ip_address: ip_address.into(),
            hostname: Some(format!("device-{n}")),
            granted: None,
            asked_again: false,
            client: None,
        }
    }

    /// `lease`, in the lease file, ending at `ends`.
    fn held(n: u8, ip_address: &str, ends: i64) -> Held {
        Held { lease: lease(n, ip_address), ends }
    }

    /// `lease`, granted at `at` (a time on 2030-01-07).
    fn granted(n: u8, ip_address: &str, at: &str) -> Lease {
        Lease { granted: Some(time(at)), ..lease(n, ip_address) }
    }

    fn time(at: &str) -> Time {
        Time(format!("2030-01-07T{at}Z").parse().unwrap())
    }

    #[tokio::test]
    async fn a_core_that_starts_observing_hears_each_lease_first_then_only_what_changes() {
        let observations = Observations::default();
        observations.leases_in_file(vec![]);
        observations.read_neighbours();
        observations.upstreams(vec![leased(1), Upstream { port: 2, lease: None, listened: false }]);

        let mut stream = observations.observe(no_clock()).await;
        observations.upstreams(vec![leased(1), Upstream { port: 2, lease: None, listened: false }]);
        observations.upstreams(vec![
            Upstream { port: 1, lease: None, listened: true },
            Upstream { port: 2, lease: None, listened: false },
        ]);

        assert_eq!(stream.next().await, Some(Observation::upstream(leased(1))));
        assert_eq!(stream.next().await, Some(Observation::upstream(Upstream { port: 1, lease: None, listened: true })));
    }

    #[tokio::test]
    async fn a_core_that_starts_observing_hears_first_each_port_listened_on_with_no_lease_too() {
        let observations = Observations::default();
        observations.leases_in_file(vec![]);
        observations.read_neighbours();
        let quiet = Upstream { port: 2, lease: None, listened: true };
        observations.upstreams(vec![Upstream { port: 1, lease: None, listened: false }, quiet.clone()]);

        let mut stream = observations.observe(no_clock()).await;
        observations.upstreams(vec![leased(1)]);

        assert_eq!(stream.next().await, Some(Observation::upstream(quiet)), "port 2 can be served");
        assert_eq!(stream.next().await, Some(Observation::upstream(leased(1))));
    }

    #[tokio::test(start_paused = true)]
    async fn a_core_waits_for_the_first_look_but_not_for_ever() {
        let observations = Observations::default();

        let mut stream = observations.observe(no_clock()).await;
        observations.upstreams(vec![leased(3)]);

        assert_eq!(stream.next().await, Some(Observation::upstream(leased(3))));
    }

    #[tokio::test]
    async fn a_core_that_starts_observing_hears_every_devices_lease_first_as_held_then_each_renewal_granted() {
        let observations = Observations::default();
        observations.upstreams(vec![]);
        observations.read_neighbours();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000), held(2, "192.168.37.11", 1_000)]);
        observations.leased(lease(3, "192.168.37.12"), true, Some(1_100), time("12:00:00"));
        observations.lease_ended("02:00:00:00:00:02");

        let mut stream = observations.observe(no_clock()).await;
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_120), time("12:01:00"));

        assert_eq!(stream.next().await, Some(Observation::lease(lease(1, "192.168.37.10"))));
        assert_eq!(stream.next().await, Some(Observation::lease(lease(3, "192.168.37.12"))), "held, by now");
        assert_eq!(
            stream.next().await,
            Some(Observation::lease(granted(1, "192.168.37.10", "12:01:00"))),
            "renewed: its end moved later"
        );
    }

    #[tokio::test]
    async fn a_lease_dnsmasq_tells_again_as_it_starts_or_reloads_is_no_renewal() {
        let observations = looked();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000)]);
        observations.leased(lease(2, "192.168.37.11"), true, Some(1_100), time("12:00:00"));
        let mut stream = observations.observe(no_clock()).await;
        let _known_first = (stream.next().await, stream.next().await);

        // A hand-over restarts dnsmasq, or has it read its hosts again: it tells every lease again,
        // each ending where it did.
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_000), time("12:00:30"));
        observations.leased(lease(2, "192.168.37.11"), false, Some(1_100), time("12:00:30"));
        observations.leased(lease(2, "192.168.37.11"), false, Some(1_100), time("12:00:31"));
        // Told again with something new (another host name), it is told as held.
        let renamed = Lease { hostname: Some("renamed".into()), ..lease(1, "192.168.37.10") };
        observations.leased(renamed.clone(), false, Some(1_000), time("12:00:32"));
        observations.leased(lease(2, "192.168.37.11"), false, Some(1_220), time("12:01:00"));

        assert_eq!(stream.next().await, Some(Observation::lease(renamed)), "nothing of the leases told again");
        assert_eq!(stream.next().await, Some(Observation::lease(granted(2, "192.168.37.11", "12:01:00"))));
    }

    /// `granted`, by a device that asked again for an address.
    fn asked(n: u8, ip_address: &str, at: &str) -> Lease {
        Lease { asked_again: true, ..granted(n, ip_address, at) }
    }

    fn windows() -> DhcpClient {
        DhcpClient {
            vendor_class: Some("MSFT 5.0".into()),
            parameter_request_list: vec![1, 3, 6, 15, 31, 33, 43, 44, 46, 47, 119, 121, 249, 252],
        }
    }

    #[tokio::test]
    async fn a_lease_carries_what_the_devices_dhcp_client_sent_as_it_asked() {
        let observations = looked();
        let mut stream = observations.observe(no_clock()).await;

        observations.client_sent("02:00:00:00:00:01", windows(), time("12:00:00"));
        observations.leased(lease(1, "192.168.37.10"), true, Some(1_000), time("12:00:01"));
        // A renewal that sends neither tells nothing new.
        observations.client_sent("02:00:00:00:00:01", DhcpClient::default(), time("12:01:00"));
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_100), time("12:01:01"));

        let with_it = |at| Lease { client: Some(windows()), ..granted(1, "192.168.37.10", at) };
        assert_eq!(stream.next().await, Some(Observation::lease(with_it("12:00:01"))));
        assert_eq!(stream.next().await, Some(Observation::lease(with_it("12:01:01"))));
    }

    #[tokio::test]
    async fn a_lease_held_already_is_told_again_once_with_what_the_client_sent_when_the_hal_first_hears_it_ask() {
        let observations = looked();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000)]);
        let mut stream = observations.observe(no_clock()).await;
        let _known_first = stream.next().await;

        // It renews: the HAL hears the request, then dnsmasq's signal.
        observations.client_sent("02:00:00:00:00:01", windows(), time("12:00:00"));
        observations.client_sent("02:00:00:00:00:01", windows(), time("12:00:00"));
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_100), time("12:00:01"));
        // The lease file read again says nothing new.
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_100)]);
        observations.presence(presence(9, true));

        let held_with_it = Lease { client: Some(windows()), ..lease(1, "192.168.37.10") };
        assert_eq!(stream.next().await, Some(Observation::lease(held_with_it)));
        let granted_with_it = Lease { client: Some(windows()), ..granted(1, "192.168.37.10", "12:00:01") };
        assert_eq!(stream.next().await, Some(Observation::lease(granted_with_it)));
        assert_eq!(stream.next().await, Some(Observation::presence(presence(9, true))), "nothing in between");
    }

    #[tokio::test]
    async fn what_a_client_sent_is_forgotten_when_it_got_no_lease_soon_after() {
        let observations = looked();
        let mut stream = observations.observe(no_clock()).await;

        observations.client_sent("02:00:00:00:00:01", windows(), time("12:00:00"));
        // Another device asks a minute later, which tidies up.
        observations.client_sent("02:00:00:00:00:02", windows(), time("12:01:00"));
        observations.leased(lease(1, "192.168.37.10"), true, Some(1_000), time("12:01:01"));

        assert_eq!(stream.next().await, Some(Observation::lease(granted(1, "192.168.37.10", "12:01:01"))));
    }

    #[tokio::test]
    async fn a_lease_granted_to_a_device_heard_asking_again_is_told_as_asked_again_and_a_renewal_is_not() {
        let observations = looked();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000), held(2, "192.168.37.11", 1_000)]);
        let mut stream = observations.observe(no_clock()).await;
        let _known_first = (stream.next().await, stream.next().await);

        // Plugged in again, device 1 asks again, heard on the port and on the bridge, and gets the
        // address it had; device 2 renews.
        observations.asked_again("02:00:00:00:00:01", 7, time("12:00:00"));
        observations.asked_again("02:00:00:00:00:01", 7, time("12:00:00"));
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_100), time("12:00:01"));
        observations.leased(lease(2, "192.168.37.11"), false, Some(1_100), time("12:00:02"));
        // Its next renewal is one, and so is a lease granted long after it last asked.
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_200), time("12:02:00"));
        observations.asked_again("02:00:00:00:00:02", 8, time("12:03:00"));
        observations.leased(lease(2, "192.168.37.11"), false, Some(1_300), time("12:03:31"));

        assert_eq!(stream.next().await, Some(Observation::lease(asked(1, "192.168.37.10", "12:00:01"))));
        assert_eq!(stream.next().await, Some(Observation::lease(granted(2, "192.168.37.11", "12:00:02"))));
        assert_eq!(stream.next().await, Some(Observation::lease(granted(1, "192.168.37.10", "12:02:00"))));
        assert_eq!(stream.next().await, Some(Observation::lease(granted(2, "192.168.37.11", "12:03:31"))));
    }

    #[tokio::test]
    async fn a_device_heard_asking_again_just_after_dnsmasq_granted_its_lease_has_that_lease_told_again_as_asked() {
        let observations = looked();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000)]);
        let mut stream = observations.observe(no_clock()).await;
        let _known_first = stream.next().await;

        observations.leased(lease(1, "192.168.37.10"), false, Some(1_100), time("12:00:00"));
        observations.asked_again("02:00:00:00:00:01", 7, time("12:00:01"));
        observations.asked_again("02:00:00:00:00:01", 7, time("12:00:01"));
        // Renewed a minute on, it renews.
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_160), time("12:01:00"));

        assert_eq!(stream.next().await, Some(Observation::lease(granted(1, "192.168.37.10", "12:00:00"))));
        assert_eq!(stream.next().await, Some(Observation::lease(asked(1, "192.168.37.10", "12:00:00"))), "once");
        assert_eq!(stream.next().await, Some(Observation::lease(granted(1, "192.168.37.10", "12:01:00"))));
    }

    #[tokio::test]
    async fn a_device_that_asks_again_seconds_after_it_last_did_is_told_as_asked_again_twice() {
        let observations = looked();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000)]);
        let mut stream = observations.observe(no_clock()).await;
        let _known_first = stream.next().await;

        // It asks, from scratch, and its request taking the offer is heard just after the lease.
        observations.asked_again("02:00:00:00:00:01", 7, time("12:00:00"));
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_100), time("12:00:01"));
        observations.asked_again("02:00:00:00:00:01", 7, time("12:00:01"));
        // Moved on at once, it asks again, in another transaction.
        observations.asked_again("02:00:00:00:00:01", 9, time("12:00:03"));
        observations.leased(lease(1, "192.168.37.10"), false, Some(1_103), time("12:00:04"));

        assert_eq!(stream.next().await, Some(Observation::lease(asked(1, "192.168.37.10", "12:00:01"))));
        assert_eq!(stream.next().await, Some(Observation::lease(asked(1, "192.168.37.10", "12:00:04"))));
    }

    #[tokio::test]
    async fn reading_the_lease_file_again_tells_only_what_is_new_and_forgets_what_it_no_longer_has() {
        let observations = Observations::default();
        observations.upstreams(vec![]);
        observations.read_neighbours();
        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000), held(2, "192.168.37.11", 1_000)]);
        let mut stream = observations.observe(no_clock()).await;
        let _known_first = (stream.next().await, stream.next().await);

        observations.leases_in_file(vec![held(1, "192.168.37.10", 1_000), held(3, "192.168.37.12", 1_000)]);
        let mut later = observations.observe(no_clock()).await;

        assert_eq!(stream.next().await, Some(Observation::lease(lease(3, "192.168.37.12"))));
        assert_eq!(later.next().await, Some(Observation::lease(lease(1, "192.168.37.10"))));
        assert_eq!(later.next().await, Some(Observation::lease(lease(3, "192.168.37.12"))));
    }

    #[tokio::test]
    async fn a_core_that_starts_observing_hears_whos_online_first_then_each_change_once() {
        let observations = Observations::default();
        observations.upstreams(vec![]);
        observations.leases_in_file(vec![]);
        observations.presence(presence(1, true));
        observations.presence(presence(2, true));
        observations.presence(presence(2, false));
        observations.read_neighbours();

        let mut stream = observations.observe(no_clock()).await;
        observations.presence(presence(1, true));
        observations.presence(presence(1, false));

        assert_eq!(stream.next().await, Some(Observation::presence(presence(1, true))));
        assert_eq!(stream.next().await, Some(Observation::presence(presence(1, false))), "told once");
    }

    #[tokio::test]
    async fn a_device_heard_at_another_address_while_online_is_told_again() {
        let observations = looked();
        observations.presence(presence(1, true));
        let mut stream = observations.observe(no_clock()).await;

        let elsewhere = Presence::online("02:00:00:00:00:01", Some("192.168.37.99".into()));
        observations.presence(elsewhere.clone());
        observations.presence(elsewhere.clone());

        assert_eq!(stream.next().await, Some(Observation::presence(presence(1, true))));
        assert_eq!(stream.next().await, Some(Observation::presence(elsewhere)), "told once");
    }

    #[tokio::test]
    async fn a_device_heard_on_another_vlan_while_online_is_told_again() {
        let observations = looked();
        observations.presence(presence(1, true));
        let mut stream = observations.observe(no_clock()).await;

        let on_99 = presence(1, true).on_vlan(Some(99));
        observations.presence(on_99.clone());
        observations.presence(on_99.clone());

        assert_eq!(stream.next().await, Some(Observation::presence(presence(1, true))));
        assert_eq!(stream.next().await, Some(Observation::presence(on_99)), "told once");
    }
}
