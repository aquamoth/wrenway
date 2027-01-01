//! Reading the switches and access points found: each model with a registered driver is read
//! through its driver ([`crate::adoption::Driver::read`]), which owns its channel, credentials and
//! adoption survey; any other item is read over SNMP for its wiring ([`crate::readings`]). What is
//! read is kept in memory, which the wiring is worked out from. A reported one's reading is relied
//! on; one nobody trusted yet is read too, but only to place it and what is behind it (#175).

use std::time::Duration;

use super::*;
use crate::adoption::{Credentials, Driver, FactoryProbe, Reach, ReadAuth, Survey, http::Connector};

/// How often every switch and access point is read again: every two minutes, within the 300 seconds
/// a switch keeps an address it no longer hears in its forwarding table, and the 120 seconds an LLDP
/// neighbour lasts without a word.
pub const READ_EVERY: Duration = Duration::from_secs(120);

/// How long the news that someone turned up or moved behind a switch or an access point is left to
/// settle before they are read ([`Engine::read_if_behind_a_switch`], #182): a burst of it, as when
/// several devices join at once, is one reading, and a switch has learned the newcomer by then.
pub const SETTLE: Duration = Duration::from_secs(1);

/// When a switch or an access point heard restarting is read (#211), each wait after the read
/// before: at once, then again and again until it answers, for two minutes at most. Its DHCP request
/// may come before its management channel answers.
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
    /// read.
    pub(super) fn read_if_restarted(&self, address: &str) {
        if self.snmp.is_none() && self.drivers.get().is_none() {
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
        // It may have been reset meanwhile: a password on its label it refused may be its own now.
        self.adoptions().forget_refused_labels(&id);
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
            // And the box's own ports' traffic (#344).
            if let Err(e) = self.read_box_traffic().await {
                tracing::warn!("the box's own ports' traffic couldn't be read: {e}");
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
    /// Black hole, all at once, and keeps what each told (see [`Readings`]): one that doesn't answer
    /// keeps its last reading, one forgotten has none, and one in the Black hole keeps the reading
    /// it had when it went in, with the link the wiring last had to it, so that it and what is
    /// behind it stay where they were (#180). The HAL is handed what follows, since what the Black
    /// hole cuts off goes by the wiring, and clients hear every device, item and link the wiring
    /// changed with it. Nothing of it is in the store or a revision.
    pub async fn read_infrastructure(&self) -> Result<(), Error> {
        self.read(None).await
    }

    /// Reads the switch or access point `id` alone, as [`Engine::read_infrastructure`] reads them
    /// all: for its check, which goes by what its ports tell now (#199).
    pub(super) async fn read_item(&self, id: &InfrastructureId) -> Result<(), Error> {
        self.read(Some(id)).await
    }

    /// Reads every switch and access point found, or `only` that one: through its registered driver
    /// when its model has one, or over SNMP for any other.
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
                .map(|seen| self.reads(&state, seen))
                .collect();
            (known.into_iter().map(|seen| seen.id).collect::<Vec<_>>(), found)
        };
        if only.is_none() {
            lock(&self.reading_one).retain(|id, _| known.contains(id));
        }
        // Each after any watched read of it (#340), and when it ended: what its counters' rate goes
        // by where the reader doesn't tell when it read them.
        let (read, ended): (Vec<Read>, Vec<tokio::time::Instant>) =
            futures_util::future::join_all(found.iter().map(|reads| async move {
                let _one = self.one_at_a_time(&reads.id).lock_owned().await;
                let read = match &reads.via {
                    Via::Driver(via) => self.read_via_driver(reads, via).await,
                    Via::Snmp => self.read_over_snmp(reads).await,
                    Via::Nothing => (reads.id.clone(), None, None),
                };
                (read, tokio::time::Instant::now())
            }))
            .await
            .into_iter()
            .unzip();
        // Kept, handed and told under the connection lock (not held for the reads themselves, which
        // may take seconds), so that clients never hear the wiring as it was before a change made
        // meanwhile.
        let mut conn = self.connection.lock().await;
        let before = self.shown()?;
        let located = self.located().clone();
        let mut carried = Vec::new();
        {
            let mut readings = self.readings();
            readings.items.retain(|id, _| known.contains(id));
            readings.traffic.retain(|id, _| known.contains(id) || *id == crate::wiring::appliance());
            for ((id, reading, _), ended) in read.iter().zip(ended) {
                let counted = reading.as_ref().map(|r| (r.octets_at.unwrap_or(ended), &r.octets, &r.ports[..]));
                carried.extend(readings.note_traffic(id, counted).map(|carried| (id.clone(), carried)));
            }
            readings.items.extend(read.iter().filter_map(|(id, reading, ..)| Some((id.clone(), reading.clone()?))));
            // What the bursts located behind a switch with no forwarding table is what it learned
            // (#221): its reading tells none of its own.
            fill_located(&mut readings, &located);
        }
        self.tally().keep_items(|id| known.contains(id) || *id == crate::wiring::appliance());
        for (id, carried) in carried {
            self.note_ports(&id, carried);
        }
        // What it read may change the plan for an adopted switch, or show a port set by hand (#259).
        self.ports_changed();
        for (reads, (id, _, noted)) in found.iter().zip(read) {
            if let Some((auth, survey)) = noted {
                // Found back at its factory settings: Try again has nothing to pick up (#258).
                if auth == ReadAuth::Factory
                    && survey.as_ref().is_some_and(|s| s.fresh.is_ok() && !s.deferred)
                    && let Err(e) = self.keep_retry(&reads.hardware_address, None)
                {
                    tracing::error!("what Try again needed of device {id} couldn't be forgotten: {e}");
                }
                self.note_read(&id, &auth, survey);
            }
        }
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce_all(before.changes(self.shown()?));
        Ok(())
    }

    /// How `seen` is read, in `state`.
    pub(super) fn reads(&self, state: &state::State, seen: &SeenInfrastructure) -> Reads {
        let communities = communities_for(state, seen).answered_last(self.answered_last(&seen.id));
        Reads {
            id: seen.id.clone(),
            kind: seen.kind,
            address: seen.address(),
            hardware_address: seen.hardware_address.to_ascii_lowercase(),
            via: self.via(state, seen, &communities),
            communities,
        }
    }

    /// What is held for each read of the switch or access point `id`: two never overlap.
    pub(super) fn one_at_a_time(&self, id: &InfrastructureId) -> Arc<tokio::sync::Mutex<()>> {
        lock(&self.reading_one).entry(id.clone()).or_default().clone()
    }

    /// Reads a driverless item over SNMP at its address.
    async fn read_over_snmp(&self, reads: &Reads) -> Read {
        use crate::snmp::Community;
        let reading = match (&self.snmp, reads.address) {
            (Some(snmp), Some(address)) => snmp.read_wiring(address, &reads.communities).await,
            _ => None,
        };
        let answered = reading.as_ref().map(|(_, community)| *community);
        self.log_answered(reads, answered);
        let auth = match answered {
            Some(Community::Own) => ReadAuth::Own,
            Some(Community::Public) => ReadAuth::Factory,
            None => ReadAuth::NoAnswer("no SNMP answer".into()),
        };
        (reads.id.clone(), reading.map(|(reading, _)| reading), Some((auth, None)))
    }

    /// Reads `reads` through its model's driver, trying each way in turn (its address on the
    /// network first, then its factory address through the HAL's relay) until one answers.
    async fn read_via_driver(&self, reads: &Reads, via: &DriverVia) -> Read {
        let mut best: Read = (reads.id.clone(), None, None);
        for way in &via.ways {
            let this = self.read_one_way(reads, via, way).await;
            if this.1.is_some()
                || matches!(this.2.as_ref().map(|(auth, _)| auth), Some(ReadAuth::Own | ReadAuth::Factory))
            {
                return this;
            }
            // A later NoAnswer doesn't overwrite an earlier Refused or OtherPin.
            let keep_previous = matches!(
                (&best.2, &this.2),
                (Some((ReadAuth::Refused(_) | ReadAuth::OtherPin, _)), Some((ReadAuth::NoAnswer(_), _)) | None)
            );
            if !keep_previous && (this.2.is_some() || best.2.is_none()) {
                best = this;
            }
        }
        best
    }

    /// Reads `reads` over one `way` of `via`.
    async fn read_one_way(&self, reads: &Reads, via: &DriverVia, way: &Way) -> Read {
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
        // Drivers that find their uplink by a traffic burst must not collide with locating bursts.
        let read = {
            let _burst = self.bursting.write().await;
            via.driver.read(&reach, &way.creds).await
        };
        let deferred = read.survey.as_ref().is_some_and(|survey| survey.deferred);
        self.log_driver_read(reads, &what, &read.auth, deferred);
        // It refused the password the router kept for it (#296), or showed another identity key than
        // the one pinned for it (#314): read again without it, as one never adopted, for what it
        // tells then.
        let shut_out = match read.auth {
            ReadAuth::Refused(_) => Some(ShutOut::Refused),
            ReadAuth::OtherPin => Some(ShutOut::OtherKey),
            _ => None,
        };
        if let Some(why) = shut_out.filter(|_| way.creds.admin_password.is_some()) {
            self.shut_out(&reads.id, &reads.hardware_address, why);
            return nothing;
        }
        match read.auth {
            ReadAuth::OtherPin => (reads.id.clone(), None, Some((ReadAuth::OtherPin, None))),
            auth => (reads.id.clone(), read.reading, Some((auth, read.survey))),
        }
    }

    /// How a device at `hardware_address`, at `address` if it has one, is reached `way`: through
    /// the HAL's relay at its factory address, or directly at its address; `None` for one at
    /// neither.
    pub(super) async fn reach_by(
        &self,
        hardware_address: &str,
        address: Option<std::net::Ipv4Addr>,
        way: &Way,
    ) -> Result<Option<Reach>, String> {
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

    /// How `seen` is read: through its model's driver when one is registered, or over SNMP for a
    /// driverless item.
    ///
    /// For a driver-managed item, the router tries its network address first (using its kept
    /// credentials once adopted, skipping if the driver requires a pin and none is kept), and then
    /// its factory address through the HAL's relay while the latest probe recognised it there
    /// (never sending the router's own credentials to a factory address). Nothing while it is
    /// being adopted or upgraded.
    pub(super) fn via(
        &self,
        state: &state::State,
        seen: &SeenInfrastructure,
        communities: &crate::snmp::Communities,
    ) -> Via {
        let Some((manifest, _, driver)) = self.driver_for(seen.model.as_deref()) else {
            return Via::Snmp;
        };
        let address = seen.hardware_address.to_ascii_lowercase();
        let adoptions = self.adoptions();
        if adoptions.running.as_ref().is_some_and(|running| running.item == seen.id) {
            return Via::Nothing;
        }
        let trusted = communities.trusted();
        // Not with the password it refused (#296), nor to another identity key (#314): as one never adopted.
        let adopted = crate::adoption::kept(state, &adoptions, &seen.id, &address);
        let mut ways = Vec::new();
        if seen.address().is_some() {
            match adopted {
                // Never send the router's admin password without a pin when the driver requires one.
                Some(kept) if manifest.requires_pin && kept.pin.is_none() => {}
                Some(kept) => ways.push(Way {
                    factory: None,
                    pin: kept.pin.clone(),
                    creds: Credentials {
                        trusted,
                        at_factory: false,
                        hardware_address: address.clone(),
                        snmp_community: trusted.then(|| state.snmp_community.clone()).flatten(),
                        admin_password: trusted.then(|| kept.admin_password.clone()),
                        held_by_another: false,
                    },
                }),
                None => ways.push(Way {
                    factory: None,
                    pin: adoptions.pins.get(&address).cloned(),
                    creds: Credentials {
                        trusted,
                        at_factory: false,
                        hardware_address: address.clone(),
                        snmp_community: trusted.then(|| state.snmp_community.clone()).flatten(),
                        admin_password: None,
                        held_by_another: false,
                    },
                }),
            }
        }
        if trusted && let Some(probe) = adoptions.at_factory.get(&address) {
            ways.push(Way {
                factory: Some(*probe),
                pin: adoptions.pins.get(&address).cloned(),
                creds: Credentials {
                    trusted: true,
                    at_factory: true,
                    hardware_address: address,
                    snmp_community: None,
                    admin_password: None,
                    held_by_another: false,
                },
            });
        }
        match ways.is_empty() {
            true => Via::Nothing,
            false => Via::Driver(DriverVia { driver, ways }),
        }
    }

    /// Keeps, for each switch and access point in the Black hole, the link the wiring has to it now,
    /// where it has one, and forgets the link of each that isn't in it (#180). One whose link the
    /// wiring no longer works out, as when the port to it is disabled, keeps the last.
    ///
    /// The same for each adopted one (#260), so that one unplugged without being removed keeps its
    /// link, and its port the role it had: online or offline, since the switch may stop placing it a
    /// moment before presence has it offline (#289). A new placement replaces it; one forgotten has
    /// none.
    pub(super) fn hold_links(&self) -> Result<(), Error> {
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        let known = derive::known_infrastructure(&state, &infrastructure);
        let holed: Vec<InfrastructureId> =
            known.iter().filter(|seen| derive::black_holed(&state, seen)).map(|seen| seen.id.clone()).collect();
        let adopted: Vec<&SeenInfrastructure> = known
            .iter()
            .filter(|seen| {
                !holed.contains(&seen.id)
                    && crate::adoption::adopted(&state, &seen.id, &seen.hardware_address).is_some()
            })
            .collect();
        // An adopted unit's link is held whether it is online or not: the switch may stop placing it a
        // moment before presence has it offline (#289). Only a new placement replaces it, below, and
        // only forgetting the unit drops it.
        let kept: Vec<InfrastructureId> = adopted.iter().map(|seen| seen.id.clone()).collect();
        let before = {
            let mut readings = self.readings();
            let before = readings.held.clone();
            readings.held.retain(|id, _| holed.contains(id) || kept.contains(id));
            before
        };
        let wiring = self.wiring_in(&state, &devices, &infrastructure);
        // Something heard on a box port looks like the first there while the switch that joins it is heard
        // nowhere: gone silent, or not heard yet, as the box starts and hears one after another. The link
        // held to it is what tells where the switch is, so it is kept until the switch is heard again or
        // forgotten.
        let heard: BTreeSet<String> = self
            .ports()
            .as_ref()
            .map(Ports::heard)
            .unwrap_or_default()
            .into_iter()
            .map(|h| h.hardware_address)
            .collect();
        let silent = |id: &InfrastructureId| {
            known.iter().any(|seen| seen.id == *id && !heard.contains(&seen.hardware_address.to_ascii_lowercase()))
        };
        let only_looks_it = |held: Option<&crate::wiring::Link>, link: &crate::wiring::Link| {
            link.ends[0].item == crate::wiring::appliance() && held.is_some_and(|held| silent(&held.ends[0].item))
        };
        let held = {
            let mut readings = self.readings();
            for id in holed.into_iter().chain(adopted.into_iter().map(|seen| seen.id.clone())) {
                if let Some(link) = wiring.links.iter().find(|l| l.ends[1].item == id)
                    && !only_looks_it(readings.held.get(&id), link)
                {
                    readings.held.insert(id, link.clone());
                }
            }
            readings.held.clone()
        };
        // Kept in the store too, so a restart while one is unplugged doesn't undo its port (#259).
        if held != before {
            self.store().save_held_links(&held)?;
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
    /// reading. A store that can't be read is only logged: the next reading comes all the same.
    pub(super) fn read_if_behind_a_switch(&self, address: &str) {
        // Where it is behind a switch with no forwarding table is located anew (#221).
        self.located().heard_anew(address);
        match self.behind_a_switch(address) {
            Ok(true) => self.read_shortly.notify_one(),
            Ok(false) => {}
            Err(e) => tracing::warn!("whether {address} is behind a switch couldn't be told: {e}"),
        }
    }

    /// Whether `address` is heard on a port of the box, or on its own Wi-Fi, where a switch or an
    /// access point found is heard too.
    fn behind_a_switch(&self, address: &str) -> Result<bool, Error> {
        if self.snmp.is_none() && self.drivers.get().is_none() {
            return Ok(false);
        }
        let address = address.to_ascii_lowercase();
        let heard: Vec<(String, Option<u32>)> = match self.ports().as_ref().and_then(|p| p.hearing.as_ref()) {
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
pub(super) struct Reads {
    pub(super) id: InfrastructureId,
    kind: state::InfrastructureKind,
    pub(super) address: Option<std::net::Ipv4Addr>,
    /// Its hardware address, lowercase.
    pub(super) hardware_address: String,
    pub(super) communities: crate::snmp::Communities,
    pub(super) via: Via,
}

/// How a switch or an access point is read.
pub(super) enum Via {
    /// Through its registered adoption driver.
    Driver(DriverVia),
    /// Over SNMP, for an item whose model has no registered driver.
    Snmp,
    /// Not at all: one being adopted or upgraded, or one with no reachable way right now.
    Nothing,
}

/// How a driver-managed device is reached and read: each way in turn, until one answers.
pub(super) struct DriverVia {
    pub(super) driver: Arc<dyn Driver>,
    pub(super) ways: Vec<Way>,
}

/// One way to reach a driver-managed device.
pub(super) struct Way {
    /// The factory address and relay port it was recognised at by the latest probe, reached there
    /// through the HAL's relay; `None` for one reached at its address.
    pub(super) factory: Option<FactoryProbe>,
    /// The identity key (TLS certificate or SSH host key) it must show: as it was found, or as its
    /// adoption kept it.
    pub(super) pin: Option<String>,
    /// The router's credentials and context for this way (never factory passwords — the driver owns
    /// those).
    pub(super) creds: Credentials,
}

/// What reading one gave: its id, its reading if it gave one, and its auth + optional adoption
/// survey, when it tells anything new.
type Read = (InfrastructureId, Option<crate::readings::ItemReading>, Option<(ReadAuth, Option<Survey>)>);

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

    /// Whether the switch or access point `id` answered its last reading (and with which community
    /// class: `Own` for the router's credentials, `Public` for factory settings).
    pub(super) fn answered_last(&self, id: &InfrastructureId) -> Option<crate::snmp::Community> {
        self.answered.lock().unwrap_or_else(|p| p.into_inner()).get(id).copied().flatten()
    }

    /// Logs what a driver read returned when its authentication class changed since the last read:
    /// never any password or community. A `deferred` survey asked it nothing: whether it is at its
    /// factory settings is told only as it is adopted, before anything is changed on it.
    fn log_driver_read(&self, reads: &Reads, what: &str, auth: &ReadAuth, deferred: bool) {
        use crate::snmp::Community;
        if matches!(auth, ReadAuth::OtherPin) {
            tracing::warn!("{what} shows another identity key than the one pinned for it: it isn't signed in to");
            return;
        }
        let now = match auth {
            ReadAuth::Own => Some(Community::Own),
            ReadAuth::Factory => Some(Community::Public),
            ReadAuth::Refused(_) | ReadAuth::NoAnswer(_) => None,
            ReadAuth::OtherPin => unreachable!(),
        };
        let before = self.answered.lock().unwrap_or_else(|p| p.into_inner()).insert(reads.id.clone(), now);
        if before == Some(now) {
            return;
        }
        match auth {
            ReadAuth::Own => tracing::info!("{what} answered with the router's credentials"),
            ReadAuth::Factory if deferred => {
                tracing::info!("{what} can't be read before Adopt, which checks its factory settings first")
            }
            ReadAuth::Factory => tracing::info!("{what} answered at its factory settings"),
            ReadAuth::Refused(why) => tracing::warn!("{what} couldn't be read: {why}"),
            ReadAuth::NoAnswer(why) => tracing::debug!("{what} couldn't be read: {why}"),
            ReadAuth::OtherPin => {}
        }
    }

    /// Logs which community a driverless item answered its SNMP reading with, or that it answered
    /// none, when that changed since its last reading (#194): never the community itself.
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

/// Puts what the bursts located (#221) into the reading of each switch that located anything, as
/// what it learned: a switch with no forwarding table tells nothing it learned of its own. One whose
/// forwarding table was read (#214) keeps what it tells.
pub(super) fn fill_located(readings: &mut Readings, located: &crate::locating::Located) {
    for (id, reading) in readings.items.iter_mut().filter(|(_, r)| !r.forwarding_table) {
        let learned = located.learned(id);
        if !learned.is_empty() || located.carriers.contains_key(id) {
            reading.learned = learned;
        }
    }
}
