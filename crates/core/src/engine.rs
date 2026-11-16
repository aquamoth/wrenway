//! The change engine: the one place where the state changes and observations land. After each
//! change it derives the HAL's desired state, hands the HAL every area that changed, and tells
//! every live subscriber what changed.
//!
//! Before Activate there are no revisions (history starts at Activate) and no confirm window;
//! those join here in later slices.
//!
//! Three locks, for three jobs:
//! - `connection` (an async lock) is held for a whole change, HAL calls included, so changes happen one
//!   at a time and areas reach the HAL in the order they were decided;
//! - `store` (a plain lock) is held only for quick, blocking database calls, never across a HAL
//!   call, so reads such as `GET /api/v1/devices` never wait on a slow HAL;
//! - `upstreams` (a plain lock) guards what the ports see upstream, which is live state kept in
//!   memory, never in the store (see [`Upstreams`]). When both plain locks are needed, `store` is
//!   taken first.

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::broadcast;
use wrenway_hal::{Hal, HalError, Observation};

use crate::{
    derive::{self, Desired},
    observations::Upstreams,
    refusal::Refusal,
    resources::{Device, Wan, WanId},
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
    Wan(Wan),
}

pub struct Engine {
    store: Mutex<Box<dyn Store>>,
    connection: tokio::sync::Mutex<HalConnection>,
    /// What each port sees upstream, as the connected HAL reported it. Forgotten whenever a HAL
    /// connects or goes away, so the WAN check runs again with each HAL connection: after a restart
    /// of the core or the HAL, a cable that moved meanwhile is noticed.
    upstreams: Mutex<Upstreams>,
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
            upstreams: Mutex::new(Upstreams::default()),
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

    /// The WANs: one, on the port the WAN pick chose from what the ports see upstream.
    pub fn wans(&self) -> Result<Vec<Wan>, Error> {
        Ok(derive::wans(&self.upstreams().seen()))
    }

    pub fn wan(&self, id: &WanId) -> Result<Wan, Error> {
        self.wans()?
            .into_iter()
            .find(|w| w.id == *id)
            .ok_or_else(|| Refusal::not_found("no_such_wan", format!("There is no WAN {}.", id.0)).into())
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
            let upstreams = self.upstreams().seen();
            (derive::device(&state, &seen), derive::desired(&state, &store.seen_devices()?, &upstreams))
        };
        // The change is saved, which is what the client asked for. If the HAL can't take it now,
        // it gets every area again when it reconnects.
        if let Err(e) = hand_over(&mut conn, desired).await {
            tracing::warn!("the HAL didn't take the change yet: {e}");
        }
        self.announce(Changed::Device(device.clone()));
        Ok(device)
    }

    /// A HAL connected: from now on it gets every change. It is handed every area right away, and
    /// the WAN check starts afresh with what this HAL reports.
    pub async fn connected(&self, hal: Arc<dyn Hal>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        conn.hal = Some(hal);
        conn.handed = None;
        self.forget_upstreams();
        let desired = self.desired()?;
        hand_over(&mut conn, desired).await?;
        Ok(())
    }

    /// The HAL went away. Changes are still saved, and handed over when one connects again. What
    /// it saw upstream is forgotten: nobody knows what the ports see until a HAL reports it again.
    pub async fn disconnected(&self) {
        let mut conn = self.connection.lock().await;
        conn.hal = None;
        conn.handed = None;
        self.forget_upstreams();
    }

    /// Something the HAL saw. Its time is the HAL's clock.
    pub async fn observed(&self, observation: Observation) -> Result<(), Error> {
        if observation.lease.is_none() && observation.upstream.is_none() {
            return Ok(());
        }
        let mut conn = self.connection.lock().await;
        let hal = conn.hal.clone().ok_or_else(|| HalError::Unreachable("no HAL is connected".into()))?;
        let now = hal.now().await?;
        let mut changed = Vec::new();
        if let Some(lease) = &observation.lease {
            let mut store = self.store();
            let seen = store.record_lease(lease, now)?;
            changed.push(Changed::Device(derive::device(&store.state()?, &seen)));
        }
        if let Some(upstream) = &observation.upstream {
            let mut upstreams = self.upstreams();
            let before = derive::wans(&upstreams.seen());
            upstreams.record(upstream, now);
            changed.extend(wans_changed(before, derive::wans(&upstreams.seen())));
        }
        let handed = hand_over(&mut conn, self.desired()?).await;
        // What was observed is kept whatever the HAL says, so clients hear of it either way.
        for change in changed {
            self.announce(change);
        }
        handed?;
        Ok(())
    }

    /// Forgets what the ports see upstream, and tells live subscribers if that changes the WAN.
    fn forget_upstreams(&self) {
        let mut upstreams = self.upstreams();
        let before = derive::wans(&upstreams.seen());
        upstreams.clear();
        let after = derive::wans(&upstreams.seen());
        drop(upstreams);
        for change in wans_changed(before, after) {
            self.announce(change);
        }
    }

    fn desired(&self) -> Result<Desired, Error> {
        let store = self.store();
        let upstreams = self.upstreams().seen();
        Ok(derive::desired(&store.state()?, &store.seen_devices()?, &upstreams))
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

    fn upstreams(&self) -> MutexGuard<'_, Upstreams> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.upstreams.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The WANs that differ between `before` and `after`, as announcements.
fn wans_changed(before: Vec<Wan>, after: Vec<Wan>) -> impl Iterator<Item = Changed> {
    after.into_iter().filter(move |wan| !before.contains(wan)).map(Changed::Wan)
}

/// Hands the HAL each area whose desired state differs from what it was last handed. Networks go
/// first, since the other areas are about the networks they name.
async fn hand_over(conn: &mut HalConnection, desired: Desired) -> Result<(), HalError> {
    let Some(hal) = conn.hal.clone() else {
        return Ok(());
    };
    let before = conn.handed.take();
    if before.as_ref().map(|b| &b.networks) != Some(&desired.networks) {
        hal.apply_networks(desired.networks.clone()).await?;
    }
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
        Lease, Networks, Reachability, Upstream, UpstreamLease,
        mock::{Call, MockHal},
    };

    use super::*;
    use crate::{refusal::RefusalKind, resources::WanLease, state::GroupId, store::SqliteStore};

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
        assert_eq!(
            first.calls(),
            vec![Call::ApplyNetworks(Networks::default()), Call::ApplyReachability(Reachability::default())]
        );
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.disconnected().await;

        let second = MockHal::new();
        engine.connected(second.clone()).await.unwrap();

        assert_eq!(
            second.calls(),
            vec![
                Call::ApplyNetworks(Networks::default()),
                Call::ApplyReachability(Reachability { black_hole: vec!["02:00:00:00:00:01".into()] })
            ]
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

        let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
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
        let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
        assert_eq!(device.status.last_seen, "2031-01-01T00:00:00Z".parse().unwrap());
    }

    #[tokio::test]
    async fn a_new_device_is_announced_even_when_the_hal_fails_to_take_the_area() {
        let (engine, mock) = connected_engine().await;
        mock.set_failing(true);
        let mut live = engine.subscribe();

        let result = engine.observed(lease("02:00:00:00:00:01", "tablet")).await;

        assert!(matches!(result, Err(Error::Hal(HalError::Failed(_)))), "{result:?}");
        let Ok(Changed::Device(device)) = live.try_recv() else { panic!("a device was announced") };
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

    // ---- the WAN ----

    /// Port `port` sees an upstream that gave the appliance a lease, with the internet or not.
    fn upstream(port: u32, internet: bool) -> Observation {
        Observation::upstream(Upstream {
            port,
            lease: Some(UpstreamLease {
                address: format!("198.51.100.{}", 100 + port),
                gateway: Some("198.51.100.1".into()),
            }),
            internet,
        })
    }

    /// The cable on `port` was pulled.
    fn unplugged(port: u32) -> Observation {
        Observation::upstream(Upstream { port, lease: None, internet: false })
    }

    fn at(minute: u32) -> jiff::Timestamp {
        format!("2030-01-01T10:{minute:02}:00Z").parse().unwrap()
    }

    fn wan_port(mock: &MockHal) -> Option<u32> {
        mock.networks().expect("the HAL was handed the networks").wan
    }

    #[tokio::test]
    async fn with_no_lease_on_any_port_the_hal_is_handed_no_wan() {
        let (engine, mock) = connected_engine().await;

        assert_eq!(wan_port(&mock), None);
        let wans = engine.wans().unwrap();
        assert_eq!(wans.len(), 1, "wans is a collection with one item");
        assert_eq!(wans[0].spec.port, None);
        assert_eq!(wans[0].status.lease, None);
        assert!(!wans[0].status.internet);
    }

    #[tokio::test]
    async fn a_port_with_a_lease_but_no_internet_is_the_wan() {
        let (engine, mock) = connected_engine().await;

        engine.observed(upstream(2, false)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(2));
        let wan = &engine.wans().unwrap()[0];
        assert_eq!(wan.spec.port, Some(2));
        assert_eq!(
            wan.status.lease,
            Some(WanLease { address: "198.51.100.102".into(), gateway: Some("198.51.100.1".into()) })
        );
        assert!(!wan.status.internet);
    }

    #[tokio::test]
    async fn the_wan_follows_which_port_reached_the_internet_first_by_the_hals_clock() {
        let (engine, mock) = connected_engine().await;

        mock.set_time(at(1));
        engine.observed(upstream(1, false)).await.unwrap();
        mock.set_time(at(2));
        engine.observed(upstream(2, false)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(1), "the first port that got a lease");

        mock.set_time(at(3));
        engine.observed(upstream(2, true)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(2), "the first to reach the internet, at once");
        assert!(engine.wans().unwrap()[0].status.internet);

        mock.set_time(at(4));
        engine.observed(upstream(1, true)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(2), "port 1 reached the internet later");

        mock.set_time(at(5));
        engine.observed(upstream(2, false)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(1), "port 2 lost the internet");

        mock.set_time(at(6));
        engine.observed(upstream(2, true)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(1), "port 1 has had the internet since minute 4");
    }

    #[tokio::test]
    async fn moving_the_cable_to_another_port_moves_the_wan() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(1, true)).await.unwrap();

        engine.observed(unplugged(1)).await.unwrap();
        assert_eq!(wan_port(&mock), None);
        assert_eq!(engine.wans().unwrap()[0].status.lease, None);

        engine.observed(upstream(2, true)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(2));
    }

    #[tokio::test]
    async fn a_change_to_the_wan_is_announced_and_a_report_that_changes_nothing_is_not() {
        let (engine, _mock) = connected_engine().await;
        let mut live = engine.subscribe();

        engine.observed(upstream(2, false)).await.unwrap();
        let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
        assert_eq!(wan, engine.wans().unwrap()[0]);

        engine.observed(upstream(2, false)).await.unwrap();
        assert!(live.try_recv().is_err(), "nothing was announced");

        engine.observed(upstream(2, true)).await.unwrap();
        let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
        assert!(wan.status.internet);
    }

    #[tokio::test]
    async fn a_hal_that_connects_again_runs_the_check_again() {
        let (engine, _first) = connected_engine().await;
        engine.observed(upstream(1, true)).await.unwrap();
        engine.disconnected().await;

        // While the cable moves, no HAL is there to see it; the next HAL reports what is there now.
        let second = MockHal::new();
        engine.connected(second.clone()).await.unwrap();
        assert_eq!(wan_port(&second), None, "what the first HAL saw is forgotten");
        engine.observed(upstream(2, true)).await.unwrap();

        assert_eq!(wan_port(&second), Some(2));
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(2));
    }
}
