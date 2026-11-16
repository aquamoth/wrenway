//! The change engine: the one place where the state changes and observations land. After each
//! change it derives the HAL's desired state, hands the HAL every area that changed, and tells
//! every live subscriber what changed.
//!
//! Before Activate there are no revisions (history starts at Activate) and no confirm window;
//! those join here in later slices.
//!
//! Two locks, for two jobs:
//! - `connection` (an async lock) is held for a whole change, HAL calls included, so changes happen one
//!   at a time and areas reach the HAL in the order they were decided;
//! - `store` (a plain lock) is held only for quick, blocking database calls, never across a HAL
//!   call, so reads such as `GET /api/v1/devices` never wait on a slow HAL.

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::broadcast;
use wrenway_hal::{Hal, HalError, Observation};

use crate::{
    derive::{self, Desired},
    refusal::Refusal,
    resources::Device,
    state::{DeviceId, DeviceSpecPatch},
    store::{Store, StoreError},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Hal(#[from] HalError),
}

/// Something that changed, as live subscribers hear it: the resource as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Changed {
    Device(Device),
}

pub struct Engine {
    store: Mutex<Box<dyn Store>>,
    connection: tokio::sync::Mutex<HalConnection>,
    live: broadcast::Sender<Changed>,
}

/// The engine's side of the link to the HAL.
struct HalConnection {
    /// The HAL, while one is connected.
    hal: Option<Arc<dyn Hal>>,
    /// What the HAL was last handed, so that only the areas that changed are handed again. Empty
    /// after a (re)connect, so a new connection gets every area.
    handed: Option<Desired>,
}

impl Engine {
    pub fn new(store: impl Store + 'static) -> Arc<Self> {
        Arc::new(Engine {
            store: Mutex::new(Box::new(store)),
            connection: tokio::sync::Mutex::new(HalConnection { hal: None, handed: None }),
            live: broadcast::channel(256).0,
        })
    }

    /// Every change from now on. Subscribe before reading the current state, so nothing falls in
    /// between.
    pub fn subscribe(&self) -> broadcast::Receiver<Changed> {
        self.live.subscribe()
    }

    pub fn devices(&self) -> Result<Vec<Device>, Error> {
        let store = self.store();
        Ok(derive::devices(&store.state()?, &store.seen_devices()?))
    }

    pub fn device(&self, id: &DeviceId) -> Result<Device, Error> {
        let store = self.store();
        let seen = store.seen_device(id)?.ok_or_else(|| no_device(id))?;
        Ok(derive::device(&store.state()?, &seen))
    }

    /// Changes what people set for a device. The change is saved before this returns.
    pub async fn update_device(&self, id: &DeviceId, patch: &DeviceSpecPatch) -> Result<Device, Error> {
        let mut conn = self.connection.lock().await;
        let (device, desired) = {
            let mut store = self.store();
            let seen = store.seen_device(id)?.ok_or_else(|| no_device(id))?;
            let mut state = store.state()?;
            let current = derive::device(&state, &seen);
            let spec = patch.apply_to(&current.spec)?;
            // Nothing to save when the patch sets nothing, or it is already what people set. A device
            // still on its default spec gets it saved, so a name given to it stays when its hostname
            // changes.
            if *patch == DeviceSpecPatch::default() || state.devices.get(id) == Some(&spec) {
                return Ok(current);
            }
            state.devices.insert(id.clone(), spec);
            store.save_state(&state)?;
            (derive::device(&state, &seen), derive::desired(&state, &store.seen_devices()?))
        };
        // The change is saved, which is what the client asked for. If the HAL can't take it now,
        // it gets every area again when it reconnects.
        if let Err(e) = hand_over(&mut conn, desired).await {
            tracing::warn!("the HAL didn't take the change yet: {e}");
        }
        self.announce(Changed::Device(device.clone()));
        Ok(device)
    }

    /// A HAL connected: from now on it gets every change. It is handed every area right away.
    pub async fn connected(&self, hal: Arc<dyn Hal>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        conn.hal = Some(hal);
        conn.handed = None;
        let desired = self.desired()?;
        hand_over(&mut conn, desired).await?;
        Ok(())
    }

    /// The HAL went away. Changes are still saved, and handed over when one connects again.
    pub async fn disconnected(&self) {
        let mut conn = self.connection.lock().await;
        conn.hal = None;
        conn.handed = None;
    }

    /// Something the HAL saw. Its time is the HAL's clock.
    pub async fn observed(&self, observation: Observation) -> Result<(), Error> {
        let Some(lease) = observation.lease else {
            return Ok(());
        };
        let mut conn = self.connection.lock().await;
        let hal = conn.hal.clone().ok_or_else(|| HalError::Unreachable("no HAL is connected".into()))?;
        let now = hal.now().await?;
        let (device, desired) = {
            let mut store = self.store();
            let seen = store.record_lease(&lease, now)?;
            let state = store.state()?;
            (derive::device(&state, &seen), derive::desired(&state, &store.seen_devices()?))
        };
        let handed = hand_over(&mut conn, desired).await;
        // The device is stored whatever the HAL says, so clients hear of it either way.
        self.announce(Changed::Device(device));
        handed?;
        Ok(())
    }

    fn desired(&self) -> Result<Desired, Error> {
        let store = self.store();
        Ok(derive::desired(&store.state()?, &store.seen_devices()?))
    }

    fn announce(&self, changed: Changed) {
        // Nobody listening is fine.
        let _ = self.live.send(changed);
    }

    fn store(&self) -> MutexGuard<'_, Box<dyn Store>> {
        // A panic while the lock was held can't leave the database half-written (each write is one
        // statement or one transaction), so a poisoned lock is still safe to use.
        self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Hands the HAL each area whose desired state differs from what it was last handed.
async fn hand_over(conn: &mut HalConnection, desired: Desired) -> Result<(), HalError> {
    let Some(hal) = conn.hal.clone() else {
        return Ok(());
    };
    let before = conn.handed.take();
    if before.as_ref().map(|b| &b.reachability) != Some(&desired.reachability) {
        hal.apply_reachability(desired.reachability.clone()).await?;
    }
    conn.handed = Some(desired);
    Ok(())
}

fn no_device(id: &DeviceId) -> Refusal {
    Refusal::not_found("no_such_device", format!("There is no device {id}."))
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{
        Lease, Reachability,
        mock::{Call, MockHal},
    };

    use super::*;
    use crate::{refusal::RefusalKind, state::GroupId, store::SqliteStore};

    async fn connected_engine() -> (Arc<Engine>, Arc<MockHal>) {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone()).await.unwrap();
        (engine, mock)
    }

    fn lease(mac: &str, hostname: &str) -> Observation {
        Observation::lease(Lease {
            hardware_address: mac.into(),
            ip_address: "192.0.2.10".into(),
            hostname: Some(hostname.into()),
        })
    }

    fn rename(name: &str) -> DeviceSpecPatch {
        DeviceSpecPatch { name: Some(name.into()) }
    }

    #[tokio::test]
    async fn a_hal_that_connects_is_handed_every_area() {
        let (engine, first) = connected_engine().await;
        assert_eq!(first.calls(), vec![Call::ApplyReachability(Reachability::default())]);
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.disconnected().await;

        let second = MockHal::new();
        engine.connected(second.clone()).await.unwrap();

        assert_eq!(
            second.calls(),
            vec![Call::ApplyReachability(Reachability { black_hole: vec!["02:00:00:00:00:01".into()] })]
        );
    }

    #[tokio::test]
    async fn a_new_device_lands_in_untrusted_first_seen_by_the_hals_clock() {
        let (engine, mock) = connected_engine().await;
        let hal_time: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
        mock.set_time(hal_time);

        mock.clear_calls();
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        let devices = engine.devices().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].spec.name, "tablet");
        assert_eq!(devices[0].spec.group, GroupId::untrusted());
        assert_eq!(devices[0].status.first_seen, hal_time);
        assert_eq!(devices[0].status.last_seen, hal_time);
        assert_eq!(mock.calls()[0], Call::Now, "the core asked the HAL for the time");
    }

    #[tokio::test]
    async fn a_new_device_is_black_holed_at_the_hal() {
        let (engine, mock) = connected_engine().await;

        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        assert_eq!(mock.reachability().unwrap().black_hole, vec!["02:00:00:00:00:01".to_string()]);
    }

    #[tokio::test]
    async fn a_new_device_is_announced_to_live_subscribers() {
        let (engine, _mock) = connected_engine().await;
        let mut live = engine.subscribe();

        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        let Changed::Device(device) = live.try_recv().unwrap();
        assert_eq!(device, engine.devices().unwrap()[0]);
    }

    #[tokio::test]
    async fn a_device_seen_again_is_announced_but_the_hal_is_handed_nothing_new() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        mock.set_time("2031-01-01T00:00:00Z".parse().unwrap());
        mock.clear_calls();
        let mut live = engine.subscribe();

        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        assert_eq!(mock.calls(), vec![Call::Now], "the core asked the time, and handed over nothing");
        let Changed::Device(device) = live.try_recv().unwrap();
        assert_eq!(device.status.last_seen, "2031-01-01T00:00:00Z".parse().unwrap());
    }

    #[tokio::test]
    async fn a_new_device_is_announced_even_when_the_hal_fails_to_take_the_area() {
        let (engine, mock) = connected_engine().await;
        mock.set_failing(true);
        let mut live = engine.subscribe();

        let result = engine.observed(lease("02:00:00:00:00:01", "tablet")).await;

        assert!(matches!(result, Err(Error::Hal(HalError::Failed(_)))), "{result:?}");
        let Changed::Device(device) = live.try_recv().unwrap();
        assert_eq!(device.spec.name, "tablet");
    }

    #[tokio::test]
    async fn a_device_renamed_to_the_name_it_shows_keeps_it_when_its_hostname_changes() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();

        engine.update_device(&id, &rename("tablet")).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "android-7f3a")).await.unwrap();

        assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
    }

    #[tokio::test]
    async fn a_renamed_device_keeps_its_new_name_and_it_is_announced() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        let renamed = engine.update_device(&id, &rename("Kitchen tablet")).await.unwrap();

        assert_eq!(renamed.spec.name, "Kitchen tablet");
        assert_eq!(engine.device(&id).unwrap(), renamed);
        assert_eq!(live.try_recv().unwrap(), Changed::Device(renamed));
    }

    #[tokio::test]
    async fn a_rename_changes_nothing_at_the_hal() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        mock.clear_calls();

        engine.update_device(&id, &rename("Kitchen tablet")).await.unwrap();

        assert_eq!(mock.calls(), vec![]);
    }

    #[tokio::test]
    async fn a_rename_is_saved_while_no_hal_is_connected_and_handed_over_when_one_connects() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        engine.disconnected().await;

        engine.update_device(&id, &rename("Kitchen tablet")).await.unwrap();
        let later = MockHal::new();
        engine.connected(later.clone()).await.unwrap();

        assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet");
        assert_eq!(later.reachability().unwrap().black_hole, vec!["02:00:00:00:00:01".to_string()]);
    }

    #[tokio::test]
    async fn renaming_a_device_that_does_not_exist_is_refused() {
        let (engine, _mock) = connected_engine().await;

        let err = engine.update_device(&DeviceId("7".into()), &rename("Kitchen tablet")).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!(refusal.kind, RefusalKind::NotFound);
        assert_eq!(refusal.code(), "no_such_device");
    }

    #[tokio::test]
    async fn an_empty_name_is_refused_and_nothing_changes() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        let err = engine.update_device(&id, &rename(" ")).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!(refusal.kind, RefusalKind::Invalid);
        assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
        assert!(live.try_recv().is_err(), "nothing was announced");
    }
}
