//! Reading a switch or an access point every few seconds while a page watches it (#340): its
//! ports' links, PoE and byte counters alone, so that its sheet shows each port's traffic as it is.
//! The appliance is watched the same way (#344): its own ports' byte counters are the HAL's
//! ([`wrenway_hal::Hal::port_counters`]), read every [`WATCH_EVERY`] while a page watches it, and
//! with every reading of the switches and access points ([`Engine::read_box_traffic`]).
//!
//! A page that shows one says so ([`Engine::watch_item`]), and again every 10 seconds or so while it
//! does: each says it for [`WATCH_LASTS`]. While any page does, the item is read every
//! [`WATCH_EVERY`] ([`Engine::keep_watching`]) with its driver's light read
//! ([`crate::adoption::Driver::read_ports`]) or, for a driverless one, over SNMP
//! ([`crate::snmp::SnmpReader::read_ports`]). Nothing else is read faster, and nothing is once no
//! page watches.
//!
//! A watched read is light: when only the traffic changed, it changes that item's reading alone and
//! tells clients the item as it is now. The HAL is handed nothing, the adopted switches aren't set to
//! the plan again, and nothing is stored. A link or PoE that changed goes the way of every reading
//! ([`Engine::read_item`]): it is rare, and it may move the wiring. Two reads of one item never
//! overlap: a watched read skips while another read of it runs, or a burst whose counters are
//! watched (#221), and one that doesn't answer within [`WATCHED_READ_WITHIN`] is given up on: what
//! it told last stands, until its next reading.

use std::time::Duration;

use super::{
    readings::{Reads, Via},
    *,
};
use crate::readings::PortsReading;

/// How often an item a page watches is read.
pub const WATCH_EVERY: Duration = Duration::from_secs(3);

/// How long a page's word that it watches an item lasts: it says it again every 10 seconds or so.
pub const WATCH_LASTS: Duration = Duration::from_secs(15);

/// How long a watched read is waited for: one that doesn't answer is given up on, and read again at
/// the next turn.
pub const WATCHED_READ_WITHIN: Duration = Duration::from_secs(5);

impl Engine {
    /// A page watches the switch, access point or appliance `id` (#340, #344): it is read every few
    /// seconds from now until [`WATCH_LASTS`] after the last time a page said so. Refused for an item
    /// that isn't there; an inferred switch is taken, and read no faster.
    pub fn watch_item(&self, id: &InfrastructureId) -> Result<(), Error> {
        self.infrastructure_item(id)?;
        let new = lock(&self.watched).insert(id.clone(), tokio::time::Instant::now()).is_none();
        if new {
            self.watch_soon.notify_one();
            // Its ports' live charts go by the counting (#386).
            if *id == crate::wiring::appliance() {
                self.count_soon.notify_one();
            }
        }
        Ok(())
    }

    /// Reads each item a page watches every `every`, for as long as the core runs, at once when a
    /// page starts watching one; a page's word lasts `lasts`.
    pub async fn keep_watching(self: Arc<Self>, every: Duration, lasts: Duration) {
        loop {
            let watched: Vec<InfrastructureId> = {
                let mut watched = lock(&self.watched);
                watched.retain(|_, said| said.elapsed() < lasts);
                watched.keys().cloned().collect()
            };
            for id in watched {
                let engine = self.clone();
                // A task each, so one that doesn't answer holds up none of the others, nor the turns.
                tokio::spawn(async move {
                    let read = match id == crate::wiring::appliance() {
                        true => engine.read_box_traffic().await,
                        false => engine.read_watched(&id).await,
                    };
                    if let Err(e) = read {
                        tracing::warn!("item {id}, which a page watches, couldn't be read: {e}");
                    }
                });
            }
            tokio::select! {
                () = tokio::time::sleep(every) => {}
                () = self.watch_soon.notified() => {}
            }
        }
    }

    /// Reads the ports of `id`, which a page watches, unless another read of it, or a burst, runs.
    async fn read_watched(&self, id: &InfrastructureId) -> Result<(), Error> {
        let one = self.one_at_a_time(id);
        let Ok(_one) = one.try_lock() else { return Ok(()) };
        let reads = {
            let store = self.store();
            let state = store.state()?;
            let seen = store.seen_infrastructure()?.into_iter().find(|seen| {
                seen.id == *id && !derive::forgot_infrastructure(&state, seen) && !derive::black_holed(&state, seen)
            });
            match seen {
                Some(seen) => self.reads(&state, &seen),
                None => return Ok(()),
            }
        };
        let started = tokio::time::Instant::now();
        let ports = {
            // Its traffic would be counted in the burst's. Watched reads of other items share it: one
            // that held it alone would leave every other watched item unread.
            let Ok(_burst) = self.bursting.try_read() else { return Ok(()) };
            // One that doesn't answer now keeps what it told last, as at its scheduled reading.
            match tokio::time::timeout(WATCHED_READ_WITHIN, self.read_ports(&reads)).await {
                Ok(Some(ports)) => ports,
                Ok(None) | Err(_) => return Ok(()),
            }
        };
        let ended = tokio::time::Instant::now();
        let moved = {
            let _conn = self.connection.lock().await;
            let before = self.shown()?;
            let mut carried = None;
            let moved = {
                let mut readings = self.readings();
                match readings.items.get_mut(id) {
                    Some(reading) => {
                        // So its reading tells its counters as they are now.
                        reading.octets = ports.octets.clone();
                        let moved = changed(reading, &ports);
                        let at = ports.octets_at.unwrap_or(ended);
                        carried = readings.note_traffic(id, Some((at, &ports.octets, &ports.ports[..])));
                        moved
                    }
                    // Not read yet: what it tells is read the usual way.
                    None => true,
                }
            };
            if let Some(carried) = carried {
                self.note_ports(id, carried);
            }
            if !moved {
                self.announce_all(before.changes(self.shown()?));
            }
            tracing::debug!(
                "item {id}, which a page watches, read in {:?}, told in {:?}",
                ended - started,
                ended.elapsed()
            );
            moved
        };
        if moved {
            drop(_one);
            self.read_item(id).await?;
        }
        Ok(())
    }

    /// Reads the byte counters of the box's own ports from the HAL (#344), for their traffic, and tells
    /// clients the appliance as it is now. While no HAL is connected, or it doesn't answer within
    /// [`WATCHED_READ_WITHIN`], its ports tell no traffic until two readings again.
    pub(super) async fn read_box_traffic(&self) -> Result<(), Error> {
        let hal = self.connection.lock().await.hal.clone();
        let counted = match hal {
            Some(hal) => match tokio::time::timeout(WATCHED_READ_WITHIN, hal.port_counters()).await {
                Ok(Ok(counted)) => Some(counted),
                Ok(Err(e)) => {
                    tracing::debug!("the HAL didn't tell the box's port counters: {e}");
                    None
                }
                Err(_) => None,
            },
            None => None,
        };
        let at = tokio::time::Instant::now();
        let octets: Option<BTreeMap<u32, wrenway_adoption::Octets>> = counted.map(|counted| {
            let octets = |c: &wrenway_hal::PortCounters| wrenway_adoption::Octets {
                received: c.received_bytes,
                sent: c.sent_bytes,
                wraps: false,
            };
            counted.iter().map(|c| (c.port, octets(c))).collect()
        });
        let _conn = self.connection.lock().await;
        let before = self.shown()?;
        // 64-bit counters never wrap, so no port's speed bounds them.
        self.readings().note_traffic(&crate::wiring::appliance(), octets.as_ref().map(|octets| (at, octets, &[][..])));
        self.announce_all(before.changes(self.shown()?));
        Ok(())
    }

    /// Reads the ports of `reads` lightly: through its driver at its address, as it is read the usual
    /// way, or over SNMP for a driverless one. `None` when it doesn't answer, for one that has no
    /// light read, and for one with no way to it but its factory address.
    async fn read_ports(&self, reads: &Reads) -> Option<PortsReading> {
        match &reads.via {
            Via::Driver(via) if via.driver.reads_ports() => {
                let way = via.ways.iter().find(|way| way.factory.is_none())?;
                let reach = self.reach_by(&reads.hardware_address, reads.address, way).await.ok()??;
                // One that answered its last reading at its factory settings isn't asked with the
                // router's community first, which it would leave unanswered every time.
                let mut creds = way.creds.clone();
                if self.answered_last(&reads.id) == Some(crate::snmp::Community::Public) {
                    creds.snmp_community = None;
                }
                via.driver.read_ports(&reach, &creds).await
            }
            Via::Snmp => self.snmp.as_ref()?.read_ports(reads.address?, &reads.communities).await,
            Via::Driver(_) | Via::Nothing => None,
        }
    }
}

/// Whether what `ports` read of the links and PoE differs from `reading`, read the usual way: what
/// both ends can do isn't read lightly, so it is left out.
fn changed(reading: &crate::readings::ItemReading, ports: &PortsReading) -> bool {
    let lightly = |p: &crate::readings::ReadPort| (p.port, p.speed_mbps, p.wifi);
    !reading.ports.iter().map(lightly).eq(ports.ports.iter().map(lightly)) || reading.poe != ports.poe
}
