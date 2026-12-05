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
    /// [`Readings`]): one that doesn't answer keeps its last reading, and one in the Black hole, or
    /// forgotten, has none. Clients hear every device, item and link the wiring changed with it.
    /// Nothing of it is in the store or a revision.
    pub async fn read_infrastructure(&self) -> Result<(), Error> {
        let Some(snmp) = &self.snmp else { return Ok(()) };
        let found: Vec<(InfrastructureId, Option<std::net::Ipv4Addr>)> = {
            let store = self.store();
            let state = store.state()?;
            store
                .seen_infrastructure()?
                .into_iter()
                .filter(|seen| {
                    !derive::forgot_infrastructure(&state, seen)
                        && derive::infrastructure_spec(&state, seen).group != GroupId::black_hole()
                })
                .map(|seen| (seen.id, seen.ip_address.parse().ok()))
                .collect()
        };
        let read = futures_util::future::join_all(found.iter().map(|(id, address)| async move {
            let reading = match address {
                Some(address) => snmp.read_wiring(*address).await,
                None => None,
            };
            (id.clone(), reading)
        }))
        .await;
        // Kept and told under the connection lock (not held for the reads themselves, which may take
        // seconds), so that clients never hear the wiring as it was before a change made meanwhile.
        let _conn = self.connection.lock().await;
        let before = self.shown()?;
        {
            let mut readings = self.readings();
            readings.retain(|id, _| found.iter().any(|(r, _)| r == id));
            readings.extend(read.into_iter().filter_map(|(id, reading)| Some((id, reading?))));
        }
        self.announce_all(before.changes(self.shown()?));
        Ok(())
    }

    /// Has the switches and access points read again at once, when they may have changed.
    pub(super) fn read_soon(&self) {
        self.read_soon.notify_one();
    }
}
