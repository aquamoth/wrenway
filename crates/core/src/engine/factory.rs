//! Finding switches at a factory address (#213): a fresh OpenWrt switch sits at `192.168.1.1` on the
//! LAN untagged, asks for no address and sends nothing of its own, so the router can't hear it as it
//! hears anything else. The HAL finds every device at that address (`Hal::probe_factory`, from a
//! network namespace of its own, never the LAN's stack), and relays the core's TCP to one of them
//! alone (`Hal::relay`). The core checks OpenWrt's certificate through that relay. A GS108T v1
//! at its DHCP fallback uses the same mechanism on port 80 for its HTTP-only web UI.
//!
//! - **When**: with every reading of the switches ([`super::READ_EVERY`]) and as the engine starts
//!   reading, and [`super::SETTLE`] after a hardware address nobody knew is heard, or one is heard
//!   on a box port anew: a switch just plugged in is found within seconds.
//! - **Recognising**: each device that answered is asked, through a relay, what its model's driver
//!   asks ([`crate::adoption::Driver::recognise`]), [`RECOGNISED_AT_ONCE`] at a time: an OpenWrt is
//!   recorded at first boot as a switch or as a router with disabled factory radios suitable
//!   for AP adoption. The certificate it showed is pinned from then on, in memory
//!   ([`crate::adoption::Adoptions::pins`]), until its adoption keeps it. Anything else at that
//!   address, including a router with custom wireless settings, is
//!   logged once and left alone.
//! - **How long**: the probes and the recognising together, [`FIND_WITHIN`] at most, so the readings
//!   that follow never wait longer on them.
//! - **Recorded** as a switch or access point found at no LAN address, of that model, as one heard on a port is
//!   (#207): trusted as any switch reached by cable during setup (ADR 0003), and by the owner from
//!   Activate on (ADR 0026), and read through the relay from then
//!   on, while it is there ([`crate::adoption::Adoptions::at_factory`]). One the router knows as
//!   another model is that hardware on other firmware, as an access point with OpenWrt put on it: it
//!   is taken for what it runs now, and so offered by that driver. Not while it is adopted and may
//!   still answer the router at its own address: then it is another device with its hardware address.

use std::{net::Ipv4Addr, time::Duration};

use futures_util::StreamExt;
use wrenway_hal::varlink::Endpoint;

use super::*;
use crate::{
    adoption::{FactoryProbe, Reach, from_device_kind, http::Connector},
    state::InfrastructureKind,
    store::HeardItem,
};

/// How long finding the switches at the factory addresses may take, probes and recognising together:
/// what is left is looked at again at the next reading.
pub const FIND_WITHIN: Duration = Duration::from_secs(30);

/// How many devices that answered at a factory address are recognised at once.
pub const RECOGNISED_AT_ONCE: usize = 4;

/// What was found at the factory addresses: each recognised device, by hardware address, with its
/// factory probe target, optional pinned credential, model, optional default-name prefix, and kind.
type Found = BTreeMap<String, (FactoryProbe, Option<String>, String, Option<String>, InfrastructureKind)>;

impl Engine {
    /// The HAL's socket is at `endpoint`: a relay the HAL opens beside it is reached from there. Only
    /// the first naming counts; an engine told none reaches only a relay on the loopback.
    pub fn reaches_hal_at(&self, endpoint: Endpoint) {
        let _ = self.hal_endpoint.set(endpoint);
    }

    /// Has the factory addresses probed again shortly ([`SETTLE`]), when a hardware address nobody
    /// knew was heard: it may be a switch at one.
    pub(super) fn probe_soon(&self) {
        if self.drivers.get().is_some() {
            self.probe_soon.notify_one();
        }
    }

    /// A connector to `address` on `port` that reaches the device at `hardware_address` there
    /// alone, through the HAL's relay.
    pub(super) async fn relay_to(
        &self,
        hardware_address: &str,
        address: Ipv4Addr,
        port: u16,
    ) -> Result<Connector, String> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| "no HAL is connected".to_string())?;
        let relay = hal
            .relay(hardware_address.to_string(), address.to_string(), port)
            .await
            .map_err(|e| format!("the HAL opened no relay to it: {e}"))?;
        let hal_at = self.hal_endpoint.get().cloned().unwrap_or_else(|| Endpoint::loopback(0));
        let endpoint = relay.endpoint(&hal_at).map_err(|e| e.to_string())?;
        Ok(Connector::relayed(address, endpoint))
    }

    /// Probes every factory address a registered driver declares, recognises what answers there,
    /// and records each recognised as infrastructure at no LAN address, within [`FIND_WITHIN`].
    /// Nothing while no HAL is connected, no drivers are registered, or an adoption runs: the
    /// device it adopts may be between its factory address and its lease, and nothing else is
    /// offered meanwhile anyway.
    pub(super) async fn find_at_factory(&self) {
        match tokio::time::timeout(FIND_WITHIN, self.find_at_factory_now()).await {
            Ok(()) => {}
            Err(_) => tracing::warn!(
                "the factory addresses weren't probed and recognised within {}s: the rest waits for the next reading",
                FIND_WITHIN.as_secs()
            ),
        }
    }

    async fn find_at_factory_now(&self) {
        let Some(drivers) = self.drivers.get().cloned() else { return };
        if self.adoptions().running.is_some() {
            return;
        }
        let Some(hal) = self.connection.lock().await.hal.clone() else { return };
        let mut found: Found = BTreeMap::new();
        let mut left_alone: BTreeMap<String, String> = BTreeMap::new();
        let mut probed = BTreeSet::new();
        let mut arp_cache: BTreeMap<Ipv4Addr, Option<Vec<wrenway_hal::FactoryAnswer>>> = BTreeMap::new();
        for (manifest, probe, driver) in drivers.factory_probes() {
            let at = probe.address;
            let answers = match arp_cache.get(&at) {
                Some(Some(cached)) => cached.clone(),
                Some(None) => continue,
                None => match hal.probe_factory(at.to_string()).await {
                    Ok(answers) => {
                        arp_cache.insert(at, Some(answers.clone()));
                        answers
                    }
                    Err(e) => {
                        tracing::debug!("the HAL didn't probe {at}: {e}");
                        arp_cache.insert(at, None);
                        continue;
                    }
                },
            };
            probed.insert(probe);
            let mut asked = std::collections::BTreeSet::new();
            let answers: Vec<(String, String)> = answers
                .into_iter()
                .filter_map(|answer| {
                    let address = answer.hardware_address.to_ascii_lowercase();
                    let on = answer.port.map(|p| format!(" on port {p}")).unwrap_or_default();
                    (!found.contains_key(&address) && asked.insert(address.clone())).then_some((address, on))
                })
                .collect();
            let driver = &driver;
            let recognised: Vec<_> = futures_util::stream::iter(answers)
                .map(|(address, on)| async move {
                    let what = match self.relay_to(&address, probe.address, probe.port).await {
                        Ok(connector) => driver.recognise(&Reach { at, connector, pin: None }).await,
                        Err(e) => Err(format!("it can't be reached there: {e}")),
                    };
                    (address, on, what)
                })
                .buffer_unordered(RECOGNISED_AT_ONCE)
                .collect()
                .await;
            for (address, on, what) in recognised {
                match what {
                    Ok(recognised) => {
                        found.insert(
                            address,
                            (
                                probe,
                                recognised.pin,
                                recognised.model,
                                recognised.name_prefix,
                                from_device_kind(recognised.kind),
                            ),
                        );
                    }
                    Err(why) => {
                        left_alone.insert(address, format!("answers at {at}{on}, but isn't {}: {why}", manifest.id));
                    }
                }
            }
        }
        left_alone.retain(|address, _| !found.contains_key(address));
        if let Err(e) = self.record_at_factory(&hal, &found, &probed, left_alone).await {
            tracing::warn!("the switches found at a factory address weren't kept: {e}");
        }
    }

    /// Include the gain or loss of a factory reply in the changes clients hear,
    /// even when the last switch stopped answering and there is nothing to add.
    async fn record_at_factory(
        &self,
        hal: &Arc<dyn Hal>,
        found: &Found,
        probed: &BTreeSet<FactoryProbe>,
        left_alone: BTreeMap<String, String>,
    ) -> Result<(), Error> {
        if found.is_empty() && left_alone.is_empty() && self.adoptions().at_factory.is_empty() {
            return Ok(());
        }
        let mut conn = self.connection.lock().await;
        if !conn.hal.as_ref().is_some_and(|current| Arc::ptr_eq(current, hal)) || self.adoptions().running.is_some() {
            return Ok(());
        }
        let mut changed = self.come_back_as_new(&conn, |address| found.contains_key(address)).await?;
        let before = self.shown()?;
        let seen_items = self.store().seen_infrastructure().unwrap_or_default();
        {
            let mut adoptions = self.adoptions();
            let gone: BTreeSet<String> = adoptions
                .at_factory
                .iter()
                .filter(|(mac, probe)| probed.contains(probe) && !found.contains_key(*mac))
                .map(|(mac, _)| mac.clone())
                .collect();
            adoptions.at_factory.retain(|_, probe| !probed.contains(probe));
            for item in &seen_items {
                if gone.contains(&item.hardware_address.to_ascii_lowercase()) && item.ip_address.is_none() {
                    adoptions.surveys.remove(&item.id);
                }
            }
            for (address, why) in &left_alone {
                // Once for each device and reason, not at every probe.
                if adoptions.left_alone.get(address) != Some(why) {
                    tracing::info!("{address} {why}; it is left alone");
                }
            }
            adoptions.left_alone.retain(|address, _| !found.contains_key(address));
            adoptions.left_alone.extend(left_alone);
            for (address, (probe, pin, model, _, _)) in found {
                let at = probe.address;
                adoptions.at_factory.insert(address.clone(), *probe);
                let Some(pin) = pin else {
                    adoptions.pins.remove(address);
                    continue;
                };
                match adoptions.pins.insert(address.clone(), pin.clone()) {
                    None => tracing::info!("{address} at {at} is {model}: the identity key it showed is pinned"),
                    // Reset to its first boot, it made a new one; nothing the router keeps went to it yet.
                    Some(before) if before != *pin => tracing::warn!(
                        "{address} at {at} shows another identity key than when it was found: reset, it is pinned anew"
                    ),
                    Some(_) => {}
                }
            }
        }
        if found.is_empty() {
            self.announce_all(before.changes(self.shown()?));
            return Ok(());
        }
        let at = hal.now().await?.now.0;
        let state = self.store().state()?;
        for (address, (probe, _, model, name_prefix, kind)) in found {
            let default_name = name_prefix.as_deref().map(|prefix| adoption::default_name_with(prefix, address));
            let known = seen_items.iter().find(|item| item.hardware_address.eq_ignore_ascii_case(address));
            if let Some(known) = known
                && known.model.is_some()
                && self.adoptions().answers_as_factory(&state, &known.id, address)
                && self.store().take_infrastructure_for(address, *kind, model, default_name.as_deref())?
            {
                tracing::info!(
                    "{address} at its factory address {} is {model} now, not {}: item {}",
                    probe.address,
                    known.model.as_deref().unwrap_or_default(),
                    known.id
                );
            }
            let item = HeardItem { name: default_name.as_deref(), model: Some(model.as_str()), ip_address: None };
            if let Some(new) = self.store().record_heard_infrastructure(address, *kind, &item, at)? {
                tracing::info!(
                    "{address} answered at its factory address {} as {model}: item {}",
                    probe.address,
                    new.id
                );
            }
        }
        changed.extend(self.bring_in_wifi()?);
        hand_over_saved(&mut conn, self.handing()?).await;
        changed.extend(before.changes(self.shown()?));
        self.announce_all(changed);
        Ok(())
    }
}
