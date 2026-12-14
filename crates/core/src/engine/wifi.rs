//! Reconcile adopted radios independently of the slower wiring survey. Never
//! send household credentials to a factory address or to an unpinned endpoint.
use super::*;
use crate::{
    adoption::{Reach, openwrt::wifi::Household},
    profiles,
    resources::RadioStatus,
};
use std::time::Duration;

impl Engine {
    pub(super) fn wifi_in(&self, state: &state::State, seen: &[SeenInfrastructure]) -> Option<Wifi> {
        let mut wifi = derive::wifi(state, seen)?;
        if self.onboard() {
            wifi.status.access_points.insert(0, crate::wiring::appliance());
        }
        Some(wifi)
    }

    pub(super) fn wifi_still_applying(&self) -> Result<bool, Error> {
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let Some(wifi) = state.wifi.as_ref() else { return Ok(false) };
        let trusted = derive::wifi_access_points(&state, &seen);
        let live = self.adoptions();
        Ok(seen.iter().any(|ap| {
            trusted.contains(&ap.id)
                && !ap.over_wifi
                && ap.model.as_deref() == Some(profiles::OPENWRT_AP)
                && state.adopted.get(&ap.hardware_address.to_ascii_lowercase()).is_some_and(|a| a.certificate.is_some())
                && (live.rejected_wifi.contains(&ap.id) || live.radios.get(&ap.id).is_none_or(|(spec, _)| spec != wifi))
        }))
    }

    pub(super) fn refresh_groups(
        &self,
        before: &state::State,
        after: &state::State,
        aps: &[SeenInfrastructure],
    ) -> Result<(), Error> {
        if !before.activated || !after.activated || (before.devices == after.devices && before.groups == after.groups) {
            return Ok(());
        }
        let devices = self.store().seen_devices()?;
        let placement = |state: &state::State, device: &SeenDevice| {
            let group = derive::device_spec(state, device).group;
            derive::group(state, &group, None).and_then(|g| g.spec.vlan)
        };
        let until = tokio::time::Instant::now() + Duration::from_secs(31);
        let moved: BTreeMap<_, _> = devices
            .iter()
            .filter(|d| placement(before, d) != placement(after, d))
            .flat_map(|d| d.hardware_addresses.iter().map(|mac| (mac.clone(), until)))
            .collect();
        if moved.is_empty() {
            return Ok(());
        }
        let mut live = self.adoptions();
        for ap in aps.iter().filter(|ap| {
            ap.model.as_deref() == Some(profiles::OPENWRT_AP)
                && after.adopted.contains_key(&ap.hardware_address.to_ascii_lowercase())
        }) {
            live.moved_stations.entry(ap.id.clone()).or_default().extend(moved.clone());
        }
        self.wifi_changed.notify_one();
        Ok(())
    }

    pub async fn keep_wifi(self: Arc<Self>) {
        loop {
            if let Err(e) = self.sync_wifi().await {
                tracing::warn!("couldn't check access points: {e}");
            }
            tokio::select! {
                ()=self.wifi_changed.notified()=>{},
                ()=tokio::time::sleep(Duration::from_secs(15))=>{},
            }
        }
    }

    async fn sync_wifi(&self) -> Result<(), Error> {
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let Some(house) = Household::from_state(&state) else { return Ok(()) };
        let Some(driver) = self.driver_for(Some(profiles::OPENWRT_AP)) else { return Ok(()) };
        let trusted = derive::wifi_access_points(&state, &seen);
        let aps = seen.iter().filter(|ap| {
            trusted.contains(&ap.id) && !ap.over_wifi && ap.model.as_deref() == Some(profiles::OPENWRT_AP)
        });
        let work = aps.filter_map(|ap| {
            let adopted = state.adopted.get(&ap.hardware_address.to_ascii_lowercase())?;
            let pin = adopted.certificate.clone()?;
            let driver = &driver;
            let mut house = house.clone();
            house.moved = self.adoptions().moved_stations.get(&ap.id).cloned().unwrap_or_default();
            Some(async move {
                let Some(at) = ap.address() else { return (&ap.id, Ok(None), house.moved) };
                let reach = Reach { pin: Some(pin), ..Reach::direct(at) };
                let result = tokio::time::timeout(
                    Duration::from_secs(25),
                    driver.configure_wifi(&reach, &adopted.admin_password, &house),
                )
                .await;
                let result = result.unwrap_or_else(|_| Err(adoption::Failure::new("timed out checking Wi-Fi")));
                (&ap.id, result, house.moved)
            })
        });
        futures_util::future::try_join_all(work.map(|job| async {
            let (id, applied, moved) = job.await;
            let _conn = self.connection.lock().await;
            if !house.active {
                self.adoptions().radios.remove(id);
                self.adoptions().rejected_wifi.remove(id);
                return Ok(());
            }
            let before = self.shown()?;
            {
                let mut live = self.adoptions();
                let applied = match applied {
                    Ok(applied) => {
                        if applied.is_some()
                            && let Some(pending) = live.moved_stations.get_mut(id)
                        {
                            pending.retain(|mac, until| moved.get(mac) != Some(until));
                        }
                        live.rejected_wifi.remove(id);
                        applied
                    }
                    Err(e) => {
                        tracing::warn!("access point {id}: {e}");
                        live.rejected_wifi.insert(id.clone());
                        None
                    }
                };
                let previous = live.radios.get(id);
                let current = previous.is_some_and(|(spec, _)| *spec == house.wifi);
                let mut status = RadioStatus {
                    current: applied.is_some(),
                    group_vlans: previous.and_then(|(_, s)| s.group_vlans),
                    restored: current && previous.is_some_and(|(_, s)| s.restored),
                };
                if let Some(result) = applied {
                    status.group_vlans = Some(result.grouped);
                    if result.changed && current && previous.is_some_and(|(_, s)| s.current) {
                        status.restored = true;
                        tracing::warn!("restored the shared Wi-Fi on access point {id}");
                    }
                }
                live.radios.insert(id.clone(), (house.wifi.clone(), status));
            }
            self.announce_all(before.changes(self.shown()?));
            Ok::<_, Error>(())
        }))
        .await?;
        Ok(())
    }
}
