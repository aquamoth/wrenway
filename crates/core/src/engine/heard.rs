//! What is heard shows up by itself (#168): a hardware address the HAL reports online becomes a
//! device, and each is asked once over SNMP what it is, as it is first heard, or heard at a new
//! address. A switch or an access point becomes infrastructure; anything else stays a device.

use std::net::Ipv4Addr;

use super::*;
use crate::{
    lldp::{self, Heard},
    state::InfrastructureKind,
    store::HeardItem,
};

impl Engine {
    /// `address` (lowercase) was heard online by `hal`, at `ip_address` when it said. One that no
    /// device and no switch or access point has is a new device, at that address, with no name, in
    /// Untrusted, first seen now by the HAL's clock, and placed at the HAL as any new device is once
    /// the observation is handed over. Then it is asked what it is, when it is heard at an address it
    /// wasn't asked at ([`Engine::to_ask`]). Gives what clients must hear. Under the
    /// connection lock.
    pub(super) async fn heard_online(
        &self,
        hal: &Arc<dyn Hal>,
        address: &str,
        ip_address: Option<Ipv4Addr>,
    ) -> Result<Vec<Changed>, Error> {
        let known = {
            let store = self.store();
            store.seen_devices()?.iter().any(|d| d.hardware_addresses.iter().any(|a| a == address))
                || store.seen_infrastructure()?.iter().any(|i| i.hardware_address == address)
        };
        let ask = ip_address.filter(|ip| self.to_ask(address, *ip));
        if known && ask.is_none() {
            return Ok(vec![]);
        }
        let at = hal.now().await?.now.0;
        if let Some(ip_address) = ask {
            self.ask_soon(address, ip_address, at);
        }
        if known {
            return Ok(vec![]);
        }
        let before = self.shown()?;
        let ip = ip_address.map(|a| a.to_string());
        let Some(device) = self.store().record_heard_device(address, ip.as_deref(), at)? else { return Ok(vec![]) };
        tracing::info!("{address} was heard, at {}: it is device {}", ip.as_deref().unwrap_or("no address"), device.id);
        // It may be a switch at a factory address, which asks for no address of the LAN (#213).
        self.probe_soon();
        Ok(before.changes(self.shown()?))
    }

    /// Finds what the HAL hears on the box's ports by its LLDP or by tagged frames the box drops,
    /// whatever its VLAN or address (#207), as the HAL last reported both ([`Ports::lldp`],
    /// [`Ports::dropped`]). One that no device and no switch or access point has is new: a switch or an
    /// access point as [`lldp::heard`] tells, or as heard tagged (a switch), at no address,
    /// named and described as its LLDP gives, if it does; else a device, at no address. A device heard
    /// already, at an address, becomes a switch or an access point only when its LLDP says outright
    /// that it is one; and a switch or an access point found already takes only a name or a model it
    /// has none of. Each is placed where it is heard. During setup one reached by cable is trusted, so
    /// its port gets the trunk like any trusted switch's; from Activate on it waits for the owner's
    /// trust (#487). A forgotten one heard again is a new one.
    ///
    /// **What is heard on the internet port is someone else's**: the network in front of the box, where
    /// its switches and access points tell of themselves as the home's do. None of it is taken in, and a
    /// switch or an access point that was, before the box knew its internet port, goes again. One at an
    /// address, or adopted, is the home's, and stays wherever its cable is.
    ///
    /// Gives what clients must hear. Under the connection lock.
    pub(super) async fn heard_on_ports(&self, conn: &HalConnection, hal: &Arc<dyn Hal>) -> Result<Vec<Changed>, Error> {
        let (lldp, dropped, upstream) = {
            let state = self.store().state()?;
            match self.ports().as_ref() {
                Some(ports) => (ports.lldp.clone(), ports.dropped.clone(), derive::wan_port(&state, Some(ports))),
                None => return Ok(vec![]),
            }
        };
        // Each hardware address heard, with how: its LLDP first, else the VLAN it was heard tagged on.
        let mut heard: Vec<(String, u32, Option<&wrenway_hal::LldpNeighbour>, Option<u16>)> = Vec::new();
        for neighbour in &lldp {
            let address = lldp::identity(neighbour);
            if !heard.iter().any(|(a, ..)| *a == address) {
                heard.push((address, neighbour.port, Some(neighbour), None));
            }
        }
        for tagged in &dropped {
            let address = tagged.hardware_address.to_ascii_lowercase();
            if !heard.iter().any(|(a, ..)| *a == address) {
                heard.push((address, tagged.port, None, Some(tagged.vlan)));
            }
        }
        let (not_ours, heard): (Vec<_>, Vec<_>) = heard.into_iter().partition(|(_, port, ..)| Some(*port) == upstream);
        let mut changed = self.let_go(not_ours.iter().map(|(address, ..)| address.as_str()))?;
        if heard.is_empty() {
            return Ok(changed);
        }
        changed.extend(self.come_back_as_new(conn, |address| heard.iter().any(|(a, ..)| a == address)).await?);
        let before = self.shown()?;
        let (devices, items) = {
            let store = self.store();
            (store.seen_devices()?, store.seen_infrastructure()?)
        };
        let at = hal.now().await?.now.0;
        let mut read = false;
        for (address, port, neighbour, vlan) in heard {
            let how = match vlan {
                Some(vlan) => format!("tagged on VLAN {vlan}"),
                None => "by its LLDP".to_string(),
            };
            let what = neighbour.map_or(Heard::Infrastructure(InfrastructureKind::Switch), lldp::heard);
            let item = HeardItem {
                name: neighbour.and_then(|n| n.system_name.as_deref()),
                model: neighbour.and_then(lldp::model),
                ip_address: None,
            };
            let device = devices.iter().find(|d| d.hardware_addresses.contains(&address));
            if items.iter().any(|i| i.hardware_address == address) {
                if item.name.is_some() || item.model.is_some() {
                    self.store().record_heard_infrastructure(&address, InfrastructureKind::Switch, &item, at)?;
                }
                continue;
            }
            let kind = match (what, device) {
                (Heard::Infrastructure(kind), Some(_)) if neighbour.is_some_and(lldp::says_it_bridges) => kind,
                (_, Some(_)) => continue,
                (Heard::Infrastructure(kind), None) => kind,
                (Heard::Device, None) => {
                    if let Some(device) = self.store().record_heard_device(&address, None, at)? {
                        tracing::info!(
                            "{address} was heard on port {port} {how}, at no address: it is device {}",
                            device.id
                        );
                    }
                    continue;
                }
            };
            let ip_address = device.and_then(|d| d.ip_address.as_deref());
            let item = HeardItem { ip_address, ..item };
            if let Some(found) = self.store().record_heard_infrastructure(&address, kind, &item, at)? {
                match device {
                    Some(device) => tracing::info!(
                        "device {} says by its LLDP on port {port} that it is a {}: item {}",
                        device.id,
                        kind.as_str(),
                        found.id
                    ),
                    None => tracing::info!(
                        "{address} was heard on port {port} {how}, at no address: it is a {}, item {}",
                        kind.as_str(),
                        found.id
                    ),
                }
                read |= found.ip_address.is_some();
            }
        }
        if read {
            self.read_soon();
        }
        changed.extend(before.changes(self.shown()?));
        Ok(changed)
    }

    /// Drops the switches and access points at these hardware addresses that were only ever heard on a
    /// box port: at no address, and never adopted. Gives what clients must hear.
    fn let_go<'a>(&self, addresses: impl Iterator<Item = &'a str>) -> Result<Vec<Changed>, Error> {
        let (state, items) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let gone: Vec<&SeenInfrastructure> = addresses
            .filter(|address| !state.adopted.contains_key(*address) && !state.retries.contains_key(*address))
            .filter_map(|address| items.iter().find(|i| i.hardware_address == address && i.ip_address.is_none()))
            .collect();
        if gone.is_empty() {
            return Ok(vec![]);
        }
        let before = self.shown()?;
        for SeenInfrastructure { id, hardware_address, .. } in gone {
            self.store().remove_infrastructure(id)?;
            tracing::info!(
                "item {id} ({hardware_address}) is on the internet port's network, not the home's: it is gone"
            );
        }
        Ok(before.changes(self.shown()?))
    }

    /// Whether `address`, heard at `ip_address`, is to be asked what it is there: when it was last
    /// asked at another address, or never since the core started. One that doesn't answer is asked
    /// again only when it is heard at a new address, never on a timer. Kept as asked from now on.
    fn to_ask(&self, address: &str, ip_address: Ipv4Addr) -> bool {
        let has_lan_probes = self.drivers.get().is_some_and(|d| d.lan_probes().next().is_some());
        if self.snmp.is_none() && !has_lan_probes {
            return false;
        }
        let mut asked = self.asked.lock().unwrap_or_else(|p| p.into_inner());
        asked.insert(address.into(), ip_address) != Some(ip_address)
    }

    /// Asks what answers at `ip_address`, in a task of its own, and keeps it as [`Engine::found`]
    /// says, stamped `at`.
    fn ask_soon(&self, address: &str, ip_address: Ipv4Addr, at: jiff::Timestamp) {
        let Some(engine) = self.me.upgrade() else { return };
        let asking = Asking::start(&self.asking);
        let address = address.to_string();
        tokio::spawn(async move {
            let _asking = asking;
            engine.ask(&address, ip_address, at).await;
        });
    }

    /// Keeps `address`, leased `ip_address` under `hostname`, as the switch or access point a
    /// registered driver takes that hostname for (#244), in a task of its own, stamped `at`: nothing
    /// is sent to it. A hostname no driver knows does nothing. Whether one does.
    pub(super) fn recognise_hostname_soon(
        &self,
        address: &str,
        ip_address: Ipv4Addr,
        hostname: &str,
        at: jiff::Timestamp,
    ) -> bool {
        let Some(found) = self.by_hostname(address, ip_address, hostname) else { return false };
        let Some(engine) = self.me.upgrade() else { return true };
        let asking = Asking::start(&self.asking);
        tokio::spawn(async move {
            let _asking = asking;
            if let Err(e) = engine.found(&found, at).await {
                tracing::error!("what asked for {ip_address} wasn't kept: {e}");
            }
        });
        true
    }

    /// What `address`, leased `ip_address` under `hostname`, is found as, by the registered driver
    /// that takes that hostname for a model of its own (#244); `None` for a hostname no driver knows.
    fn by_hostname(&self, address: &str, ip_address: Ipv4Addr, hostname: &str) -> Option<Found> {
        let recognised = self.drivers.get()?.recognise_hostname(hostname)?;
        tracing::info!("{address} asked for an address as {hostname}: a {}, by its hostname", recognised.model);
        Some(Found {
            ip_address,
            hardware_address: address.into(),
            kind: Some(crate::adoption::from_device_kind(recognised.kind)),
            name: recognised.name_prefix.as_deref().map(|prefix| crate::adoption::default_name_with(prefix, address)),
            model: Some(recognised.model),
        })
    }

    /// Asks again what the switch or access point `id`, heard by `address`, is, now that it is read
    /// as one never adopted (#314), in a task of its own: by the hostname it last asked for an
    /// address with, when a driver knows it, or else at its address as one heard there anew
    /// ([`Engine::ask`]). Its model, and its driver with it, follow what it runs now: the same
    /// hardware on other firmware is another model. Nothing for one at no address.
    pub(super) fn recognise_again(&self, id: &InfrastructureId, address: &str) {
        let (ip_address, hostname) = {
            let store = self.store();
            let ip_address = store.seen_infrastructure_item(id).ok().flatten().and_then(|seen| seen.ip_address);
            let hostname = store.leased_hostname(address).ok().flatten();
            (ip_address.and_then(|a| a.parse::<Ipv4Addr>().ok()), hostname)
        };
        let Some(ip_address) = ip_address else { return };
        let Some(engine) = self.me.upgrade() else { return };
        let address = address.to_string();
        let asking = Asking::start(&self.asking);
        tokio::spawn(async move {
            let _asking = asking;
            let hal = engine.connection.lock().await.hal.clone();
            let at = match hal {
                Some(hal) => hal.now().await.map(|reading| reading.now.0),
                None => return,
            };
            let at = match at {
                Ok(at) => at,
                Err(e) => {
                    tracing::warn!("what {address} is couldn't be asked again: {e}");
                    return;
                }
            };
            match hostname.and_then(|hostname| engine.by_hostname(&address, ip_address, &hostname)) {
                Some(found) => {
                    if let Err(e) = engine.found(&found, at).await {
                        tracing::error!("what asked for {ip_address} wasn't kept: {e}");
                    }
                }
                None => {
                    engine.asked.lock().unwrap_or_else(|p| p.into_inner()).insert(address.clone(), ip_address);
                    engine.ask(&address, ip_address, at).await;
                }
            }
        });
    }

    /// Reads what answers at `ip_address`, heard by `address`, and keeps it: over SNMP (with
    /// `public`, or for a trusted device the router's community first, #194), and when SNMP doesn't
    /// answer, through any registered driver that declares `probes_lan`.
    async fn ask(&self, address: &str, ip_address: Ipv4Addr, at: jiff::Timestamp) {
        let communities = match self.communities_of(address) {
            Ok(communities) => communities,
            Err(e) => {
                tracing::warn!("how to ask {address} at {ip_address} what it is couldn't be told: {e}");
                crate::snmp::Communities::public()
            }
        };
        let snmp_found = match &self.snmp {
            Some(snmp) => snmp.read(ip_address, Some(address), &communities).await.map(|(found, _)| found),
            None => None,
        };
        let mut recognised_pin = None;
        let mut found = match snmp_found {
            Some(found) => found,
            None => {
                // Some factory-fresh devices have no SNMP agent. Only probe an address heard on a
                // served network (or a non-127.0.0.1 loopback address in tests/simulator), once,
                // through drivers that declare `probes_lan`.
                let Some(drivers) = self.drivers.get() else { return };
                let local = self.store().state().ok().is_some_and(|s| {
                    let served = |n: crate::state::LanSubnet| n.contains(ip_address) && n.address() != ip_address;
                    s.lan.is_some_and(served)
                        || s.groups.values().any(|g| g.subnet.is_some_and(served))
                        || s.infrastructure_network.is_some_and(|n| served(n.subnet))
                });
                let allowed = local || (ip_address.is_loopback() && ip_address != Ipv4Addr::LOCALHOST);
                if !allowed {
                    return;
                }
                let reach = crate::adoption::Reach::direct(ip_address);
                let mut recognised = None;
                for (_, driver) in drivers.lan_probes() {
                    if let Ok(found) = driver.recognise(&reach).await {
                        recognised = Some(found);
                        break;
                    }
                }
                let Some(recognised) = recognised else { return };
                recognised_pin = recognised.pin;
                let name =
                    recognised.name_prefix.as_deref().map(|prefix| crate::adoption::default_name_with(prefix, address));
                Found {
                    ip_address,
                    hardware_address: address.into(),
                    kind: Some(crate::adoption::from_device_kind(recognised.kind)),
                    name,
                    model: Some(recognised.model),
                }
            }
        };
        if let Some(pin) = recognised_pin {
            self.adoptions().pins.insert(address.to_ascii_lowercase(), pin);
        }
        // If a driver already recognised this trusted device with a more specific model than a
        // later generic SNMP description (which doesn't match that driver), keep the recognised
        // model and kind. One read as never adopted (#314) takes the model another driver knows it for
        // now: the same hardware on other firmware.
        let shut_out = self.adoptions().shut_out.contains_key(&address.to_ascii_lowercase());
        let anew = shut_out && self.catalog().lookup(found.model.as_deref()).is_some();
        if communities.trusted()
            && !anew
            && let Some(existing) = self
                .store()
                .seen_infrastructure()
                .ok()
                .and_then(|items| items.into_iter().find(|i| i.hardware_address == address))
            && let Some((existing_driver, _)) = self.catalog().lookup(existing.model.as_deref())
        {
            let still_matches =
                self.catalog().lookup(found.model.as_deref()).is_some_and(|(m, _)| m.id == existing_driver.id);
            if !still_matches {
                found.model = existing.model;
                found.kind = Some(existing.kind);
            }
        }
        // Anything but a switch or an access point is the device it was heard as.
        let found = match found.kind {
            Some(_) => found,
            None => Found { hardware_address: address.to_string(), ..found },
        };
        if let Err(e) = self.found(&found, at).await {
            tracing::error!("what answered at {ip_address} wasn't kept: {e}");
        }
    }

    /// Keeps what answered over SNMP, stamped `at`, and tells clients: a switch or an access point
    /// as infrastructure, trusted by cable during setup (#203) and once the owner trusts it from
    /// Activate on (#487), anything else as a device, named
    /// as it named itself when nothing named it yet. An access point found brings the Wi-Fi in when
    /// there is none yet ([`Engine::bring_in_wifi`]). Each is placed at the HAL at once, by its hardware
    /// address: in the setup group until Activate, and from then on in its access group (Untrusted
    /// until someone moves it). One heard or leased as a device is no device from then on, and
    /// clients hear every device without it.
    pub(super) async fn found(&self, found: &Found, at: jiff::Timestamp) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        // A forgotten one found again is a new one.
        let renewed = self.come_back_as_new(&conn, |address| address == found.hardware_address).await?;
        self.announce_all(renewed);
        let before = self.shown()?;
        match found.kind {
            Some(kind) => {
                let item = self.store().record_infrastructure(found, kind, at)?;
                tracing::info!(
                    "{} answered at {} as a {}: item {}",
                    found.hardware_address,
                    found.ip_address,
                    kind.as_str(),
                    item.id
                );
                self.announce_all(self.bring_in_wifi()?);
            }
            None => {
                self.store().record_found_device(found, at)?;
            }
        }
        hand_over_saved(&mut conn, self.handing()?).await;
        self.announce_all(before.changes(self.shown()?));
        // A reported switch or access point may be at another address now.
        if found.kind.is_some() {
            self.read_soon();
        }
        Ok(())
    }

    /// Brings the household's Wi-Fi in, with a suggestion drawn once ([`state::WifiSpec::suggested`]), when a
    /// trusted access point out of the Black hole serves it and there is none yet. Trust used to be a
    /// change, which brought it in; one found during setup and reached by cable is trusted from the
    /// moment it is found (#203), with no change, so the appliance brings it in for itself. Before Activate it is saved as
    /// the state; from Activate on it is a revision the appliance makes (`made_by` null), stamped by the
    /// HAL's clock, so that a changeset previewed since sees it, and it waits while the clock isn't
    /// read. Once it is in it stays. Gives what clients must hear: the revision, the Wi-Fi, and the
    /// wizard's step for it.
    pub(super) fn bring_in_wifi(&self) -> Result<Vec<Changed>, Error> {
        let (before, infrastructure) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let serving = derive::wifi_access_points(&before, &infrastructure);
        let first = infrastructure.iter().find(|seen| serving.first() == Some(&seen.id));
        if first.is_none() && !self.onboard() {
            return Ok(vec![]);
        };
        if before.wifi.is_some() {
            return Ok(vec![]);
        }
        let now = self.now();
        let made_at = match (before.activated, &now) {
            (false, _) => None,
            (true, Some(now)) => Some(now.timestamp()),
            (true, None) => return Ok(vec![]),
        };
        let after = state::State { wifi: Some(state::WifiSpec::suggested()), ..before.clone() };
        let mut changed = Vec::new();
        {
            let mut store = self.store();
            match made_at {
                None => store.save_state(&after)?,
                Some(made_at) => {
                    let summary = match first {
                        Some(first) => format!(
                            "Brought in the Wi-Fi for access point \"{}\"",
                            derive::infrastructure_spec(&before, first).name
                        ),
                        None => "Brought in the router's Wi-Fi".into(),
                    };
                    let made = RevisionStatus { made_at, made_by: None, summary, same_as_now: true };
                    changed.push(Changed::Revision(store.save_revision(&after, &made, WindowAfter::Unchanged)?));
                }
            }
        }
        tracing::info!("an access point serves the Wi-Fi: it comes in with a suggestion");
        changed.extend(self.state_changed((&before, now.as_ref()), (&after, now.as_ref()))?);
        Ok(changed)
    }

    /// Keeps the switch or access point `id` as reached over Wi-Fi, as the wiring keeps an extender
    /// or one behind it (#203), so it is trusted only once the owner trusts it; hands the HAL what
    /// follows and tells clients.
    #[cfg(test)]
    pub(super) async fn reached_over_wifi(&self, id: &InfrastructureId) {
        let mut conn = self.connection.lock().await;
        let before = self.shown().unwrap();
        self.store().record_over_wifi(id).unwrap();
        hand_over_saved(&mut conn, self.handing().unwrap()).await;
        self.announce_all(before.changes(self.shown().unwrap()));
    }

    /// Waits until every ask started so far has ended.
    #[cfg(test)]
    pub(super) async fn asked_all(&self) {
        let _ = self.asking.subscribe().wait_for(|running| *running == 0).await;
    }
}

/// One ask running: counted while it lives, even when its task panics.
struct Asking(tokio::sync::watch::Sender<usize>);

impl Asking {
    fn start(asking: &tokio::sync::watch::Sender<usize>) -> Asking {
        asking.send_modify(|running| *running += 1);
        Asking(asking.clone())
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.0.send_modify(|running| *running -= 1);
    }
}
