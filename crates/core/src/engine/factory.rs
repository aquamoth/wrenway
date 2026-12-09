//! Finding switches at a factory address (#213): a fresh OpenWrt switch sits at `192.168.1.1` on the
//! LAN untagged, asks for no address and sends nothing of its own, so the router can't hear it as it
//! hears anything else. The HAL finds every device at that address (`Hal::probe_factory`, from a
//! network namespace of its own, never the LAN's stack), and relays the core's TCP to one of them
//! alone (`Hal::relay`). The core does the TLS through the relay, so it checks the certificate itself.
//!
//! - **When**: with every reading of the switches ([`super::READ_EVERY`]) and as the engine starts
//!   reading, and [`super::SETTLE`] after a hardware address nobody knew is heard, or one is heard
//!   on a box port anew: a switch just plugged in is found within seconds.
//! - **Recognising**: each device that answered is asked, through a relay, without signing in, what
//!   its model's driver asks ([`crate::adoption::Driver::recognise`]): OpenWrt answers in ubus's
//!   JSON-RPC. The certificate it showed is pinned from then on, in memory
//!   ([`crate::adoption::Adoptions::pins`]), until its adoption keeps it. Anything else at that
//!   address (many home routers' factory address) is left alone.
//! - **Recorded** as a switch found at no LAN address, of that model, as one heard on a port is
//!   (#207): trusted as any switch reached by cable (ADR 0003), and read through the relay from then
//!   on, while it is there ([`crate::adoption::Adoptions::at_factory`]).

use std::net::Ipv4Addr;

use wrenway_hal::varlink::Endpoint;

use super::*;
use crate::{
    adoption::{Reach, http::Connector},
    profiles,
    state::InfrastructureKind,
    store::HeardItem,
};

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

    /// A connector to `address` that reaches the device at `hardware_address` there alone, through
    /// the HAL's relay to its HTTPS port.
    pub(super) async fn relay_to(&self, hardware_address: &str, address: Ipv4Addr) -> Result<Connector, String> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| "no HAL is connected".to_string())?;
        let port = self.drivers.get().map_or(adoption::WebPorts::STANDARD.https, |d| d.web().https);
        let relay = hal
            .relay(hardware_address.to_string(), address.to_string(), port)
            .await
            .map_err(|e| format!("the HAL opened no relay to it: {e}"))?;
        let hal_at = self.hal_endpoint.get().cloned().unwrap_or_else(|| Endpoint::loopback(0));
        let endpoint = relay.endpoint(&hal_at).map_err(|e| e.to_string())?;
        Ok(Connector::relayed(address, endpoint))
    }

    /// Probes every factory address a model the router adopts sits at as it comes, recognises what
    /// answers there, and records each recognised as a switch at no LAN address. Nothing while no HAL
    /// is connected, the engine adopts nothing, or an adoption runs: the device it adopts may be
    /// between its factory address and its lease, and nothing else is offered meanwhile anyway.
    pub(super) async fn find_at_factory(&self) {
        let Some(drivers) = self.drivers.get().cloned() else { return };
        if self.adoptions().running.is_some() {
            return;
        }
        let Some(hal) = self.connection.lock().await.hal.clone() else { return };
        let mut found: BTreeMap<String, (Ipv4Addr, String, &'static str)> = BTreeMap::new();
        let mut probed = std::collections::BTreeSet::new();
        for profile in profiles::PROFILES {
            let Some(adoption) = profile.adoption else { continue };
            let (Some(at), Some(driver)) = (adoption.found_at, drivers.driver(adoption.driver)) else { continue };
            let answers = match hal.probe_factory(at.to_string()).await {
                Ok(answers) => answers,
                Err(e) => {
                    tracing::debug!("the HAL didn't probe {at}: {e}");
                    continue;
                }
            };
            probed.insert(at);
            for answer in answers {
                let address = answer.hardware_address.to_ascii_lowercase();
                let on = answer.port.map(|p| format!(" on port {p}")).unwrap_or_default();
                if found.contains_key(&address) {
                    continue;
                }
                let connector = match self.relay_to(&address, at).await {
                    Ok(connector) => connector,
                    Err(e) => {
                        tracing::warn!("{address} answers at {at}{on}, but can't be reached there: {e}");
                        continue;
                    }
                };
                match driver.recognise(&Reach { at, connector, pin: None }).await {
                    Some(pin) => {
                        found.insert(address, (at, pin, profile.model));
                    }
                    None => {
                        tracing::debug!("{address} answers at {at}{on}, but isn't {}: it is left alone", profile.model)
                    }
                }
            }
        }
        {
            let mut adoptions = self.adoptions();
            adoptions.at_factory.retain(|_, at| !probed.contains(at));
            for (address, (at, pin, model)) in &found {
                adoptions.at_factory.insert(address.clone(), *at);
                match adoptions.pins.insert(address.clone(), pin.clone()) {
                    None => tracing::info!("{address} at {at} is {model}: the certificate it showed is pinned"),
                    // Reset to its first boot, it made a new one; nothing the router keeps went to it yet.
                    Some(before) if before != *pin => tracing::warn!(
                        "{address} at {at} shows another certificate than when it was found: reset, it is pinned anew"
                    ),
                    Some(_) => {}
                }
            }
        }
        if found.is_empty() {
            return;
        }
        if let Err(e) = self.record_at_factory(&hal, &found).await {
            tracing::warn!("the switches found at a factory address weren't kept: {e}");
        }
    }

    /// Records each of `found` as a switch at no LAN address, of the model it was recognised as, and
    /// tells clients. Takes the connection lock.
    async fn record_at_factory(
        &self,
        hal: &Arc<dyn Hal>,
        found: &BTreeMap<String, (Ipv4Addr, String, &'static str)>,
    ) -> Result<(), Error> {
        let at = hal.now().await?.now.0;
        let mut conn = self.connection.lock().await;
        let mut changed = self.come_back_as_new(&conn, |address| found.contains_key(address)).await?;
        let before = self.shown()?;
        for (address, (factory, _, model)) in found {
            let item = HeardItem { name: None, model: Some(model), ip_address: None };
            if let Some(new) =
                self.store().record_heard_infrastructure(address, InfrastructureKind::Switch, &item, at)?
            {
                tracing::info!(
                    "{address} answered at its factory address {factory} as {model}: it is a switch, item {}",
                    new.id
                );
            }
        }
        hand_over_saved(&mut conn, self.handing()?).await;
        changed.extend(before.changes(self.shown()?));
        self.announce_all(changed);
        Ok(())
    }
}
