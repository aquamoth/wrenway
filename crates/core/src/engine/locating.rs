//! Locating who is behind which port of a switch with no forwarding table to read (#221,
//! [`crate::locating`]): after each reading of them all, a burst toward each address heard on a box
//! port where such a switch is, that isn't located yet or may have moved, while every such switch on
//! that port has its counters watched. One burst at a time, under `bursting`; none while an adoption
//! runs, since its own traffic crosses the same ports.

use std::time::Duration;

use super::{
    readings::{Via, fill_located},
    *,
};
use crate::{
    adoption::{Driver, Watch},
    locating::{Counters, Located, StoodOut, Target, Toward, Traffic, Udp},
};

/// How many bursts toward one address, when one switch couldn't tell where it went: the first may be
/// flooded out of every port by a switch that hadn't learned it yet, and it learns it from the answer.
const TRIES: usize = 2;

/// A switch whose counters are watched, and its uplink, where its reading tells it.
struct Watched {
    id: InfrastructureId,
    watch: Box<dyn Watch>,
    uplink: Option<u32>,
}

impl Engine {
    /// From now on a burst's datagrams are sent with `traffic`, not from the core's own socket: a
    /// test's, which tells its fake switches. Only the first naming counts.
    pub fn sends_bursts_with(&self, traffic: Arc<dyn Traffic>) {
        let _ = self.traffic.set(traffic);
    }

    pub(super) fn located(&self) -> MutexGuard<'_, Located> {
        lock(&self.located)
    }

    /// Locates each address heard behind a switch read over its own channel that may have moved, and
    /// puts what it located into the readings (#221). Nothing while no driver reads a switch so, or an
    /// adoption runs.
    pub(super) async fn locate(&self) -> Result<(), Error> {
        if self.drivers.get().is_none() || self.adoptions().running.is_some() {
            return Ok(());
        }
        let (state, infrastructure, devices) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?, store.seen_devices()?)
        };
        let heard: Vec<wrenway_hal::HeardAddress> = self.ports().as_ref().map(Ports::heard).unwrap_or_default();
        let port_of =
            |address: &str| heard.iter().find(|h| h.hardware_address.eq_ignore_ascii_case(address)).map(|h| h.port);
        let online = self.online().clone();
        let at_factory = self.adoptions().at_factory.clone();
        // A switch whose own forwarding table was read (#214) tells who is behind it: none is watched.
        let uplinks: BTreeMap<InfrastructureId, Option<u32>> = self
            .readings()
            .items
            .iter()
            .filter(|(_, r)| !r.forwarding_table)
            .map(|(id, r)| (id.clone(), r.uplink))
            .collect();

        // The driver-managed devices read since, by the box port they are on: only drivers that
        // support counter-burst locating return a Watch handle.
        let found: Vec<&SeenInfrastructure> = infrastructure
            .iter()
            .filter(|seen| !derive::forgot_infrastructure(&state, seen) && !derive::black_holed(&state, seen))
            .collect();
        let mut observers: BTreeMap<Option<u32>, Vec<(&SeenInfrastructure, Via)>> = BTreeMap::new();
        for seen in &found {
            if !uplinks.contains_key(&seen.id) {
                continue;
            }
            let communities = super::readings::communities_for(&state, seen);
            let via = self.via(&state, seen, &communities);
            if let (Via::Driver(_), Some(port)) = (&via, port_of(&seen.hardware_address)) {
                observers.entry(port).or_default().push((seen, via));
            }
        }
        let watching: BTreeSet<InfrastructureId> =
            observers.values().flatten().map(|(seen, _)| seen.id.clone()).collect();
        self.located().keep_only(&watching);
        if watching.is_empty() {
            return Ok(());
        }

        for (port, on) in observers {
            // Everyone heard on that port that a burst can reach: a switch at its factory address
            // through the relay, anything else online at its address.
            let targets: Vec<Target> = heard
                .iter()
                .filter(|h| h.port == port)
                .filter_map(|h| {
                    let address = h.hardware_address.to_ascii_lowercase();
                    let toward = match found.iter().find(|s| s.hardware_address.eq_ignore_ascii_case(&address)) {
                        Some(_) if at_factory.contains_key(&address) => Toward::Relayed(at_factory[&address]),
                        Some(seen) => Toward::Address(seen.address().filter(|_| online.contains(&address))?),
                        None => {
                            let device = devices.iter().find(|d| {
                                d.hardware_addresses.last().is_some_and(|a| a.eq_ignore_ascii_case(&address))
                            })?;
                            let ip = device.ip_address.as_deref()?.parse().ok()?;
                            Toward::Address(online.contains(&address).then_some(ip)?)
                        }
                    };
                    Some(Target { hardware_address: address, toward })
                })
                .collect();
            let mut watched = Vec::new();
            for (seen, via) in on {
                let Via::Driver(via) = via else { continue };
                match self.watch(seen, &via).await {
                    Some(watch) => watched.push(Watched {
                        id: seen.id.clone(),
                        watch,
                        uplink: uplinks.get(&seen.id).copied().flatten(),
                    }),
                    None => tracing::debug!("device {}'s counters aren't watched: nothing is located on it", seen.id),
                }
            }
            let mut carriers = BTreeMap::new();
            for w in &mut watched {
                if let Ok(counters) = w.watch.counters().await {
                    carriers.insert(w.id.clone(), counters.carrier);
                }
            }
            watched.retain(|w| carriers.contains_key(&w.id));
            let (due, changed) = {
                let located = self.located();
                let (due, changed) = located.due(&targets, &carriers);
                (due.into_iter().cloned().collect::<Vec<Target>>(), changed)
            };
            if due.is_empty() || watched.is_empty() {
                continue;
            }
            let place = port.map_or("the box's Wi-Fi".to_string(), |port| format!("port {port}"));
            tracing::info!("locating {} on {place}: a burst toward each", due.len());
            let mut complete = true;
            for target in &due {
                if self.adoptions().running.is_some() {
                    return Ok(());
                }
                let mut on = BTreeMap::new();
                for _ in 0..TRIES {
                    on = self.burst(&mut watched, target).await;
                    if !on.values().any(|stood| *stood == StoodOut::Unclear) {
                        break;
                    }
                }
                complete &= on.len() == watched.len();
                let ports: BTreeMap<InfrastructureId, Option<u32>> = on
                    .into_iter()
                    .map(|(id, stood)| (id, if let StoodOut::Port(p) = stood { Some(p) } else { None }))
                    .collect();
                for (id, port) in &ports {
                    match port {
                        Some(port) => {
                            tracing::info!("{} is behind port {port} of switch {id}", target.hardware_address)
                        }
                        None => tracing::debug!("{} isn't behind a port of switch {id}", target.hardware_address),
                    }
                }
                self.located().record(&target.hardware_address, &ports, changed);
            }
            if complete {
                self.located().settle(carriers);
            }
        }
        self.put_located().await
    }

    /// A session that reads `seen`'s counters, over the first of `via`'s ways that supports it.
    async fn watch(&self, seen: &SeenInfrastructure, via: &super::readings::DriverVia) -> Option<Box<dyn Watch>> {
        for way in &via.ways {
            let Ok(Some(reach)) = self.reach_by(&seen.hardware_address.to_ascii_lowercase(), seen.address(), way).await
            else {
                continue;
            };
            if let Ok(Some(watch)) = via.driver.watch(&reach, &way.creds).await {
                return Some(watch);
            }
        }
        None
    }

    /// One burst toward `target`, under `bursting`, `watched`'s counters read before it, after it, and
    /// after a quiet window as long: where it went on each that could be read throughout.
    async fn burst(&self, watched: &mut [Watched], target: &Target) -> BTreeMap<InfrastructureId, StoodOut> {
        let _burst = self.bursting.write().await;
        let before = read_all(watched).await;
        let started = tokio::time::Instant::now();
        match &target.toward {
            Toward::Relayed(probe) => {
                let driver = self.driver_toward(&target.hardware_address);
                match (driver, self.relay_to(&target.hardware_address, probe.address, probe.port).await) {
                    (Some(driver), Ok(connector)) => {
                        let pin = self.adoptions().pins.get(&target.hardware_address).cloned();
                        driver.burst(&crate::adoption::Reach { at: probe.address, connector, pin }).await;
                    }
                    (_, Err(e)) => tracing::debug!("no burst toward {}: {e}", target.hardware_address),
                    (None, _) => {}
                }
            }
            Toward::Address(address) => {
                let traffic: Arc<dyn Traffic> = self.traffic.get().cloned().unwrap_or_else(|| Arc::new(Udp));
                traffic.send(*address, &target.hardware_address).await;
            }
        }
        let took = started.elapsed().max(Duration::from_millis(100));
        let after = read_all(watched).await;
        tokio::time::sleep(took).await;
        let quiet = read_all(watched).await;
        watched
            .iter()
            .filter_map(|w| {
                let read = |all: &BTreeMap<InfrastructureId, Counters>| all.get(&w.id).cloned();
                let (before, after, quiet) = (read(&before)?, read(&after)?, read(&quiet)?);
                Some((w.id.clone(), crate::locating::located(&before, &after, &quiet, w.uplink)))
            })
            .collect()
    }

    /// The driver of the switch found at `hardware_address`, by its model.
    fn driver_toward(&self, hardware_address: &str) -> Option<Arc<dyn Driver>> {
        let seen = self.store().seen_infrastructure().ok()?;
        let seen = seen.iter().find(|s| s.hardware_address.eq_ignore_ascii_case(hardware_address))?;
        self.driver_for(seen.model.as_deref()).map(|(_, _, driver)| driver)
    }

    /// Puts what was located into the readings, hands the HAL what follows and tells clients what the
    /// wiring changed with it.
    async fn put_located(&self) -> Result<(), Error> {
        let located = self.located().clone();
        let mut conn = self.connection.lock().await;
        let before = self.shown()?;
        fill_located(&mut self.readings(), &located);
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce_all(before.changes(self.shown()?));
        Ok(())
    }
}

/// Each of `watched`'s counters, read one after another; one that can't be read is left out.
async fn read_all(watched: &mut [Watched]) -> BTreeMap<InfrastructureId, Counters> {
    let mut all = BTreeMap::new();
    for w in watched.iter_mut() {
        if let Ok(counters) = w.watch.counters().await {
            all.insert(w.id.clone(), counters);
        }
    }
    all
}
