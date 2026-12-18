//! Reading the switches and access points found over SNMP: what each tells of its wiring (its
//! ports, LLDP neighbours and forwarding table, [`crate::readings`]), read every few minutes, and a
//! second after a device turns up or moves behind one (#182), and kept in memory, which the wiring is
//! worked out from. A reported one's reading is relied on; one nobody trusted yet is read too, but
//! only to place it and what is behind it (#175).

use std::time::Duration;

use super::*;

/// How often every switch and access point is read again: every two minutes, within the 300 seconds
/// a switch keeps an address it no longer hears in its forwarding table, and the 120 seconds an LLDP
/// neighbour lasts without a word.
pub const READ_EVERY: Duration = Duration::from_secs(120);

/// How long the news that someone turned up or moved behind a switch or an access point is left to
/// settle before they are read ([`Engine::read_if_behind_a_switch`], #182): a burst of it, as when several devices
/// join at once, is one reading, and a switch has learned the newcomer by then.
pub const SETTLE: Duration = Duration::from_secs(1);

/// When a switch or an access point heard restarting is read (#211), each wait after the read
/// before: at once, then again and again until it answers, for two minutes at most. Its DHCP request
/// may come before its SNMP agent answers; a GS1900 answers within a minute of its request.
pub const RESTART_READS: [Duration; 7] = [
    Duration::ZERO,
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

impl Engine {
    /// Reads the switch or access point heard by `address` at once, and again until it answers
    /// ([`RESTART_READS`]), when it was heard as it is after a restart or a factory reset (#211):
    /// asking again for its address, coming online, or heard anew by its LLDP. What it tells then,
    /// for adoption above all, shows without waiting for the next reading of them all. One read so
    /// already isn't read twice at once; an address no switch or access point found has is nothing to
    /// read, and a core that reads nothing over SNMP reads nothing.
    pub(super) fn read_if_restarted(&self, address: &str) {
        if self.snmp.is_none() {
            return;
        }
        let id = match self.found_item(address) {
            Ok(Some(id)) => id,
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("whether {address} is a switch or an access point couldn't be told: {e}");
                return;
            }
        };
        if !self.restarting.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone()) {
            return;
        }
        let Some(engine) = self.me.upgrade() else { return };
        tracing::info!("item {id} may have restarted: it is read until it answers");
        tokio::spawn(async move {
            for wait in RESTART_READS {
                tokio::time::sleep(wait).await;
                if engine.read_item(&id).await.is_ok() && engine.answered_last(&id).is_some() {
                    break;
                }
            }
            engine.restarting.lock().unwrap_or_else(|p| p.into_inner()).remove(&id);
        });
    }

    /// The switch or access point found that is heard by `address`, if one is and it isn't
    /// forgotten.
    fn found_item(&self, address: &str) -> Result<Option<InfrastructureId>, Error> {
        let store = self.store();
        let state = store.state()?;
        Ok(store
            .seen_infrastructure()?
            .into_iter()
            .find(|seen| {
                seen.hardware_address.eq_ignore_ascii_case(address) && !derive::forgot_infrastructure(&state, seen)
            })
            .map(|seen| seen.id))
    }

    /// Reads every switch and access point now ([`Engine::read_infrastructure`]), and again every
    /// `every`, or at once when they may have changed (one was found, trusted, moved, or found again
    /// at another address), or [`SETTLE`] after someone turned up or moved behind one, for as long as
    /// the core runs. The factory addresses are probed first (#213), now and every `every` too, and
    /// [`SETTLE`] after a hardware address nobody knew is heard, or one is heard on a box port anew:
    /// [`super::factory::FIND_WITHIN`] at most, which is all the reading waits on them.
    pub async fn keep_reading(self: Arc<Self>, every: Duration) {
        let mut probed: Option<tokio::time::Instant> = None;
        let mut probe = true;
        loop {
            if probe || probed.is_none_or(|at| at.elapsed() >= every) {
                self.find_at_factory().await;
                probed = Some(tokio::time::Instant::now());
            }
            probe = false;
            if let Err(e) = self.read_infrastructure().await {
                tracing::warn!("the switches and access points couldn't be read: {e}");
            }
            if let Err(e) = self.locate().await {
                tracing::warn!("who is behind the switches with no forwarding table couldn't be located: {e}");
            }
            tokio::select! {
                () = tokio::time::sleep(every) => {}
                () = self.read_soon.notified() => {}
                () = self.read_shortly.notified() => {
                    // Unless something asks for a reading at once meanwhile, as a trust or a check.
                    tokio::select! {
                        () = tokio::time::sleep(SETTLE) => {}
                        () = self.read_soon.notified() => {}
                    }
                }
                () = self.probe_soon.notified() => {
                    // A burst of newcomers is one probe.
                    tokio::time::sleep(SETTLE).await;
                    probe = true;
                }
            }
            // Whatever was heard by now is in this reading too.
            let _ = futures_util::FutureExt::now_or_never(self.read_shortly.notified());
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
        self.read(None).await
    }

    /// Reads the switch or access point `id` alone, as [`Engine::read_infrastructure`] reads them
    /// all: for its check, which goes by what its ports tell now (#199).
    pub(super) async fn read_item(&self, id: &InfrastructureId) -> Result<(), Error> {
        self.read(Some(id)).await
    }

    /// Reads every switch and access point found, or `only` that one: over SNMP, or one whose
    /// model's driver reads it over its own channel (an OpenWrt switch's ubus, #214) over that.
    async fn read(&self, only: Option<&InfrastructureId>) -> Result<(), Error> {
        if self.snmp.is_none() && self.drivers.get().is_none() {
            return Ok(());
        }
        let (known, found) = {
            let store = self.store();
            let state = store.state()?;
            let known: Vec<SeenInfrastructure> = store
                .seen_infrastructure()?
                .into_iter()
                .filter(|seen| !derive::forgot_infrastructure(&state, seen))
                .collect();
            let found: Vec<Reads> = known
                .iter()
                .filter(|seen| !derive::black_holed(&state, seen))
                .filter(|seen| only.is_none_or(|id| seen.id == *id))
                .map(|seen| {
                    let communities = communities_for(&state, seen).answered_last(self.answered_last(&seen.id));
                    Reads {
                        id: seen.id.clone(),
                        kind: seen.kind,
                        address: seen.address(),
                        hardware_address: seen.hardware_address.to_ascii_lowercase(),
                        driver: self.surveys(&state, seen, &communities),
                        via: self.via(&state, seen, &communities),
                        communities,
                    }
                })
                .collect();
            (known.into_iter().map(|seen| seen.id).collect::<Vec<_>>(), found)
        };
        let read = futures_util::future::join_all(found.iter().map(|reads| async move {
            match &reads.via {
                Via::Snmp => self.read_over_snmp(reads).await,
                Via::Own(own) => self.read_over_its_own(reads, own).await,
                Via::Nothing => (reads.id.clone(), None, None),
            }
        }))
        .await;
        // Kept, handed and told under the connection lock (not held for the reads themselves, which
        // may take seconds), so that clients never hear the wiring as it was before a change made
        // meanwhile.
        let mut conn = self.connection.lock().await;
        let before = self.shown()?;
        let located = self.located().clone();
        {
            let mut readings = self.readings();
            readings.items.retain(|id, _| known.contains(id));
            readings.items.extend(read.iter().filter_map(|(id, reading, ..)| Some((id.clone(), reading.clone()?))));
            // What the bursts located behind a switch read over its own channel is what it learned
            // (#221): its reading tells none of its own.
            fill_located(&mut readings, &located);
        }
        for (id, _, noted) in read {
            if let Some((answered, survey)) = noted {
                self.note_surveyed(&id, answered, survey);
            }
        }
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce_all(before.changes(self.shown()?));
        Ok(())
    }

    /// Reads `reads` over SNMP at its address: its reading, and what it answered, with what it told
    /// for adoption.
    async fn read_over_snmp(&self, reads: &Reads) -> Read {
        let reading = match (&self.snmp, reads.address) {
            (Some(snmp), Some(address)) => snmp.read_wiring(address, &reads.communities).await,
            _ => None,
        };
        let answered = reading.as_ref().map(|(_, community)| *community);
        self.log_answered(reads, answered);
        // One that answered public, the router adopts its model and nobody adopts it now: read for
        // adoption too (#205).
        let survey = match (&reads.driver, reads.address, answered) {
            (Some(driver), Some(address), Some(crate::snmp::Community::Public)) => {
                driver.survey(&crate::adoption::Reach::direct(address)).await
            }
            _ => None,
        };
        (reads.id.clone(), reading.map(|(reading, _)| reading), Some((answered, survey)))
    }

    /// Reads `reads` over its driver's own channel (#214), signed in as `own` says: at its address
    /// with the password the router kept, or at its factory address through the HAL's relay with its
    /// first boot's password, surveyed for adoption too; one the router adopted at its factory address
    /// only once it no longer signs in at its address (#213). Signed in with its factory password
    /// counts as `public` answering, with the router's as the router's community; refused, as
    /// answering neither. No answer, or another certificate, tells nothing new.
    async fn read_over_its_own(&self, reads: &Reads, own: &Own) -> Read {
        let mut read = (reads.id.clone(), None, None);
        for way in &own.ways {
            let this = self.read_one_way(reads, own, way).await;
            if this.1.is_some() {
                return this;
            }
            // A way that told nothing new leaves what an earlier one told, a refused password.
            if this.2.is_some() || read.2.is_none() {
                read = this;
            }
        }
        read
    }

    /// Reads `reads` one `way` of `own`'s.
    async fn read_one_way(&self, reads: &Reads, own: &Own, way: &Way) -> Read {
        use crate::{adoption::Unread, snmp::Community};
        let nothing = (reads.id.clone(), None, None);
        let reach = match self.reach_by(&reads.hardware_address, reads.address, way).await {
            Ok(Some(reach)) => reach,
            Ok(None) => return nothing,
            Err(e) => {
                tracing::warn!("{} {} couldn't be read: {e}", reads.kind.as_str(), reads.id);
                return nothing;
            }
        };
        let what = format!("{} {} at {}", reads.kind.as_str(), reads.id, reach.at);
        // Its uplink is found by a burst: never while another burst runs (#221).
        let read = {
            let _burst = self.bursting.lock().await;
            own.driver.read(&reach, &way.password).await
        };
        match read {
            Ok(reading) => {
                let answered = if way.factory.is_some() { Community::Public } else { Community::Own };
                self.log_signed_in(reads, &what, Some(answered));
                let survey = match way.factory {
                    Some(_) => own.driver.survey(&reach).await,
                    None => None,
                };
                (reads.id.clone(), Some(reading), Some((Some(answered), survey)))
            }
            Err(Unread::Password) => {
                self.log_signed_in(reads, &what, None);
                (reads.id.clone(), None, Some((None, None)))
            }
            Err(Unread::OtherCertificate) => {
                tracing::warn!("{what} shows another certificate than the one pinned for it: it isn't signed in to");
                nothing
            }
            Err(Unread::NoAnswer(why)) => {
                tracing::debug!("{what} couldn't be read: {why}");
                nothing
            }
        }
    }

    /// How a switch at `hardware_address`, at `address` if it has one, is reached `way`: through the
    /// HAL's relay at its factory address, or directly at its address; `None` for one at neither.
    pub(super) async fn reach_by(
        &self,
        hardware_address: &str,
        address: Option<std::net::Ipv4Addr>,
        way: &Way,
    ) -> Result<Option<crate::adoption::Reach>, String> {
        use crate::adoption::{Reach, http::Connector};
        Ok(match (way.factory, address) {
            (Some(probe), _) => {
                let connector = self
                    .relay_to(hardware_address, probe.address, probe.port)
                    .await
                    .map_err(|e| format!("at {}: {e}", probe.address))?;
                Some(Reach { at: probe.address, connector, pin: way.pin.clone() })
            }
            (None, Some(address)) => Some(Reach { at: address, connector: Connector::direct(), pin: way.pin.clone() }),
            (None, None) => None,
        })
    }

    /// How `seen` is read: over its driver's own channel when its model's driver reads it so and it
    /// is trusted; over SNMP for any other. One the router adopted, at its address with the password
    /// and the certificate kept for it, and at its factory address only where it doesn't sign in
    /// there (#213): a device that took its hardware address and sits at the factory address is never
    /// offered in its place. One adopted with no certificate kept is sent no password, and isn't read
    /// (#218). Any other at its factory address while the latest probe recognised it there; not at
    /// all otherwise, nor while it is being adopted.
    pub(super) fn via(
        &self,
        state: &state::State,
        seen: &SeenInfrastructure,
        communities: &crate::snmp::Communities,
    ) -> Via {
        let Some((manifest, _, driver)) =
            self.driver_for(seen.model.as_deref()).filter(|(m, _, _)| m.reads_own_channel)
        else {
            return Via::Snmp;
        };
        let address = seen.hardware_address.to_ascii_lowercase();
        let adoptions = self.adoptions();
        if !communities.trusted() || adoptions.running.as_ref().is_some_and(|(id, _)| *id == seen.id) {
            return Via::Nothing;
        }
        let at_factory = adoptions.at_factory.get(&address).map(|probe| Way {
            factory: Some(*probe),
            password: String::new(),
            pin: adoptions.pins.get(&address).cloned(),
        });
        let mut ways = Vec::new();
        match state.adopted.get(&address) {
            Some(adopted) if manifest.requires_pin && adopted.certificate.is_none() => return Via::Nothing,
            Some(adopted) if seen.address().is_some() => ways.push(Way {
                factory: None,
                password: adopted.admin_password.clone(),
                pin: adopted.certificate.clone(),
            }),
            _ => {}
        }
        ways.extend(at_factory);
        match ways.is_empty() {
            true => Via::Nothing,
            false => Via::Own(Own { driver, ways }),
        }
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

    /// Keeps, for each switch and access point whose way up the wiring has pass over an access point's
    /// Wi-Fi now, that it is reached over Wi-Fi (#203): it is an extender, or behind one, so it is
    /// trusted only once the owner trusts it ([`derive::infrastructure_spec`]). Kept for good, so
    /// trust doesn't come and go with a reading: one recabled later still waits for the owner.
    pub(super) fn note_over_wifi(&self) -> Result<(), Error> {
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        if infrastructure.iter().all(|seen| seen.over_wifi) {
            return Ok(());
        }
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        let reached: Vec<&SeenInfrastructure> =
            infrastructure.iter().filter(|seen| !seen.over_wifi && wiring.reached_over_wifi(&seen.id)).collect();
        let mut store = self.store();
        for seen in reached {
            tracing::info!("item {} is reached over Wi-Fi: it waits for the owner's trust", seen.id);
            store.record_over_wifi(&seen.id)?;
        }
        Ok(())
    }

    /// Has the switches and access points read again at once, when they may have changed.
    pub(super) fn read_soon(&self) {
        self.read_soon.notify_one();
    }

    /// Has the switches and access points read again shortly ([`SETTLE`]), when the router heard
    /// `address` online, asking for an address, or for the first time or on another of its ports, and
    /// a switch or an access point found is heard on that port too (#182): one of them may have just
    /// learned it on one of its own ports, which only a reading tells. The router hears nothing of a
    /// device moved from one port of a switch to another, but that it asks for its address again, as
    /// a device does once its link comes back up. Anyone heard alone on a port of the box needs no
    /// reading, and a core that reads nothing over SNMP reads nothing. A store that can't be read
    /// is only logged: the next reading comes all the same.
    pub(super) fn read_if_behind_a_switch(&self, address: &str) {
        // Where it is behind a switch with no forwarding table is located anew (#221).
        self.located().heard_anew(address);
        match self.behind_a_switch(address) {
            Ok(true) => self.read_shortly.notify_one(),
            Ok(false) => {}
            Err(e) => tracing::warn!("whether {address} is behind a switch couldn't be told: {e}"),
        }
    }

    /// Whether `address` is heard on a port of the box where a switch or an access point found is
    /// heard too.
    fn behind_a_switch(&self, address: &str) -> Result<bool, Error> {
        if self.snmp.is_none() {
            return Ok(false);
        }
        let address = address.to_ascii_lowercase();
        let heard: Vec<(String, u32)> = match self.ports().as_ref().and_then(|p| p.hearing.as_ref()) {
            Some(hearing) => hearing.addresses.iter().map(|h| (h.hardware_address.clone(), h.port)).collect(),
            None => return Ok(false),
        };
        let Some(port) = heard.iter().find(|(a, _)| *a == address).map(|(_, port)| *port) else { return Ok(false) };
        let items: Vec<String> = {
            let store = self.store();
            let state = store.state()?;
            store
                .seen_infrastructure()?
                .into_iter()
                .filter(|seen| !derive::forgot_infrastructure(&state, seen))
                .map(|seen| seen.hardware_address.to_ascii_lowercase())
                .collect()
        };
        Ok(heard.iter().any(|(a, p)| *p == port && *a != address && items.contains(a)))
    }
}

/// A switch or an access point to read, and how.
struct Reads {
    id: InfrastructureId,
    kind: state::InfrastructureKind,
    address: Option<std::net::Ipv4Addr>,
    /// Its hardware address, lowercase.
    hardware_address: String,
    communities: crate::snmp::Communities,
    /// The adoption driver it is read for adoption with too, if any.
    driver: Option<Arc<dyn crate::adoption::Driver>>,
    via: Via,
}

/// How a switch or an access point is read.
pub(super) enum Via {
    Snmp,
    /// Over its driver's own channel (#214).
    Own(Own),
    /// Not at all: one of a model read over its driver's channel that the router can't sign in to
    /// yet, or one being adopted.
    Nothing,
}

/// How a switch read over its driver's own channel is reached and signed in to: each way in turn,
/// until one reads.
pub(super) struct Own {
    pub(super) driver: Arc<dyn crate::adoption::Driver>,
    pub(super) ways: Vec<Way>,
}

/// One way to reach and sign in to a switch read over its driver's own channel.
pub(super) struct Way {
    /// The factory address and relay port it was recognised at by the latest probe, reached there
    /// through the HAL's relay; `None` for one reached at its address.
    pub(super) factory: Option<crate::adoption::FactoryProbe>,
    /// The password it is signed in with: its first boot's empty one at its factory address, the
    /// router's after its adoption.
    pub(super) password: String,
    /// The certificate or host key it must show: as it was found, or as its adoption kept it.
    pub(super) pin: Option<String>,
}

/// What reading one gave: its id, its reading if it gave one, and what it answered with what it
/// told for adoption, when it tells anything new.
type Read = (
    InfrastructureId,
    Option<crate::readings::ItemReading>,
    Option<(Option<crate::snmp::Community>, Option<crate::adoption::Survey>)>,
);

/// The communities `seen` is read with (#194): the router's, then `public`, once the owner trusted
/// it; `public` alone before, so the router's community goes to nothing the owner didn't trust.
pub(super) fn communities_for(state: &state::State, seen: &SeenInfrastructure) -> crate::snmp::Communities {
    match derive::infrastructure_spec(state, seen).trusted {
        true => crate::snmp::Communities::of_trusted(state.snmp_community.as_deref()),
        false => crate::snmp::Communities::public(),
    }
}

impl Engine {
    /// The communities the switch or access point heard by `hardware_address` is read with
    /// ([`communities_for`]); `public` alone for anything else, which nobody trusted.
    pub(super) fn communities_of(&self, hardware_address: &str) -> Result<crate::snmp::Communities, Error> {
        let store = self.store();
        let state = store.state()?;
        let seen = store.seen_infrastructure()?.into_iter().find(|seen| {
            seen.hardware_address.eq_ignore_ascii_case(hardware_address) && !derive::forgot_infrastructure(&state, seen)
        });
        Ok(seen.map_or_else(crate::snmp::Communities::public, |seen| {
            communities_for(&state, &seen).answered_last(self.answered_last(&seen.id))
        }))
    }

    /// The community the switch or access point `id` answered its last reading with, if it answered.
    fn answered_last(&self, id: &InfrastructureId) -> Option<crate::snmp::Community> {
        self.answered.lock().unwrap_or_else(|p| p.into_inner()).get(id).copied().flatten()
    }

    /// Logs which password a switch read over its driver's own channel (#214) took, as `public` for
    /// its factory one and the router's community for the router's, or that it took neither, when
    /// that changed since its last reading: never the password itself.
    fn log_signed_in(&self, reads: &Reads, what: &str, now: Option<crate::snmp::Community>) {
        use crate::snmp::Community;
        let before = self.answered.lock().unwrap_or_else(|p| p.into_inner()).insert(reads.id.clone(), now);
        if before == Some(now) {
            return;
        }
        match now {
            Some(Community::Public) => tracing::info!("{what} signs in with its first boot's empty password"),
            Some(Community::Own) => tracing::info!("{what} signs in with the password the router gave it"),
            None => tracing::warn!("{what} takes neither its first boot's password nor the router's: it isn't read"),
        }
    }

    /// Logs which community a switch or an access point answered its reading with, or that it
    /// answered none, when that changed since its last reading (#194): never the community itself.
    fn log_answered(&self, reads: &Reads, now: Option<crate::snmp::Community>) {
        use crate::snmp::Community;
        let before = self.answered.lock().unwrap_or_else(|p| p.into_inner()).insert(reads.id.clone(), now);
        if before == Some(now) {
            return;
        }
        let address = reads.address.map_or_else(|| "no address".to_string(), |a| a.to_string());
        let what = format!("{} {} at {address}", reads.kind.as_str(), reads.id);
        let trusted = reads.communities.trusted();
        match now {
            Some(Community::Own) => tracing::info!("{what} answers SNMP with the router's community"),
            Some(Community::Public) if trusted => {
                tracing::warn!(
                    "{what} still answers SNMP with public, not the router's community: set it up by its steps"
                )
            }
            Some(Community::Public) => {}
            None if trusted => tracing::warn!(
                "{what} answers SNMP with neither the router's community nor public, so its wiring isn't read"
            ),
            None => {
                tracing::warn!("{what} doesn't answer SNMP with public, so its wiring isn't read until it is trusted")
            }
        }
    }
}

impl Engine {
    /// The driver `seen` is read for adoption with besides its wiring (#205): for a switch the owner
    /// trusted, read with `public` too, whose model the router adopts, while no adoption runs.
    fn surveys(
        &self,
        state: &state::State,
        seen: &SeenInfrastructure,
        communities: &crate::snmp::Communities,
    ) -> Option<Arc<dyn crate::adoption::Driver>> {
        if !communities.trusted() || seen.over_wifi {
            return None;
        }
        if self.adoptions().running.is_some() || derive::black_holed(state, seen) {
            return None;
        }
        self.driver_for_kind(seen.kind, seen.model.as_deref()).map(|(_, _, driver)| driver)
    }
}

/// Puts what the bursts located (#221) into the reading of each switch that located anything, as
/// what it learned: a switch read over its own channel tells nothing it learned of its own.
pub(super) fn fill_located(readings: &mut Readings, located: &crate::locating::Located) {
    for (id, reading) in readings.items.iter_mut() {
        let learned = located.learned(id);
        if !learned.is_empty() || located.carriers.contains_key(id) {
            reading.learned = learned;
        }
    }
}
