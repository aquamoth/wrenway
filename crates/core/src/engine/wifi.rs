//! Reconcile adopted radios independently of the slower wiring survey. Never
//! send household credentials to a factory address or to an unpinned endpoint
//! when the driver requires pinning.
use std::time::Duration;

use super::*;
use crate::{
    adoption::{
        FeatureSupport, HouseholdWifi, MovedStation, Reach, WifiApplied, WifiCapabilities, from_wifi_capabilities,
        household_wifi,
    },
    resources::RadioStatus,
    state::WifiSpec,
};

/// How long setting the shared Wi-Fi on one access point may take, its adoption's first time too:
/// a backstop, since each driver bounds its own commands, and some units take long to reconfigure
/// their radios (a Zyxel NWA took 10 to 20 seconds each time it left a radio's settings).
pub(super) const WIFI_WITHIN: Duration = Duration::from_secs(300);

/// How often the Wi-Fi loop sets the shared Wi-Fi on each adopted access point, besides at once on
/// a change ([`Engine::keep_wifi`]).
pub const WIFI_EVERY: Duration = Duration::from_secs(15);

/// What an access point's radios show after an attempt to set the shared Wi-Fi `spec` on it, with
/// its model's `caps`: `applied` when it answered, why not otherwise; `previous` is what they showed
/// before, for the same Wi-Fi or another. `again`: it is what the access point was last set to, so one
/// that had to change was changed by hand; else a device may have moved to another group.
pub(super) fn radio_status(
    caps: &WifiCapabilities,
    previous: Option<&(WifiSpec, RadioStatus)>,
    spec: &WifiSpec,
    again: bool,
    applied: Result<&WifiApplied, &str>,
) -> RadioStatus {
    let current = previous.is_some_and(|(was, _)| was == spec);
    let before = previous.map(|(_, status)| status);
    let mut status = RadioStatus {
        current: applied.is_ok(),
        updating: false,
        failure: applied.err().map(str::to_string),
        group_vlans: if caps.group_vlans == FeatureSupport::Unsupported {
            Some(false)
        } else {
            before.and_then(|s| s.group_vlans)
        },
        fast_handover: if caps.fast_handover == FeatureSupport::Unsupported {
            Some(false)
        } else {
            before.and_then(|s| s.fast_handover)
        },
        restored: caps.restores_hand_edits && current && before.is_some_and(|s| s.restored),
        capabilities: Some(from_wifi_capabilities(caps)),
    };
    if let Ok(result) = applied {
        if caps.group_vlans != FeatureSupport::Unsupported {
            status.group_vlans = Some(result.group_vlans);
        }
        if caps.fast_handover != FeatureSupport::Unsupported {
            status.fast_handover = Some(result.fast_handover);
        }
        if caps.restores_hand_edits && result.changed && again && current && before.is_some_and(|s| s.current) {
            status.restored = true;
        }
    }
    status
}

impl Engine {
    pub(super) fn wifi_in(&self, state: &state::State, seen: &[SeenInfrastructure]) -> Option<Wifi> {
        let mut wifi = derive::wifi(state, seen)?;
        if let Some(built_in) = self.built_in() {
            if wifi.spec.on_router {
                wifi.status.access_points.insert(0, crate::wiring::appliance());
            }
            wifi.status.built_in = Some(built_in);
        }
        Some(wifi)
    }

    /// The shared Wi-Fi as an access point is set to it, with each device's place
    /// ([`crate::adoption::household_wifi`]).
    pub(super) fn household_wifi(&self, state: &state::State) -> Result<Option<HouseholdWifi>, Error> {
        let (devices, infrastructure) = {
            let store = self.store();
            (store.seen_devices()?, store.seen_infrastructure()?)
        };
        let ports = self.ports().clone().unwrap_or_default();
        // The recovery admits a device on a cable alone, never one behind an access point.
        let dhcp = derive::dhcp(state, &ports, &devices, &infrastructure, None);
        Ok(household_wifi(state, &derive::radius(state, &dhcp, &infrastructure, None)))
    }

    pub(super) fn wifi_still_applying(&self) -> Result<bool, Error> {
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let Some(wifi) = state.wifi.as_ref().map(WifiSpec::for_access_points) else { return Ok(false) };
        let catalog = self.catalog();
        let trusted = derive::wifi_access_points(&state, &seen);
        let online = self.online().clone();
        let live = self.adoptions();
        Ok(seen.iter().any(|ap| {
            let Some((manifest, _)) = catalog.wifi_capabilities(ap.model.as_deref()) else { return false };
            trusted.contains(&ap.id)
                && !ap.over_wifi
                && online.contains(&ap.hardware_address)
                && crate::adoption::kept(&state, &live, &ap.id, &ap.hardware_address)
                    .is_some_and(|a| !manifest.requires_pin || a.pin.is_some())
                && (live.rejected_wifi.contains(&ap.id)
                    || live.radios.get(&ap.id).is_none_or(|(spec, _)| *spec != wifi))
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
        let placed_anew: Vec<&SeenDevice> =
            devices.iter().filter(|device| placement(before, device) != placement(after, device)).collect();
        if placed_anew.is_empty() {
            return Ok(());
        }
        // One the open door lets in joined on the group's VLAN already, where its access point asked
        // RADIUS: its address shows it (#451). Taking it off would only keep it off the Wi-Fi a while.
        let door = self.door();
        let is_there = |device: &SeenDevice| {
            let Some(door) = door.as_ref().filter(|door| door.lets_in(before, device)) else { return false };
            let address = device.ip_address.as_deref().and_then(|address| address.parse().ok());
            derive::group_subnet(after, &door.group).zip(address).is_some_and(|(subnet, at)| subnet.contains(at))
        };
        let until = tokio::time::Instant::now() + Duration::from_secs(31);
        let moved: BTreeMap<_, _> = placed_anew
            .into_iter()
            .filter(|device| !is_there(device))
            .flat_map(|d| d.hardware_addresses.iter().map(|mac| (mac.clone(), until)))
            .collect();
        let catalog = self.catalog();
        let mut live = self.adoptions();
        for ap in aps.iter().filter(|ap| {
            catalog
                .wifi_capabilities(ap.model.as_deref())
                .is_some_and(|(_, caps)| caps.group_vlans != FeatureSupport::Unsupported)
                && crate::adoption::adopted(after, &ap.id, &ap.hardware_address).is_some()
        }) {
            live.moved_stations.entry(ap.id.clone()).or_default().extend(moved.clone());
        }
        self.wifi_changed.notify_one();
        Ok(())
    }

    /// Sets the shared Wi-Fi on each adopted access point at once on a change, and `every` so often.
    pub async fn keep_wifi(self: Arc<Self>, every: Duration) {
        loop {
            if let Err(e) = self.sync_wifi().await {
                tracing::warn!("couldn't check access points: {e}");
            }
            tokio::select! {
                ()=self.wifi_changed.notified()=>{},
                ()=tokio::time::sleep(every)=>{},
            }
        }
    }

    /// Sets the shared Wi-Fi on every adopted access point once ([`Engine::keep_wifi`]).
    pub(super) async fn sync_wifi(&self) -> Result<(), Error> {
        let Some(registry) = self.drivers.get() else { return Ok(()) };
        let _one_round = self.setting_wifi.lock().await;
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let Some(wifi_spec) = state.wifi.as_ref().map(WifiSpec::for_access_points) else { return Ok(()) };
        let Some(base_house) = self.household_wifi(&state)? else { return Ok(()) };
        let trusted = derive::wifi_access_points(&state, &seen);
        let now = tokio::time::Instant::now();
        // One offline is left until it is back (#260): what it showed is forgotten, so that it shows
        // its Wi-Fi under way then, until this sets it.
        let online = self.online().clone();
        {
            let mut live = self.adoptions();
            for ap in seen.iter().filter(|ap| !online.contains(&ap.hardware_address)) {
                live.radios.remove(&ap.id);
                live.rejected_wifi.remove(&ap.id);
                live.missed_wifi.remove(&ap.id);
            }
        }
        // Not one that refused the password kept for it (#296), nor one being upgraded (#416).
        let (shut_out, running) = {
            let live = self.adoptions();
            (live.shut_out.clone(), live.running.as_ref().map(|running| running.item.clone()))
        };
        let work = seen
            .iter()
            .filter(|ap| trusted.contains(&ap.id) && !ap.over_wifi && online.contains(&ap.hardware_address))
            .filter(|ap| running.as_ref() != Some(&ap.id))
            .filter_map(|ap| {
                let (manifest, caps, driver) = registry.wifi_driver(ap.model.as_deref())?;
                let mac = ap.hardware_address.to_ascii_lowercase();
                let adopted =
                    crate::adoption::adopted(&state, &ap.id, &mac).filter(|_| !shut_out.contains_key(&mac))?;
                if manifest.requires_pin && adopted.pin.is_none() {
                    return None;
                }
                let pin = adopted.pin.clone();
                let moved_deadlines = self.adoptions().moved_stations.get(&ap.id).cloned().unwrap_or_default();
                let moved_stations: Vec<MovedStation> = moved_deadlines
                    .iter()
                    .filter_map(|(mac, until)| {
                        let ban_ms = until.saturating_duration_since(now).as_millis() as u64;
                        (ban_ms > 0).then(|| MovedStation { hardware_address: mac.clone(), ban_ms })
                    })
                    .collect();
                let mut house = base_house.clone();
                house.moved_stations = moved_stations;
                let password = adopted.admin_password.clone();
                Some(async move {
                    let Some(at) = ap.address() else { return (ap, caps, Ok(None), moved_deadlines) };
                    let reach = Reach { pin, ..Reach::direct(at) };
                    let result =
                        tokio::time::timeout(WIFI_WITHIN, driver.configure_wifi(&reach, &password, &house)).await;
                    let result = result.unwrap_or_else(|_| Err(adoption::Failure::new("it took too long")));
                    (ap, caps, result, moved_deadlines)
                })
            });
        futures_util::future::try_join_all(work.map(|job| async {
            let (ap, caps, applied, moved) = job.await;
            let id = &ap.id;
            let _conn = self.connection.lock().await;
            if !base_house.active {
                let mut live = self.adoptions();
                live.radios.remove(id);
                live.rejected_wifi.remove(id);
                live.missed_wifi.remove(id);
                return Ok(());
            }
            let before = self.shown()?;
            // It refused the password kept for it (#296): it is set no more until it is adopted again.
            if let Err(e) = &applied
                && e.was_refused()
            {
                tracing::warn!("access point {id}: {e}");
                {
                    let mut live = self.adoptions();
                    live.radios.remove(id);
                    live.rejected_wifi.remove(id);
                    live.missed_wifi.remove(id);
                }
                self.shut_out(id, &ap.hardware_address, ShutOut::Refused);
                self.announce_all(before.changes(self.shown()?));
                return Ok(());
            }
            {
                let mut live = self.adoptions();
                let live = &mut *live;
                let applied = match applied {
                    Ok(applied) => {
                        if applied.is_some()
                            && let Some(pending) = live.moved_stations.get_mut(id)
                        {
                            pending.retain(|mac, until| moved.get(mac) != Some(until));
                        }
                        live.rejected_wifi.remove(id);
                        applied.ok_or_else(|| "it didn't answer".to_string())
                    }
                    Err(e) => {
                        tracing::warn!("access point {id}: {e}");
                        live.rejected_wifi.insert(id.clone());
                        Err(e.to_string())
                    }
                };
                let again = live.wifi_set.get(id) == Some(&base_house);
                if applied.is_ok() {
                    live.wifi_set.insert(id.clone(), base_house.clone());
                }
                let previous = live.radios.get(id);
                let mut status =
                    radio_status(caps, previous, &wifi_spec, again, applied.as_ref().map_err(String::as_str));
                // One that fails once is tried again before its failure shows (#297): it shows what
                // it showed of this Wi-Fi, or this Wi-Fi under way.
                if applied.is_ok() {
                    live.missed_wifi.remove(id);
                } else if live.missed_wifi.insert(id.clone()) {
                    status = match previous {
                        Some((spec, shown)) if *spec == wifi_spec => shown.clone(),
                        _ => RadioStatus { updating: true, failure: None, ..status },
                    };
                }
                if status.restored && !previous.is_some_and(|(_, s)| s.restored) {
                    tracing::warn!("restored the shared Wi-Fi on access point {id}");
                }
                live.radios.insert(id.clone(), (wifi_spec.clone(), status));
            }
            self.announce_all(before.changes(self.shown()?));
            Ok::<_, Error>(())
        }))
        .await?;
        Ok(())
    }
}
