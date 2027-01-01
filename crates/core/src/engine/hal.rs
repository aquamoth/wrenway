//! The link to the HAL: it connects and goes away, and what it observes lands here.

use wrenway_hal::{Heard, HeardAddress, MOBILE_FROM};

use super::*;

impl Engine {
    /// A HAL connected, on a box with these ports, as its handshake named them: from now on it gets
    /// every change. Its clock is read, and it is handed every area right away, so a schedule's block
    /// that runs now takes effect at once, after a restart too. The WAN check starts afresh: the
    /// ports have what this HAL reports, and nothing until it does. So does who is on the network.
    /// Who is heard where is the exception (#204): before anything is handed, the HAL is asked
    /// where it heard each hardware address so far, and the wiring keeps everyone there, or where
    /// the HAL before it last heard them, until this one reports its hearing
    /// ([`Ports::heard_before`]). So neither a restart of the core nor one of the HAL takes a
    /// switch, and so a trunk, off a port. A HAL that can't say is only logged: the areas go by
    /// what the core knows, as on a first boot, where nobody is heard yet.
    ///
    /// The HAL is handed the running revision: the current state. A confirm window keeps running
    /// across a reconnect, since its deadline is in the store, by the HAL's clock: it is handed with
    /// the alarm again, and reverts at once if it passed while the HAL was away. But a window still
    /// open when the core started is from before it stopped, and its client can't have confirmed it
    /// since: the first HAL to connect gets it reverted first, so the appliance always comes back in
    /// a confirmed state, and the HAL is never handed the pending one. (Should the HAL's clock not be
    /// read then, nothing is handed and the HAL is tried again: the revert needs its time.)
    pub async fn connected(&self, hal: Arc<dyn Hal>, mut ports: Vec<u32>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        let told = told_heard(&hal, conn.connected_since_start).await;
        conn.hal = Some(hal);
        conn.handed = None;
        self.announce_all(self.close_door_if(|_| true));
        // In order and each once, whatever the HAL sent, so that every list of ports the core
        // derives from them (the WAN's, the DHCP area's) reads the same however a HAL wrote them.
        ports.sort_unstable();
        ports.dedup();
        // A HAL connecting again without going away first (its hand-over failed) hears on.
        let (kept, box_address) = match self.ports().as_ref() {
            Some(known) => (known.heard(), known.box_address.clone()),
            None => (std::mem::take(&mut conn.heard_before), conn.box_address.take()),
        };
        let heard_before = crate::observations::heard_over(&kept, &told.addresses);
        let box_address = told.box_address.or(box_address);
        // The home may be on a phone's internet: what is open there isn't cut by a core that starts (#507).
        let leases = |phones: bool| {
            let of = told.upstream.iter().filter(move |u| (u.port >= MOBILE_FROM) == phones);
            of.filter_map(|u| Some((u.port, u.lease.clone()?))).collect()
        };
        let known =
            Ports { leases: leases(false), phone_leases: leases(true), phones: told.phones, ..Ports::default() };
        let mut changed =
            self.change_ports(|ports_now| *ports_now = Some(Ports { all: ports, heard_before, box_address, ..known }))?;
        // At first start the subnets are picked here, before the HAL is handed anything.
        changed.extend(self.pick_for_itself()?);
        changed.extend(self.change_online(Online::clear)?);
        let reading = self.read_clock(&conn).await;
        if let Some(reading) = &reading {
            changed.extend(self.change_clock(reading.clone())?);
        }
        match (conn.connected_since_start, reading.map(|r| r.now.timestamp())) {
            (true, Some(now)) => changed.extend(self.check_window(now)?),
            (true, None) => {}
            (false, Some(now)) => changed.extend(self.revert(now, Unconfirmed::Restart)?),
            (false, None) if self.store().window()?.is_some() => {
                self.announce_all(changed);
                conn.hal = None;
                return Err(HalError::Failed(
                    "its clock can't be read, so the change pending at the start can't be reverted yet".into(),
                )
                .into());
            }
            (false, None) => {}
        }
        // A store from before #203 may have an access point trusted now, by cable: it brings the Wi-Fi
        // in, stamped by the clock just read.
        changed.extend(self.bring_in_wifi()?);
        conn.connected_since_start = true;
        self.plugins_changed();
        self.announce_all(changed);
        let handing = self.handing()?;
        hand_over(&mut conn, handing).await?;
        Ok(())
    }

    /// The HAL went away. Before Activate, changes are still saved, and handed over when one connects
    /// again; from Activate on, a change waits for it, since its revision needs the HAL's clock. What
    /// it saw is forgotten: the WAN is being checked, and no device is seen on the network, until a
    /// HAL reports again. Only where it last heard each hardware address is kept, and the box's own,
    /// for the next HAL to connect with ([`Ports::heard_before`], [`Ports::box_address`]).
    pub async fn disconnected(&self) {
        let mut conn = self.connection.lock().await;
        conn.hal = None;
        conn.handed = None;
        self.plugins_hal_gone();
        // Nobody can come through, or tell when it closes.
        self.announce_all(self.close_door_if(|_| true));
        if let Some(known) = self.ports().as_ref() {
            conn.heard_before = known.heard();
            conn.box_address = known.box_address.clone();
        }
        // Who is online goes first, so that nothing online is ever shown unplaced meanwhile (#204).
        let changed = self.change_online(Online::clear).and_then(|mut changed| {
            changed.extend(self.change_ports(|known| *known = None)?);
            Ok(changed)
        });
        self.adoptions().at_factory.clear();
        match changed {
            Ok(changed) => self.announce_all(changed),
            Err(e) => tracing::error!("clients didn't hear that the HAL went away: {e}"),
        }
    }

    /// Something the HAL saw. A device's lease is stamped with the HAL's clock as it arrives; what a
    /// port sees upstream carries the HAL's own times; a device coming or going changes only whether
    /// it is online. A reading of the HAL's clock (its alarm went off, or its clock jumped) is the
    /// time from now on: whatever depends on the time is worked out again from it. A drift is only
    /// logged. A RADIUS request the HAL answered is logged, and the switch or access point it came
    /// from does RADIUS from then on, which the store keeps: a device moved there gets a RADIUS
    /// Disconnect. Nothing clients see changes. A device that connects (a new lease, not a renewal,
    /// or it comes online) on a reported switch or access point that never asked RADIUS shows that it
    /// doesn't put devices on their group's VLAN, which the store keeps too
    /// ([`Engine::device_connected`]).
    pub async fn observed(&self, mut observation: Observation) -> Result<(), Error> {
        if let Some(drift) = observation.drift.take() {
            log_drift(&drift);
        }
        if let Some(request) = observation.radius.take() {
            log_radius(&request);
            // The first request from a switch or an access point says it puts devices on their group's
            // VLAN: clients hear their separation, and its anomaly gone. Later ones change nothing.
            let first = self.store().seen_infrastructure().is_ok_and(|all| {
                all.iter().any(|seen| {
                    seen.ip_address.as_deref() == Some(request.client.as_str()) && seen.radius_asked.is_none()
                })
            });
            let before = if first { self.shown().ok() } else { None };
            self.record_radius(&request);
            if let (Some(before), Ok(now)) = (before, self.shown()) {
                self.announce_all(before.changes(now));
            }
        }
        // What the HAL has of plugins goes to their own task, so none of them holds anything up here.
        if let Some(plugins) = observation.plugins.take() {
            self.plugins_told(plugins);
        }
        if observation == Observation::default() {
            return Ok(());
        }
        let mut conn = self.connection.lock().await;
        let hal = conn.hal.clone().ok_or_else(|| HalError::Unreachable("no HAL is connected".into()))?;
        let mut changed = Vec::new();
        if let Some(reading) = &observation.clock {
            // An alarm wakes the core once, so the HAL holds none now: it is handed the next one,
            // even when that is the same time again.
            if let Some(handed) = conn.handed.as_mut() {
                handed.alarm = Alarm::default();
            }
            changed.extend(self.change_clock(Reading {
                now: self.in_the_time_zone(reading.now.0),
                since_boot: reading.since_boot(),
            })?);
            changed.extend(self.check_window(reading.now.0)?);
            changed.extend(self.close_door_if(|door| !door.open_at(reading.now.0)));
        }
        if let Some(lease) = &observation.lease {
            let now = hal.now().await?.now.0;
            // The door may have run out before the HAL's reading of it reached the core.
            changed.extend(self.close_door_if(|door| !door.open_at(now)));
            // A switch or an access point that asked for an address is no device: its lease is where it
            // is now, which its check reads. Either way clients hear what it changed, the wiring too: an
            // address heard on a port may be a device's now.
            // A forgotten one heard again is a new one.
            let address = lease.hardware_address.to_ascii_lowercase();
            changed.extend(self.come_back_as_new(&conn, |heard| heard == address).await?);
            let before = self.shown()?;
            let had = self.store().seen_devices()?.into_iter().find(|d| d.hardware_addresses.contains(&address));
            // A switch or an access point found already, at the address it had.
            let item_at = self
                .store()
                .seen_infrastructure()?
                .into_iter()
                .find(|i| i.hardware_address == address)
                .map(|i| i.ip_address);
            let recorded = self.store().record_lease(lease, now)?;
            // A model a driver knows by the hostname it asked for, which is asked nothing (#244): a new
            // one, or one read as never adopted (#314), whose firmware may be another now.
            let recognised = (item_at.is_none() || self.adoptions().shut_out.contains_key(&address))
                && lease.hostname.as_deref().zip(lease.ip_address.parse().ok()).is_some_and(
                    |(hostname, ip_address)| self.recognise_hostname_soon(&address, ip_address, hostname, now),
                );
            if had.is_none() && !self.store().seen_infrastructure()?.iter().any(|i| i.hardware_address == address) {
                tracing::info!("{address} got a lease of {}: it is new, device {}", lease.ip_address, recorded.id);
            }
            // A device's new address, and why it changed when a hand-over said (#196), which its new
            // address uses up, or a lease the DHCP server granted where it is served from; a renewal of
            // an address it is no longer served from, granted after the hand-over, is a warning: it
            // didn't follow (#200). A lease the server only told again (as it starts or reloads, which
            // a hand-over does, or to a HAL or a core that starts) says nothing of the device.
            let state = self.store().state()?;
            let granted = lease.granted.map(|at| at.0);
            let holds_old = derive::holds_old(&state, &recorded);
            let renewed_old = self.note_lease(&recorded.id, holds_old.is_some(), granted);
            let old = had.as_ref().and_then(|d| d.ip_address.as_deref());
            let new = old.is_some_and(|old| old != lease.ip_address);
            let why = match new || (granted.is_some() && holds_old.is_none()) {
                true => conn.why_moved.remove(&recorded.id),
                false => None,
            };
            match (old, holds_old) {
                (Some(old), _) if new => {
                    log::new_address(&state, &recorded, old, why.as_deref());
                }
                (Some(_), Some(to)) if renewed_old => log::renewed_old(&state, &recorded, &to),
                _ => {}
            }
            // A new lease, not a renewal: a device that connected.
            let same = old == Some(lease.ip_address.as_str());
            if !same {
                self.device_connected(&address, now)?;
            }
            // Before clients hear of it, so they hear it where the open door let it in. Only one that asked
            // just now: a lease told again may be one of a forgotten device that left long ago.
            if !recognised && granted.is_some() {
                self.let_in(&mut conn, &recorded).await;
            }
            changed.extend(before.changes(self.shown()?));
            // It may have just been plugged into another port of a switch (#182): it then asks again,
            // and gets the address it had. A renewal of the address it holds, every minute or two,
            // says nothing of that, nor does that lease only told again, as the HAL tells every lease
            // held on the Infrastructure VLAN when one switch there renews; a switch's or an access
            // point's neither (#221).
            let holds = same || item_at.as_ref().is_some_and(|at| at.as_deref() == Some(lease.ip_address.as_str()));
            if !holds || lease.asked_again {
                self.read_if_behind_a_switch(&address);
            }
            // A switch or an access point that asks again for its address, or gets another, has just
            // started (#211); one that renews the address it holds hasn't.
            if let Some(at) = item_at
                && granted.is_some()
                && (lease.asked_again || at.as_deref() != Some(lease.ip_address.as_str()))
            {
                self.read_if_restarted(&address);
            }
        }
        if let Some(presence) = observation.presence {
            // Lowercase, as the store keeps hardware addresses, whatever case a HAL wrote.
            let address = presence.hardware_address.to_ascii_lowercase();
            let mut came = false;
            changed.extend(self.change_online(|online| {
                if presence.online {
                    came = online.insert(address.clone());
                } else {
                    online.remove(&address);
                }
            })?);
            // The VLAN it answers on tells whether a switch's management is on its VLAN (#199).
            let answers_on = presence.online.then_some(presence.vlan);
            let had = self.ports().as_ref().and_then(|p| p.answers_on.get(&address).copied());
            if had != answers_on {
                changed.extend(self.change_ports(|known| {
                    let known = &mut known.get_or_insert_with(Ports::default).answers_on;
                    match answers_on {
                        Some(vlan) => known.insert(address.clone(), vlan),
                        None => known.remove(&address),
                    };
                })?);
            }
            // A forgotten one that comes online is a new one, and one never heard before is a new
            // device; either is asked what it is when it is heard at a new address.
            if presence.online {
                changed.extend(self.come_back_as_new(&conn, |heard| heard == address).await?);
                let at = presence.ip_address.as_deref().and_then(|a| a.parse().ok());
                changed.extend(self.heard_online(&hal, &address, at).await?);
            }
            if came && self.on_a_switch_unasked(&address)?.is_some() {
                let before = self.shown()?;
                self.device_connected(&address, hal.now().await?.now.0)?;
                changed.extend(before.changes(self.shown()?));
            }
            if came {
                self.read_if_behind_a_switch(&address);
                self.read_if_restarted(&address);
            }
        }
        if let Some(announced) = observation.announced {
            let before = self.shown()?;
            if self.store().record_announced(
                &announced.hardware_address,
                &announced.name,
                announced.kind.map(Into::into),
            )? {
                changed.extend(before.changes(self.shown()?));
            }
        }
        if let Some(speed) = observation.port_speed {
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).speeds.insert(speed.port, speed);
            })?);
        }
        if let Some(held) = observation.held {
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).held = held.addresses;
            })?);
        }
        if let Some(heard) = observation.vlan_servers {
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).vlan_servers = heard.servers;
            })?);
        }
        let heard_on_ports = observation.dropped_vlans.is_some() || observation.lldp.is_some();
        if let Some(dropped) = observation.dropped_vlans {
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).dropped = dropped.dropped;
            })?);
        }
        if let Some(lldp) = observation.lldp {
            // Who is heard by its LLDP and wasn't: it may have just started (#211).
            let before: Vec<String> =
                self.ports().as_ref().map(|p| p.lldp.iter().map(crate::lldp::identity).collect()).unwrap_or_default();
            let anew: Vec<String> =
                lldp.neighbours.iter().map(crate::lldp::identity).filter(|a| !before.contains(a)).collect();
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).lldp = lldp.neighbours;
            })?);
            for address in anew {
                self.read_if_restarted(&address);
            }
        }
        // A switch heard on a box port by its LLDP or its tagged frames alone is found (#207).
        if heard_on_ports {
            changed.extend(self.heard_on_ports(&conn, &hal).await?);
        }
        if let Some(heard) = observation.heard {
            // The HAL has listened at least since the core first heard from it: how long ago the box
            // booted then, by a fresh reading, is kept for as long as this HAL is connected.
            let kept = self.ports().as_ref().and_then(|p| p.hearing.as_ref()).map(|h| h.since);
            let since = match kept {
                Some(since) => since,
                None => hal.now().await?.since_boot(),
            };
            // Who is heard for the first time, or somewhere else than before (another port, or the
            // box's own Wi-Fi): they moved.
            let before: std::collections::BTreeMap<String, Option<u32>> = self
                .ports()
                .as_ref()
                .and_then(|p| p.hearing.as_ref())
                .map(|h| h.addresses.iter().map(|a| (a.hardware_address.clone(), a.port)).collect())
                .unwrap_or_default();
            let news: Vec<String> = heard
                .addresses
                .iter()
                .map(|a| (a.hardware_address.to_ascii_lowercase(), a.port))
                .filter(|(address, port)| before.get(address) != Some(port))
                .map(|(address, _)| address)
                .collect();
            changed.extend(self.change_ports(|known| {
                let known = known.get_or_insert_with(Ports::default);
                known.hearing = Some(Hearing::new(since, heard.addresses));
                if let Some(address) = heard.box_address {
                    known.box_address = Some(address.to_ascii_lowercase());
                }
            })?);
            // One heard by its frames alone may be a switch at a factory address, which sends
            // nothing else and asks for no address, so never comes online (#213).
            if !news.is_empty() {
                self.probe_soon();
            }
            for address in news {
                self.read_if_behind_a_switch(&address);
            }
        }
        let mut settled = Ok(());
        let sees_lines = observation.upstream.is_some() || observation.mobile.is_some();
        if let Some(mobile) = observation.mobile {
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).phones = mobile.connections;
            })?);
        }
        if let Some(upstream) = observation.upstream {
            changed.extend(self.change_ports(|known| {
                let known = known.get_or_insert_with(Ports::default);
                let phone = upstream.port >= MOBILE_FROM;
                let leases = if phone { &mut known.phone_leases } else { &mut known.leases };
                match upstream.lease {
                    Some(lease) => leases.insert(upstream.port, lease),
                    None => leases.remove(&upstream.port),
                };
                if phone {
                    return;
                }
                match upstream.listened {
                    true => known.listened.insert(upstream.port),
                    false => known.listened.remove(&upstream.port),
                };
            })?);
            // Before Activate, a lease that landed in a subnet moves it.
            settled = self.pick_for_itself().map(|picked| changed.extend(picked));
            // The internet port may be another now, and with it what is heard there is the home's or not.
            changed.extend(self.heard_on_ports(&conn, &hal).await?);
        }
        // A phone in the picture: how long the cable has worked counts from now.
        let phones = self.ports().as_ref().is_some_and(|p| !p.phone_leases.is_empty());
        if sees_lines
            && phones
            && let Some(reading) = self.read_clock(&conn).await
        {
            changed.extend(self.change_clock(reading)?);
        }
        changed.extend(self.settle_line()?);
        let handed = match settled.and_then(|()| self.handing()) {
            Ok(handing) => hand_over(&mut conn, handing).await.map_err(Error::from),
            Err(e) => Err(e),
        };
        // What was observed is kept whatever the HAL or the store says, so clients hear of it.
        self.announce_all(changed);
        handed
    }

    /// Notes a lease of device `id`, which holds an address from another subnet than the one it is
    /// served from now or not (`holds_old`), and which the DHCP server `granted` at that time, if it
    /// granted it rather than told it again. One that holds no such address is forgotten: it followed.
    /// One that does renewed it when the server granted it after the device was handed over: it
    /// then has a full lease from that renewal to follow, and the renewal is a warning (#200), which
    /// this tells. Of one not noted as handed over yet nothing can be said: the hand-over notes it.
    fn note_lease(&self, id: &DeviceId, holds_old: bool, granted: Option<jiff::Timestamp>) -> bool {
        let mut handed = self.handed_over();
        if !holds_old {
            handed.remove(id);
            return false;
        }
        match (handed.get_mut(id), granted) {
            (Some(since), Some(at)) if at > *since => {
                *since = at;
                true
            }
            _ => false,
        }
    }

    /// Every forgotten device, switch and access point that is heard again (any of its hardware
    /// addresses passes `heard`) comes back as a new one (#163): the next generation of it, under the
    /// same id (#165), first seen now by the HAL's clock, with nothing set for it, in Untrusted. Gives
    /// what clients must hear of it. A rollback to before it was forgotten still brings back what was
    /// set for it then, onto the one id: never two items for one hardware address.
    ///
    /// Called with what the HAL sees on the network once a change is made (a device online when it
    /// is forgotten comes back at once), and with each hardware address the HAL reports or SNMP
    /// finds, before it is recorded. Under the connection lock.
    pub(super) async fn come_back_as_new(
        &self,
        conn: &HalConnection,
        heard: impl Fn(&str) -> bool,
    ) -> Result<Vec<Changed>, Error> {
        let (devices, items) = {
            let store = self.store();
            let state = store.state()?;
            let devices: Vec<SeenDevice> = store
                .seen_devices()?
                .into_iter()
                .filter(|seen| derive::forgot_device(&state, seen))
                .filter(|seen| seen.hardware_addresses.iter().any(|address| heard(address)))
                .collect();
            let items: Vec<InfrastructureId> = store
                .seen_infrastructure()?
                .into_iter()
                .filter(|seen| derive::forgot_infrastructure(&state, seen) && heard(&seen.hardware_address))
                .map(|seen| seen.id)
                .collect();
            (devices, items)
        };
        if devices.is_empty() && items.is_empty() {
            return Ok(vec![]);
        }
        // Stamped by the HAL's clock, or its last reading while no HAL is connected.
        let at = match conn.hal.clone() {
            Some(hal) => hal.now().await?.now.0,
            None => match self.now() {
                Some(now) => now.timestamp(),
                None => return Ok(vec![]),
            },
        };
        let before = self.shown()?;
        // What it used before is the forgotten one's. It goes first: a core that stops between the two
        // finds the device forgotten still, and does both again.
        let addresses: Vec<String> =
            devices.iter().flat_map(|seen| &seen.hardware_addresses).map(|a| a.to_ascii_lowercase()).collect();
        self.tally().start_anew(&addresses);
        if !addresses.is_empty() {
            self.forget_sites(addresses);
        }
        {
            let mut store = self.store();
            for SeenDevice { id, .. } in &devices {
                let new = store.record_device_anew(id, at)?;
                tracing::info!("forgotten device {id} was heard again: it is new, generation {}", new.generation);
            }
            for id in &items {
                let new = store.record_infrastructure_anew(id, at)?;
                tracing::info!("forgotten item {id} was heard again: it is new, generation {}", new.generation);
            }
        }
        Ok(before.changes(self.shown()?))
    }

    /// Keeps that the switch or access point `request` came from does RADIUS: the store records
    /// when it asked. A store that can't take it, or a client never found, is only logged; the next
    /// request tries again.
    fn record_radius(&self, request: &RadiusRequest) {
        match self.store().record_radius_request(&request.client, request.seen.0) {
            Ok(found) if found.is_empty() => {
                tracing::warn!("{} asked RADIUS, but no switch or access point was found there", request.client)
            }
            Ok(_) => {}
            Err(e) => tracing::warn!("that {} does RADIUS wasn't kept: {e}", request.client),
        }
    }

    /// The device with hardware address `address` connected at `at` (a new lease, or it came online):
    /// where it is on a reported switch or access point that has never asked the appliance's RADIUS
    /// server ([`Engine::on_a_switch_unasked`]), that is the evidence that the switch doesn't put
    /// devices on their group's VLAN, which the store keeps (`no_group_vlan`, #159).
    fn device_connected(&self, address: &str, at: jiff::Timestamp) -> Result<(), Error> {
        if let Some(switch) = self.on_a_switch_unasked(address)? {
            self.store().record_connected_unasked(&switch, at)?;
        }
        Ok(())
    }

    /// The reported switch or access point the device with hardware address `address` is on now, as
    /// the wiring has it (alone on one of its ports, or on its Wi-Fi), when it has never asked the
    /// appliance's RADIUS server and no device connected on it before; `None` otherwise, and for a
    /// device behind an inferred switch or on the box's own port. A device the wiring doesn't place
    /// yet is on none: the next time it connects tells.
    fn on_a_switch_unasked(&self, address: &str) -> Result<Option<InfrastructureId>, Error> {
        let (state, devices, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_devices()?, store.seen_infrastructure()?)
        };
        let Some(device) = devices.iter().find(|d| d.hardware_addresses.iter().any(|a| a == address)) else {
            return Ok(None);
        };
        let ports = self.ports().clone();
        let readings = self.readings().clone();
        let wiring = derive::wiring(&state, &devices, &infrastructure, ports.as_ref(), &readings, self.catalog());
        // The place that address put it, where it is in several (#256).
        let mut places = wiring.attachment_points(&device.id);
        let Some(attachment) = places
            .find(|a| a.hardware_addresses.iter().any(|h| h == address))
            .or_else(|| wiring.attachments.get(&device.id))
        else {
            return Ok(None);
        };
        let asked = derive::doing_radius(&state, &infrastructure);
        // Only a reported one: what is on one nobody trusted yet only places it (#175).
        let unasked = infrastructure.iter().find(|seen| {
            seen.id == attachment.point.item
                && seen.connected_unasked.is_none()
                && !asked.contains_key(&seen.id)
                && derive::infrastructure_spec(&state, seen).trusted
        });
        Ok(unasked.map(|seen| seen.id.clone()))
    }

    /// Makes `reading` the time from now on, and gives the announcements for every access group and
    /// schedule that changed with it, such as a group whose block began. As with the ports, the
    /// change is made even when the store can't be read.
    pub(super) fn change_clock(&self, reading: Reading) -> Result<Vec<Changed>, Error> {
        let state = self.store().state();
        // What clients see of the devices before, at the earlier reading: a device due to have taken its
        // new address may not have, by the new one (#197).
        let before = state.as_ref().ok().and_then(|state| self.shown_in(state).ok());
        let earlier = self.clock().replace(reading).map(|r| r.now);
        self.updates_changed();
        let state = state?;
        log::blocks(&state, earlier.as_ref(), self.now().as_ref());
        let mut changed = differences((&state, earlier.as_ref()), (&state, self.now().as_ref()));
        if let Some(before) = before {
            changed.extend(before.changes(self.shown_in(&state)?));
        }
        Ok(changed)
    }

    /// Changes what the HAL says about the ports with `change`, and gives the announcements for
    /// every WAN that changed with it, and every device, item of infrastructure and link: who was heard
    /// where, and what each port runs at, is how the network is cabled. The change is made even when
    /// the store can't be read; the state is needed only to tell what changed.
    pub(super) fn change_ports(&self, change: impl FnOnce(&mut Option<Ports>)) -> Result<Vec<Changed>, Error> {
        let seen = {
            let store = self.store();
            (|| Ok::<_, Error>((store.state()?, store.seen_devices()?, store.seen_infrastructure()?)))()
        };
        let (before, after) = {
            let mut ports = self.ports();
            let before = ports.clone();
            change(&mut ports);
            (before, ports.clone())
        };
        let (state, devices, infrastructure) = seen?;
        let (checks, online) = self.checks_and_online();
        let readings = self.readings().clone();
        let handed = self.handed_over().clone();
        let now = self.now();
        let adoptions = self.adoptions().clone();
        let refused = self.wifi_refused();
        let speed = self.speed().tests.clone();
        let mut changed: Vec<Changed> = {
            let (before, after) = (derive::wans(&state, before.as_ref()), derive::wans(&state, after.as_ref()));
            after.into_iter().filter(|wan| !before.contains(wan)).map(Changed::Wan).collect()
        };
        let shown = |ports: Option<&Ports>| {
            Shown::of(
                &state,
                &devices,
                &infrastructure,
                ports,
                &checks,
                &online,
                &readings,
                &handed,
                now.as_ref(),
                &adoptions,
                self.catalog(),
                refused.as_deref(),
                &speed,
            )
        };
        changed.extend(shown(before.as_ref()).changes(shown(after.as_ref())));
        Ok(changed)
    }

    /// Settles which line the home's internet goes over now ([`mobile::next`]), and gives the announcements
    /// for what changed with it.
    pub(super) fn settle_line(&self) -> Result<Vec<Changed>, Error> {
        let state = self.store().state()?;
        let now = self.now().map(|now| now.timestamp());
        let Some(ports) = self.ports().clone() else { return Ok(vec![]) };
        let line = mobile::next(&state, &ports, now);
        if line == ports.line {
            return Ok(vec![]);
        }
        if line.phone != ports.line.phone {
            let phone = ports.phones.iter().find(|phone| Some(phone.number) == line.phone);
            match (line.phone, phone) {
                (Some(_), Some(phone)) => tracing::info!("the internet goes over the phone {}", phone.name),
                (Some(number), None) => tracing::info!("the internet goes over phone {number}"),
                (None, _) => tracing::info!("the internet goes over the cable again"),
            }
        }
        self.change_ports(|known| known.get_or_insert_with(Ports::default).line = line)
    }

    /// Changes which hardware addresses the HAL sees on the network with `change`, and gives the
    /// announcements for every device, switch and access point that came or went with it. As with the
    /// ports, the change is made even when the store can't be read.
    pub(super) fn change_online(&self, change: impl FnOnce(&mut Online)) -> Result<Vec<Changed>, Error> {
        let seen = {
            let store = self.store();
            (|| Ok::<_, Error>((store.state()?, store.seen_devices()?, store.seen_infrastructure()?)))()
        };
        let ports = self.ports().clone();
        let checks = self.checks().clone();
        let readings = self.readings().clone();
        let handed = self.handed_over().clone();
        let adoptions = self.adoptions().clone();
        let refused = self.wifi_refused();
        let speed = self.speed().tests.clone();
        let (before, after) = {
            let mut online = self.online();
            let before = online.clone();
            change(&mut online);
            (before, online.clone())
        };
        let now = self.now();
        let (state, devices, infrastructure) = seen?;
        // An adopted access point back online has its Wi-Fi brought up to date at once (#260).
        if after.difference(&before).any(|address| state.adopted.contains_key(address)) {
            self.wifi_changed.notify_one();
        }
        // An adopted switch back online is set to the plan at once (#259): it may have been changed
        // meanwhile, or the plan may have.
        let back: Vec<InfrastructureId> = infrastructure
            .iter()
            .filter(|seen| {
                let mac = seen.hardware_address.to_ascii_lowercase();
                state.adopted.contains_key(&mac)
                    && after.contains(&seen.hardware_address)
                    && !before.contains(&seen.hardware_address)
            })
            .map(|seen| seen.id.clone())
            .collect();
        if !back.is_empty() {
            self.adoptions().follow_again.extend(back);
            self.ports_changed();
        }
        let shown = |online: &Online| {
            Shown::of(
                &state,
                &devices,
                &infrastructure,
                ports.as_ref(),
                &checks,
                online,
                &readings,
                &handed,
                now.as_ref(),
                &adoptions,
                self.catalog(),
                refused.as_deref(),
                &speed,
            )
        };
        Ok(shown(&before).changes(shown(&after)))
    }

    /// Runs the LAN subnet pick ([`lan_pick::pick`]), then the group addressing
    /// ([`group_addressing::pick`]) and the Infrastructure network's ([`group_addressing::infrastructure`])
    /// on what the ports see upstream now, picks the RADIUS secret ([`radius::secret`]) and the SNMP
    /// community ([`community::community`]) once, and saves whatever is new: at first start, before Activate when
    /// an upstream lease landed in a subnet, and once for every access group that has no subnet or
    /// VLAN yet (every group of a store from before group subnets). It is saved as the state, not
    /// as a revision: the appliance sets it for itself, and from Activate on it only stays (a
    /// rollback to a revision from before keeps it, [`group_addressing::kept_from`]). The HAL gets
    /// the subnets with the networks area. Gives what clients must hear: each group whose subnet or
    /// VLAN is new.
    pub(super) fn pick_for_itself(&self) -> Result<Vec<Changed>, Error> {
        let mut store = self.store();
        let before = store.state()?;
        let mut state = before.clone();
        let leases = self.ports().as_ref().map(Ports::all_leases).unwrap_or_default();
        let infrastructure = state.infrastructure_network.map(|i| i.subnet);
        let groups: Vec<state::LanSubnet> =
            state.groups.values().filter_map(|g| g.subnet).chain(infrastructure).collect();
        let lan = lan_pick::pick(state.lan, &leases, state.activated, &groups, random::below);
        match state.lan {
            Some(before) if before == lan => {}
            Some(before) => {
                tracing::warn!("an upstream lease is in the LAN subnet {before}, so the LAN moves to {lan}")
            }
            None => tracing::info!("the LAN subnet is {lan}"),
        }
        state.lan = Some(lan);
        let picked = group_addressing::pick(&state, &leases, random::below);
        group_addressing::apply(&mut state, &picked);
        let infrastructure = group_addressing::infrastructure(&state, &leases, random::below);
        if let Some(network) = infrastructure.filter(|n| Some(*n) != before.infrastructure_network) {
            tracing::info!(
                "the Infrastructure network has the subnet {} and the VLAN {}",
                network.subnet,
                network.vlan
            );
        }
        state.infrastructure_network = infrastructure.or(state.infrastructure_network);
        if state.radius_secret.is_none() {
            tracing::info!("the RADIUS secret is picked");
            state.radius_secret = Some(radius::secret(random::below));
        }
        if state.snmp_community.is_none() {
            tracing::info!("the SNMP community is picked");
            state.snmp_community = Some(community::community(random::below));
        }
        if state == before {
            return Ok(vec![]);
        }
        for (id, spec) in &state.groups {
            let was = before.groups.get(id).map(|b| (b.subnet, b.vlan));
            if let (Some(subnet), Some(vlan)) = (spec.subnet, spec.vlan)
                && was != Some((spec.subnet, spec.vlan))
            {
                tracing::info!("access group {id} has the subnet {subnet} and the VLAN {vlan}");
            }
        }
        store.save_state(&state)?;
        drop(store);
        let now = self.now();
        Ok(differences((&before, now.as_ref()), (&state, now.as_ref())))
    }
}

/// Where `hal`, connecting now, heard each hardware address so far, lowercase, and logs how many it
/// heard: before this core started, for the first HAL to connect since it did (`again` false), and
/// since it started itself for a HAL that connects again. Nobody when it can't say, which is a
/// warning.
async fn told_heard(hal: &Arc<dyn Hal>, again: bool) -> Heard {
    let heard = match hal.heard_now().await {
        Ok(heard) => Heard {
            addresses: heard
                .addresses
                .into_iter()
                .map(|a| HeardAddress { hardware_address: a.hardware_address.to_ascii_lowercase(), ..a })
                .collect(),
            box_address: heard.box_address.map(|a| a.to_ascii_lowercase()),
            ..heard
        },
        Err(e) => {
            tracing::warn!("the HAL didn't say whom it heard so far, so the areas go by what this core knows: {e}");
            return Heard::default();
        }
    };
    let n = heard.addresses.len();
    let them = if n == 1 { "hardware address" } else { "hardware addresses" };
    match again {
        false => tracing::info!("the HAL heard {n} {them} before this core started"),
        true => tracing::info!("the HAL heard {n} {them} since it started"),
    }
    heard
}

/// Logs a RADIUS request the HAL answered: a switch or an access point asked for a hardware address
/// it heard.
fn log_radius(request: &RadiusRequest) {
    let RadiusRequest { client, hardware_address, port, port_id, seen } = request;
    let port = match (port, port_id) {
        (_, Some(id)) => format!(" on port {id}"),
        (Some(number), None) => format!(" on port {number}"),
        (None, None) => String::new(),
    };
    tracing::info!("{client} asked RADIUS for {hardware_address}{port} at {}", seen.0);
}

/// Logs what the HAL found changed behind its back: a warning when it put the area back, an error
/// when it couldn't. The core keeps nothing of it and shows it to nobody. The time is the HAL's,
/// since the core's log has none of its own.
pub(super) fn log_drift(drift: &Drift) {
    let Drift { area, detail, seen, repaired } = drift;
    if *repaired {
        tracing::warn!("the HAL found drift in {area} at {} and repaired it: {detail}", seen.0);
    } else {
        tracing::error!("the HAL found drift in {area} at {} and couldn't repair it: {detail}", seen.0);
    }
}
