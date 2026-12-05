//! Reading the switches and access points found over SNMP: what each tells of its wiring (its
//! ports, LLDP neighbours and forwarding table, [`crate::readings`]), read every few minutes and
//! kept in memory, which the wiring is worked out from. A reported one's reading is relied on; one
//! nobody trusted yet is read too, but only to place it and what is behind it (#175).

use std::time::Duration;

use super::*;

/// How often every switch and access point is read again: every two minutes, within the 300 seconds
/// a switch keeps an address it no longer hears in its forwarding table, and the 120 seconds an LLDP
/// neighbour lasts without a word.
pub const READ_EVERY: Duration = Duration::from_secs(120);

impl Engine {
    /// Reads every switch and access point now ([`Engine::read_infrastructure`]), and again every
    /// `every`, or at once when they may have changed (one was found, trusted, moved, or found again
    /// at another address), for as long as the core runs.
    pub async fn keep_reading(self: Arc<Self>, every: Duration) {
        loop {
            if let Err(e) = self.read_infrastructure().await {
                tracing::warn!("the switches and access points couldn't be read: {e}");
            }
            tokio::select! {
                () = tokio::time::sleep(every) => {}
                () = self.read_soon.notified() => {}
            }
        }
    }

    /// Reads every switch and access point found, trusted (reported) or not yet, but those in the
    /// Black hole, over SNMP at its address, all at once, and keeps what each told (see
    /// [`Readings`]): one that doesn't answer keeps its last reading, one forgotten has none, and one
    /// in the Black hole keeps the reading it had when it went in, with the link the wiring last had
    /// to it, so that it and what is behind it stay where they were (#180). The HAL is handed what
    /// follows, since what the Black hole cuts off goes by the wiring, and clients hear every device,
    /// item and link the wiring changed with it. Nothing of it is in the store or a revision.
    pub async fn read_infrastructure(&self) -> Result<(), Error> {
        let Some(snmp) = &self.snmp else { return Ok(()) };
        let (known, found): (Vec<InfrastructureId>, Vec<(InfrastructureId, Option<std::net::Ipv4Addr>)>) = {
            let store = self.store();
            let state = store.state()?;
            let known: Vec<SeenInfrastructure> = store
                .seen_infrastructure()?
                .into_iter()
                .filter(|seen| !derive::forgot_infrastructure(&state, seen))
                .collect();
            let found = known
                .iter()
                .filter(|seen| !derive::black_holed(&state, seen))
                .map(|seen| (seen.id.clone(), seen.ip_address.parse().ok()))
                .collect();
            (known.into_iter().map(|seen| seen.id).collect(), found)
        };
        let read = futures_util::future::join_all(found.iter().map(|(id, address)| async move {
            let reading = match address {
                Some(address) => snmp.read_wiring(*address).await,
                None => None,
            };
            (id.clone(), reading)
        }))
        .await;
        // Kept, handed and told under the connection lock (not held for the reads themselves, which
        // may take seconds), so that clients never hear the wiring as it was before a change made
        // meanwhile.
        let mut conn = self.connection.lock().await;
        let before = self.shown()?;
        {
            let mut readings = self.readings();
            readings.items.retain(|id, _| known.contains(id));
            readings.items.extend(read.into_iter().filter_map(|(id, reading)| Some((id, reading?))));
        }
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce_all(before.changes(self.shown()?));
        Ok(())
    }

    /// Keeps, for each switch and access point in the Black hole, the link the wiring has to it now,
    /// where it has one, and forgets the link of each that isn't in it (#180). One whose link the
    /// wiring no longer works out, as when the port to it is disabled, keeps the last.
    pub(super) fn hold_black_holed(&self) -> Result<(), Error> {
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        let holed: Vec<InfrastructureId> = derive::known_infrastructure(&state, &infrastructure)
            .iter()
            .filter(|seen| derive::black_holed(&state, seen))
            .map(|seen| seen.id.clone())
            .collect();
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        let mut readings = self.readings();
        readings.held.retain(|id, _| holed.contains(id));
        for id in holed {
            if let Some(link) = wiring.links.iter().find(|l| l.ends[1].item == id) {
                readings.held.insert(id, link.clone());
            }
        }
        Ok(())
    }

    /// Has the switches and access points read again at once, when they may have changed.
    pub(super) fn read_soon(&self) {
        self.read_soon.notify_one();
    }
}
