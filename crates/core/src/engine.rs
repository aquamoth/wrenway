//! The change engine: the one place where the state changes and observations land. After each
//! change it derives the HAL's desired state, hands the HAL every area that changed, and tells
//! every live subscriber what changed.
//!
//! History starts at Activate ([`Engine::activate`]), which saves revision 1. The wizard's saves
//! before it are not revisions. Making every later change a revision, and the confirm window, join
//! here in later slices, the way [`Engine::activate`] describes.
//!
//! Three locks, for three jobs:
//! - `connection` (an async lock) is held for a whole change, HAL calls included, so changes happen one
//!   at a time and areas reach the HAL in the order they were decided;
//! - `store` (a plain lock) is held only for quick, blocking database calls, never across a HAL
//!   call, so reads such as `GET /api/v1/devices` never wait on a slow HAL;
//! - `ports` (a plain lock) guards the box's ports as the HAL sees them, which is live state kept in
//!   memory, never in the store (see [`Ports`]). When both plain locks are needed, `store` is taken
//!   first.

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::broadcast;
use wrenway_hal::{Hal, HalError, Observation};

use crate::{
    credentials,
    derive::{self, Desired},
    observations::{PortLeases, Ports},
    refusal::Refusal,
    resources::{Account, Author, Device, Revision, RevisionStatus, Setup, Wan, WanId},
    state::{self, AccountId, DeviceId, DeviceSpecPatch, GroupId, Role, SetupSpecPatch, WanSpecPatch},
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
    /// The box's ports and what each sees upstream, as the connected HAL named and reported them;
    /// `None` while no HAL is connected, since then nobody can tell. Started afresh whenever a HAL
    /// connects, so the WAN check runs again with each HAL connection: after a restart of the core
    /// or the HAL, a cable that moved meanwhile is noticed.
    ports: Mutex<Option<Ports>>,
    live: broadcast::Sender<Changed>,
    /// How many password hashes may be worked out at once (see [`HASHES_AT_ONCE`]).
    hashing: tokio::sync::Semaphore,
}

/// How many password hashes the engine works out at once. Each takes 19 MiB of memory and tens of
/// milliseconds of CPU, and signing in needs no session, so without a limit anyone on the network
/// could start enough sign-ins at once to run a small router out of memory. Past the limit, a
/// sign-in waits its turn.
const HASHES_AT_ONCE: usize = 2;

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
            ports: Mutex::new(None),
            live: broadcast::channel(256).0,
            hashing: tokio::sync::Semaphore::new(HASHES_AT_ONCE),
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

    /// The WANs: one, on the port set by hand, or else the one the WAN pick chose from what the
    /// ports see upstream.
    pub fn wans(&self) -> Result<Vec<Wan>, Error> {
        let state = self.store().state()?;
        Ok(derive::wans(&state, self.ports().as_ref()))
    }

    pub fn wan(&self, id: &WanId) -> Result<Wan, Error> {
        Ok(find_wan(self.wans()?, id)?)
    }

    /// Changes what people set for a WAN: the owner makes a port the WAN by hand. From then on the
    /// WAN stays on that port whatever the ports see, and the HAL is handed the new WAN at once. The
    /// change is saved before this returns, so it survives a restart.
    pub async fn update_wan(&self, id: &WanId, patch: &WanSpecPatch) -> Result<Wan, Error> {
        let mut conn = self.connection.lock().await;
        let (wan, desired) = {
            let mut store = self.store();
            let mut state = store.state()?;
            let ports = self.ports().clone();
            let current = find_wan(derive::wans(&state, ports.as_ref()), id)?;
            let by_hand = patch.apply_to(state.wan_port, ports.as_ref().map(|p| p.all.as_slice()))?;
            // Nothing to save when it is already the choice. The port the appliance picked by
            // itself is saved when it is chosen by hand, so it no longer moves.
            if by_hand == state.wan_port {
                return Ok(current);
            }
            state.wan_port = by_hand;
            store.save_state(&state)?;
            let wan = find_wan(derive::wans(&state, ports.as_ref()), id)?;
            (wan, derive::desired(&state, &store.seen_devices()?, &ports.unwrap_or_default()))
        };
        self.saved(&mut conn, desired, Changed::Wan(wan.clone())).await;
        Ok(wan)
    }

    /// Changes what people set for a device. The change is saved before this returns.
    pub async fn update_device(&self, id: &DeviceId, patch: &DeviceSpecPatch) -> Result<Device, Error> {
        let mut conn = self.connection.lock().await;
        let (device, desired) = {
            let mut store = self.store();
            let seen = store.seen_device(id)?.ok_or_else(|| no_device(id))?;
            let mut state = store.state()?;
            let current = derive::device(&state, &seen);
            let spec = patch.apply_to(&current.spec, &GroupId::built_in())?;
            // Nothing to save when the patch sets nothing, or it is already what people set. A device
            // still on its default spec gets it saved, so a name given to it stays when its hostname
            // changes.
            if *patch == DeviceSpecPatch::default() || state.devices.get(id) == Some(&spec) {
                return Ok(current);
            }
            state.devices.insert(id.clone(), spec);
            store.save_state(&state)?;
            let ports = self.ports().clone().unwrap_or_default();
            (derive::device(&state, &seen), derive::desired(&state, &store.seen_devices()?, &ports))
        };
        self.saved(&mut conn, desired, Changed::Device(device.clone())).await;
        Ok(device)
    }

    // ---- first boot: the wizard's place, the root account and sessions ----

    pub fn setup(&self) -> Result<Setup, Error> {
        let store = self.store();
        Ok(derive::setup(&store.state()?, &store.wizard_place()?))
    }

    /// Moves the wizard. Its place is saved before this returns, so it resumes there after a
    /// restart. Nothing reaches the HAL: the place is the wizard's alone. Once the appliance is
    /// activated the wizard is gone, and it doesn't move.
    pub fn update_setup(&self, patch: &SetupSpecPatch) -> Result<Setup, Error> {
        // The store stays locked from the check to the save, so an Activate can't fall in between.
        let mut store = self.store();
        let state = store.state()?;
        state::check_wizard_open(&state)?;
        let mut place = store.wizard_place()?;
        if let Some(step) = patch.step {
            place = place.moved_to(step, state.password_saved())?;
            store.save_wizard_place(&place)?;
        }
        Ok(derive::setup(&state, &place))
    }

    /// Activates the appliance: the end of first boot. It needs only the admin password, and runs
    /// once. `by` is who asks; `None` when nobody is signed in, which is refused.
    ///
    /// In one step it fixes the WAN where it is now (the port set by hand or picked, or none), marks
    /// the state activated, and saves that state as revision 1, stamped by the HAL's clock: history
    /// starts here, with a working network. Then the HAL is handed what follows: every device routed
    /// as its access group says. The revision is saved even when the HAL can't take it now; a HAL
    /// that connects later gets it.
    ///
    /// **How a change becomes a revision** (so far only Activate makes one; every applied change will,
    /// once a later slice makes it so): under the connection lock, take the time from the HAL, change
    /// the state, and save it with [`Store::save_revision`], which keeps the current state and its
    /// revision in one transaction.
    pub async fn activate(&self, by: Option<Author>) -> Result<Revision, Error> {
        let mut conn = self.connection.lock().await;
        state::check_activate(&self.store().state()?)?;
        let by = by.ok_or_else(Refusal::not_signed_in)?;
        // While no HAL is connected there is no clock to stamp the revision with, and nobody knows
        // what the ports see, so the WAN couldn't be fixed.
        let hal = conn.hal.clone().ok_or_else(|| {
            Refusal::invalid(
                "no_hal",
                "The appliance can't reach its hardware right now, so it can't be activated. Try again in a moment.",
            )
        })?;
        let made_at = hal.now().await?;
        let (revision, desired) = {
            let mut store = self.store();
            let mut state = store.state()?;
            let ports = self.ports().clone().unwrap_or_default();
            state.wan_port = derive::wan_port(&state, Some(&ports.leases));
            state.activated = true;
            let made = RevisionStatus { made_at, made_by: by, summary: "Activated".into() };
            let revision = store.save_revision(&state, &made)?;
            (revision, derive::desired(&state, &store.seen_devices()?, &ports))
        };
        hand_over_saved(&mut conn, desired).await;
        Ok(revision)
    }

    /// Every revision, oldest first. Empty until Activate.
    pub fn revisions(&self) -> Result<Vec<Revision>, Error> {
        Ok(self.store().revisions()?)
    }

    /// Whether the admin password is saved. From then on every request needs a session.
    pub fn password_saved(&self) -> Result<bool, Error> {
        Ok(self.store().state()?.password_saved())
    }

    /// The account signed in by the session with this token, if it is one.
    pub fn session_account(&self, token: &str) -> Result<Option<AccountId>, Error> {
        Ok(self.store().session_account(&credentials::token_hash(token))?)
    }

    pub fn account(&self, id: &AccountId) -> Result<Account, Error> {
        let state = self.store().state()?;
        let account = state.accounts.get(id).ok_or_else(|| no_account(id))?;
        Ok(derive::account(id, account))
    }

    pub fn accounts(&self) -> Result<Vec<Account>, Error> {
        Ok(self.store().state()?.accounts.iter().map(|(id, account)| derive::account(id, account)).collect())
    }

    /// Gives an account a new password. Every session stays signed in.
    pub async fn change_password(&self, id: &AccountId, password: &str) -> Result<Account, Error> {
        state::check_password(password)?;
        if !self.store().state()?.accounts.contains_key(id) {
            return Err(no_account(id).into());
        }
        let hash = self.hash_password(password).await;
        let mut conn = self.connection.lock().await;
        let (account, desired) = {
            let mut store = self.store();
            let mut state = store.state()?;
            let saved = state.accounts.get_mut(id).ok_or_else(|| no_account(id))?;
            saved.password_hash = hash;
            let account = derive::account(id, saved);
            store.save_state(&state)?;
            (account, derive::desired(&state, &store.seen_devices()?, &self.ports().clone().unwrap_or_default()))
        };
        hand_over_saved(&mut conn, desired).await;
        Ok(account)
    }

    /// Signs in to an account with its password: a new session, whose token it answers with.
    pub async fn sign_in(&self, id: &AccountId, password: &str) -> Result<String, Error> {
        let hash = {
            let state = self.store().state()?;
            let account = state.accounts.get(id).ok_or_else(|| no_account(id))?;
            account.password_hash.clone()
        };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        let (token, token_hash) = credentials::new_session();
        self.store().add_session(&token_hash, id)?;
        Ok(token)
    }

    /// Saves the admin password, which creates the root account, and starts a session for the
    /// browser that saved it. It answers with the account and the new session's token. Refused
    /// when the root account exists already: from then on its password is changed, not saved.
    pub async fn save_password(&self, password: &str) -> Result<(Account, String), Error> {
        state::check_password(password)?;
        let hash = self.hash_password(password).await;
        let mut conn = self.connection.lock().await;
        let (account, token, desired) = {
            let mut store = self.store();
            let mut state = store.state()?;
            let root = AccountId::root();
            if state.accounts.contains_key(&root) {
                return Err(Refusal::conflict(
                    "password_saved",
                    "The admin password is saved already. Change it on the root account instead.",
                )
                .into());
            }
            let saved = state::Account { role: Role::Owner, password_hash: hash };
            let account = derive::account(&root, &saved);
            state.accounts.insert(root.clone(), saved);
            store.save_state(&state)?;
            let (token, token_hash) = credentials::new_session();
            store.add_session(&token_hash, &root)?;
            (account, token, derive::desired(&state, &store.seen_devices()?, &self.ports().clone().unwrap_or_default()))
        };
        // Like any change of the state, the HAL is handed what follows from it.
        hand_over_saved(&mut conn, desired).await;
        Ok((account, token))
    }

    /// A password's hash, worked out on a thread for blocking work: it takes tens of milliseconds of
    /// CPU, which would hold up other requests on the threads that serve them. At most
    /// [`HASHES_AT_ONCE`] at a time.
    async fn hash_password(&self, password: &str) -> String {
        let _turn = self.hashing.acquire().await.expect("the semaphore is never closed");
        let password = password.to_owned();
        tokio::task::spawn_blocking(move || credentials::hash_password(&password)).await.expect("hashing never panics")
    }

    /// Whether `password` is the one `hash` was made from, worked out as [`Engine::hash_password`] is.
    async fn password_matches(&self, password: &str, hash: &str) -> bool {
        let _turn = self.hashing.acquire().await.expect("the semaphore is never closed");
        let (password, hash) = (password.to_owned(), hash.to_owned());
        tokio::task::spawn_blocking(move || credentials::password_matches(&password, &hash))
            .await
            .expect("checking never panics")
    }

    /// The end of every change people make, once it is saved: hands the HAL the areas that changed
    /// (see [`hand_over_saved`]) and tells every live subscriber.
    async fn saved(&self, conn: &mut HalConnection, desired: Desired, changed: Changed) {
        hand_over_saved(conn, desired).await;
        self.announce(changed);
    }

    /// A HAL connected, on a box with these ports, as its handshake named them: from now on it gets
    /// every change. It is handed every area right away, and the WAN check starts afresh: the ports
    /// have what this HAL reports, and nothing until it does.
    pub async fn connected(&self, hal: Arc<dyn Hal>, mut ports: Vec<u32>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        conn.hal = Some(hal);
        conn.handed = None;
        // In order and each once, whatever the HAL sent, so that every list of ports the core
        // derives from them (the WAN's, the DHCP area's) reads the same however a HAL wrote them.
        ports.sort_unstable();
        ports.dedup();
        let changed = self.change_ports(|known| *known = Some(Ports { all: ports, leases: PortLeases::new() }))?;
        self.announce_all(changed);
        let desired = self.desired()?;
        hand_over(&mut conn, desired).await?;
        Ok(())
    }

    /// The HAL went away. Changes are still saved, and handed over when one connects again. What
    /// it saw upstream is forgotten, and the WAN is being checked until a HAL reports again.
    pub async fn disconnected(&self) {
        let mut conn = self.connection.lock().await;
        conn.hal = None;
        conn.handed = None;
        match self.change_ports(|known| *known = None) {
            Ok(changed) => self.announce_all(changed),
            Err(e) => tracing::error!("clients didn't hear that the HAL went away: {e}"),
        }
    }

    /// Something the HAL saw. A device's lease is stamped with the HAL's clock as it arrives; what a
    /// port sees upstream carries the HAL's own times.
    pub async fn observed(&self, observation: Observation) -> Result<(), Error> {
        if observation.lease.is_none() && observation.upstream.is_none() {
            return Ok(());
        }
        let mut conn = self.connection.lock().await;
        let hal = conn.hal.clone().ok_or_else(|| HalError::Unreachable("no HAL is connected".into()))?;
        let mut changed = Vec::new();
        if let Some(lease) = &observation.lease {
            let now = hal.now().await?;
            let mut store = self.store();
            let seen = store.record_lease(lease, now)?;
            changed.push(Changed::Device(derive::device(&store.state()?, &seen)));
        }
        if let Some(upstream) = observation.upstream {
            changed.extend(self.change_ports(|known| {
                let leases = &mut known.get_or_insert_with(Ports::default).leases;
                match upstream.lease {
                    Some(lease) => leases.insert(upstream.port, lease),
                    None => leases.remove(&upstream.port),
                };
            })?);
        }
        let handed = match self.desired() {
            Ok(desired) => hand_over(&mut conn, desired).await.map_err(Error::from),
            Err(e) => Err(e),
        };
        // What was observed is kept whatever the HAL or the store says, so clients hear of it.
        self.announce_all(changed);
        handed
    }

    /// Changes what the HAL says about the ports with `change`, and gives the announcements for
    /// every WAN that changed with it. The change is made even when the store can't be read; the
    /// state is needed only to tell which WANs changed, since a WAN set by hand is part of each.
    fn change_ports(&self, change: impl FnOnce(&mut Option<Ports>)) -> Result<Vec<Changed>, Error> {
        let state = self.store().state();
        let mut ports = self.ports();
        let before = ports.clone();
        change(&mut ports);
        let state = state?;
        let (before, after) = (derive::wans(&state, before.as_ref()), derive::wans(&state, ports.as_ref()));
        Ok(after.into_iter().filter(|wan| !before.contains(wan)).map(Changed::Wan).collect())
    }

    fn desired(&self) -> Result<Desired, Error> {
        let store = self.store();
        let ports = self.ports().clone().unwrap_or_default();
        Ok(derive::desired(&store.state()?, &store.seen_devices()?, &ports))
    }

    fn announce(&self, changed: Changed) {
        // Nobody listening is fine.
        let _ = self.live.send(changed);
    }

    fn announce_all(&self, changed: Vec<Changed>) {
        for change in changed {
            self.announce(change);
        }
    }

    fn store(&self) -> MutexGuard<'_, Box<dyn Store>> {
        // A panic while the lock was held can't leave the database half-written (each write is one
        // statement or one transaction), so a poisoned lock is still safe to use.
        self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn ports(&self) -> MutexGuard<'_, Option<Ports>> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.ports.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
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
    if before.as_ref().map(|b| &b.dhcp) != Some(&desired.dhcp) {
        hal.apply_dhcp(desired.dhcp.clone()).await?;
    }
    conn.handed = Some(desired);
    Ok(())
}

/// Hands the HAL the areas a saved change made differ. The change is saved, which is what the
/// client asked for, so a HAL that can't take it now only gets a warning: it gets every area again
/// when it reconnects.
async fn hand_over_saved(conn: &mut HalConnection, desired: Desired) {
    if let Err(e) = hand_over(conn, desired).await {
        tracing::warn!("the HAL didn't take the change yet: {e}");
    }
}

fn no_account(id: &AccountId) -> Refusal {
    Refusal::not_found("no_such_account", format!("There is no account {id}."))
}

fn find_wan(wans: Vec<Wan>, id: &WanId) -> Result<Wan, Refusal> {
    wans.into_iter()
        .find(|w| w.id == *id)
        .ok_or_else(|| Refusal::not_found("no_such_wan", format!("There is no WAN {}.", id.0)))
}

fn no_device(id: &DeviceId) -> Refusal {
    Refusal::not_found("no_such_device", format!("There is no device {id}."))
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{
        AccessGroup, Dhcp, Lease, Networks, Reachability, Time, Upstream, UpstreamLease,
        mock::{Call, MockHal},
    };

    use super::*;
    use crate::{
        refusal::RefusalKind,
        resources::{RevisionId, RevisionStatus, Via, WanLease},
        state::{GroupId, Step},
        store::SqliteStore,
    };

    /// The box's ports, as a HAL names them when it connects.
    const BOX: &[u32] = &[1, 2, 3, 4];

    async fn connected_engine() -> (Arc<Engine>, Arc<MockHal>) {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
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
        DeviceSpecPatch { name: Some(name.into()), ..Default::default() }
    }

    /// The built-in groups that route, each with these hardware addresses in it, as the HAL gets
    /// them: Home reaches itself, the management and the internet; Visitors and Untrusted only the
    /// internet.
    fn routed(home: &[&str], visitors: &[&str], untrusted: &[&str]) -> Vec<AccessGroup> {
        let group = |id: &str, devices: &[&str], reaches: &[&str], management| AccessGroup {
            id: id.into(),
            devices: devices.iter().map(|d| d.to_string()).collect(),
            reaches: reaches.iter().map(|r| r.to_string()).collect(),
            internet: true,
            management,
        };
        vec![
            group("home", home, &["home"], true),
            group("visitors", visitors, &[], false),
            group("untrusted", untrusted, &[], false),
        ]
    }

    /// The reachability area before Activate: nobody routed, these addresses black-holed.
    fn nothing_routed(black_hole: &[&str]) -> Reachability {
        Reachability { groups: routed(&[], &[], &[]), black_hole: black_hole.iter().map(|a| a.to_string()).collect() }
    }

    #[tokio::test]
    async fn a_hal_that_connects_is_handed_every_area() {
        let (engine, first) = connected_engine().await;
        let every_port = Dhcp { ports: BOX.to_vec() };
        assert_eq!(
            first.calls(),
            vec![
                Call::ApplyNetworks(Networks::default()),
                Call::ApplyReachability(nothing_routed(&[])),
                Call::ApplyDhcp(every_port.clone())
            ]
        );
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.disconnected().await;

        let second = MockHal::new();
        engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(
            second.calls(),
            vec![
                Call::ApplyNetworks(Networks::default()),
                Call::ApplyReachability(nothing_routed(&["02:00:00:00:00:01"])),
                Call::ApplyDhcp(every_port)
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
        engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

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

    // ---- a device's access group ----

    fn move_to(group: GroupId) -> DeviceSpecPatch {
        DeviceSpecPatch { group: Some(group), ..Default::default() }
    }

    #[tokio::test]
    async fn a_device_moved_to_another_group_is_there_and_it_is_announced() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        let moved = engine.update_device(&id, &move_to(GroupId::visitors())).await.unwrap();

        assert_eq!(moved.spec.group, GroupId::visitors());
        assert_eq!(moved.spec.name, "tablet");
        assert_eq!(engine.device(&id).unwrap(), moved);
        assert_eq!(live.try_recv().unwrap(), Changed::Device(moved));
    }

    #[tokio::test]
    async fn before_activate_a_device_moved_out_of_untrusted_stays_black_holed() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        let [tablet, laptop] = [0, 1].map(|i| engine.devices().unwrap()[i].id.clone());
        let handed = mock.calls();

        engine.update_device(&tablet, &move_to(GroupId::home())).await.unwrap();
        engine.update_device(&laptop, &move_to(GroupId::visitors())).await.unwrap();

        assert_eq!(mock.calls(), handed, "nothing is routed until Activate, so the HAL is handed nothing new");
        assert_eq!(mock.reachability().unwrap().black_hole, vec!["02:00:00:00:00:01", "02:00:00:00:00:02"]);
    }

    #[tokio::test]
    async fn names_and_groups_survive_a_restart_of_the_core() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let id = {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
            engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
            let id = engine.devices().unwrap()[0].id.clone();
            engine.update_device(&id, &rename("Kitchen tablet")).await.unwrap();
            engine.update_device(&id, &move_to(GroupId::black_hole())).await.unwrap();
            id
        };

        let engine = Engine::new(SqliteStore::open(&path).unwrap());

        let spec = engine.device(&id).unwrap().spec;
        assert_eq!((spec.name.as_str(), spec.group), ("Kitchen tablet", GroupId::black_hole()));
    }

    #[tokio::test]
    async fn a_group_that_does_not_exist_is_refused_and_nothing_changes() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        let err = engine.update_device(&id, &move_to(GroupId("garage".into()))).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_group"));
        assert_eq!(engine.device(&id).unwrap().spec.group, GroupId::untrusted());
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    // ---- the WAN ----

    fn at(minute: u32) -> Time {
        Time(format!("2030-01-01T10:{minute:02}:00Z").parse().unwrap())
    }

    /// Port `port` has a lease, obtained at minute `obtained` by the HAL's clock, that first
    /// reached the internet at minute `reached`, if it has, with the internet up now or not.
    fn upstream(port: u32, obtained: u32, reached: Option<u32>, internet: bool) -> Observation {
        Observation::upstream(Upstream {
            port,
            lease: Some(UpstreamLease {
                address: format!("198.51.100.{}", 100 + port),
                gateway: Some("198.51.100.1".into()),
                obtained: at(obtained),
                internet,
                reached_internet: reached.map(at),
            }),
        })
    }

    /// The cable on `port` was pulled.
    fn unplugged(port: u32) -> Observation {
        Observation::upstream(Upstream { port, lease: None })
    }

    fn wan_port(mock: &MockHal) -> Option<u32> {
        mock.networks().expect("the HAL was handed the networks").wan
    }

    #[tokio::test]
    async fn until_a_hal_connects_and_while_it_is_away_the_wan_is_being_checked() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());
        assert!(engine.wans().unwrap()[0].status.checking, "no HAL has connected yet");

        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
        assert!(!engine.wans().unwrap()[0].status.checking);

        let mut live = engine.subscribe();
        engine.disconnected().await;
        let wan = &engine.wans().unwrap()[0];
        assert!(wan.status.checking, "the HAL went away");
        assert_eq!((wan.spec.port, &wan.status.lease, wan.status.internet), (None, &None, false));
        assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");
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
        assert!(!wans[0].status.checking);
    }

    #[tokio::test]
    async fn a_port_with_a_lease_but_no_internet_is_the_wan() {
        let (engine, mock) = connected_engine().await;

        engine.observed(upstream(2, 0, None, false)).await.unwrap();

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
    async fn the_hals_times_pick_the_wan_whatever_order_the_reports_arrive_in() {
        let (engine, mock) = connected_engine().await;

        // As after a restart: port 2 reached the internet first, but port 1 is reported first.
        engine.observed(upstream(1, 0, Some(9), true)).await.unwrap();
        engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(2));
        assert_eq!(mock.calls().iter().filter(|c| **c == Call::Now).count(), 0, "the core stamped nothing");
    }

    #[tokio::test]
    async fn the_internet_arriving_on_another_port_moves_the_wan_and_a_dropped_line_does_not() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(1, 0, None, false)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(1), "the first port that got a lease");

        engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(2), "the first to reach the internet, at once");
        assert!(engine.wans().unwrap()[0].status.internet);

        // The modem's line drops: the cable is where it was, so the WAN stays, without internet.
        engine.observed(upstream(2, 5, Some(6), false)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(2));
        assert!(!engine.wans().unwrap()[0].status.internet);
    }

    #[tokio::test]
    async fn moving_the_cable_to_another_port_moves_the_wan() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();

        engine.observed(unplugged(1)).await.unwrap();
        assert_eq!(wan_port(&mock), None);
        assert_eq!(engine.wans().unwrap()[0].status.lease, None);

        engine.observed(upstream(2, 3, Some(3), true)).await.unwrap();
        assert_eq!(wan_port(&mock), Some(2));
    }

    #[tokio::test]
    async fn a_change_to_the_wan_is_announced_and_a_report_that_changes_nothing_is_not() {
        let (engine, _mock) = connected_engine().await;
        let mut live = engine.subscribe();

        engine.observed(upstream(2, 0, None, false)).await.unwrap();
        let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
        assert_eq!(wan, engine.wans().unwrap()[0]);

        engine.observed(upstream(2, 0, None, false)).await.unwrap();
        assert!(live.try_recv().is_err(), "nothing was announced");

        engine.observed(upstream(2, 0, Some(1), true)).await.unwrap();
        let Ok(Changed::Wan(wan)) = live.try_recv() else { panic!("the WAN was announced") };
        assert!(wan.status.internet);
    }

    #[tokio::test]
    async fn a_hal_that_connects_again_runs_the_check_again() {
        let (engine, _first) = connected_engine().await;
        engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
        engine.disconnected().await;

        // While the cable moves, no HAL is there to see it; the next HAL reports what is there now.
        let second = MockHal::new();
        engine.connected(second.clone(), BOX.to_vec()).await.unwrap();
        assert_eq!(wan_port(&second), None, "what the first HAL saw is forgotten");
        engine.observed(upstream(2, 5, Some(5), true)).await.unwrap();

        assert_eq!(wan_port(&second), Some(2));
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(2));
    }

    // ---- the WAN, set by hand ----

    fn by_hand(port: u32) -> WanSpecPatch {
        WanSpecPatch { port: Some(port) }
    }

    #[tokio::test]
    async fn the_owner_can_make_a_port_with_no_lease_the_wan() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
        let mut live = engine.subscribe();

        let wan = engine.update_wan(&WanId::first(), &by_hand(4)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(4));
        assert_eq!(wan.spec.port, Some(4));
        assert_eq!((&wan.status.lease, wan.status.internet), (&None, false), "port 4 has no lease");
        assert_eq!(engine.wans().unwrap()[0], wan);
        assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan));
    }

    #[tokio::test]
    async fn a_hand_choice_is_not_overridden_by_a_later_lease_on_another_port() {
        let (engine, mock) = connected_engine().await;
        engine.update_wan(&WanId::first(), &by_hand(4)).await.unwrap();

        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(4));
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4));
    }

    #[tokio::test]
    async fn choosing_the_port_the_appliance_picked_keeps_it_when_another_port_reaches_the_internet() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(1, 0, None, false)).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(1)).await.unwrap();

        engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(1));
    }

    #[tokio::test]
    async fn a_hand_choice_survives_a_restart_of_the_core() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
            engine.update_wan(&WanId::first(), &by_hand(4)).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4), "known before any HAL connects");
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(4));
    }

    #[tokio::test]
    async fn a_port_the_box_does_not_have_is_refused_and_nothing_changes() {
        let (engine, mock) = connected_engine().await;
        mock.clear_calls();
        let mut live = engine.subscribe();

        let err = engine.update_wan(&WanId::first(), &by_hand(9)).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_port"));
        assert_eq!(engine.wans().unwrap()[0].spec.port, None);
        assert_eq!(mock.calls(), vec![]);
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    #[tokio::test]
    async fn while_no_hal_is_connected_the_wan_is_not_set_by_hand() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

        let err = engine.update_wan(&WanId::first(), &by_hand(2)).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "ports_unknown"));
    }

    #[tokio::test]
    async fn setting_a_wan_that_does_not_exist_is_refused() {
        let (engine, _mock) = connected_engine().await;

        let err = engine.update_wan(&WanId("2".into()), &by_hand(2)).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_wan"));
    }

    // ---- DHCP, and other routers on the ports ----

    fn dhcp_ports(mock: &MockHal) -> Vec<u32> {
        mock.dhcp().expect("the HAL was handed DHCP").ports
    }

    #[tokio::test]
    async fn with_nothing_upstream_the_dhcp_server_serves_every_port_of_the_box() {
        let (engine, mock) = connected_engine().await;

        assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
        assert_eq!(engine.wans().unwrap()[0].status.ports, vec![1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn another_router_on_a_port_that_is_not_the_wan_is_named_and_that_port_gets_no_dhcp() {
        let (engine, mock) = connected_engine().await;
        // The modem on port 2 reaches the internet; an old router left on port 3 hands out
        // addresses too.
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();
        let mut live = engine.subscribe();
        engine.observed(upstream(3, 1, None, false)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(2));
        assert_eq!(dhcp_ports(&mock), vec![1, 4]);
        let wan = &engine.wans().unwrap()[0];
        assert_eq!(wan.status.other_routers, vec![3]);
        assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan.clone()), "clients hear it");

        engine.observed(unplugged(3)).await.unwrap();
        assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
        assert_eq!(engine.wans().unwrap()[0].status.other_routers, Vec::<u32>::new());
    }

    #[tokio::test]
    async fn a_wan_set_by_hand_gets_no_dhcp_even_with_no_lease_and_the_modem_elsewhere_is_another_router() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        engine.update_wan(&WanId::first(), &by_hand(4)).await.unwrap();

        assert_eq!(dhcp_ports(&mock), vec![1, 3]);
        assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
    }

    // ---- Activate ----

    const PASSWORD: &str = "otter-maple-canyon-ember-417";

    fn root_on_the_web() -> Option<Author> {
        Some(Author { account: AccountId::root(), via: Via::Web })
    }

    async fn engine_with_password() -> (Arc<Engine>, Arc<MockHal>) {
        let (engine, mock) = connected_engine().await;
        engine.save_password(PASSWORD).await.unwrap();
        (engine, mock)
    }

    fn refusal(result: Result<Revision, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[tokio::test]
    async fn activate_is_refused_before_the_admin_password_exists_and_nothing_changes() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        mock.clear_calls();

        let refused = refusal(engine.activate(root_on_the_web()).await);

        assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "needs_password"));
        assert_eq!(refused.message(), "Activate needs the admin password: save it first.");
        assert!(!engine.setup().unwrap().status.activated);
        assert_eq!(engine.revisions().unwrap(), vec![]);
        assert_eq!(mock.calls(), vec![], "the HAL was handed nothing");
    }

    #[tokio::test]
    async fn activate_with_no_wan_and_no_internet_makes_revision_1_by_the_hals_clock() {
        let (engine, mock) = engine_with_password().await;
        mock.set_time("2031-06-07T08:09:10Z".parse().unwrap());

        let revision = engine.activate(root_on_the_web()).await.unwrap();

        let expected = Revision {
            id: RevisionId(1),
            status: RevisionStatus {
                made_at: "2031-06-07T08:09:10Z".parse().unwrap(),
                made_by: Author { account: AccountId::root(), via: Via::Web },
                summary: "Activated".into(),
            },
        };
        assert_eq!(revision, expected);
        assert_eq!(engine.revisions().unwrap(), vec![expected]);
        assert!(engine.setup().unwrap().status.activated);
        assert_eq!(engine.wans().unwrap()[0].spec.port, None, "no WAN");
        assert_eq!(wan_port(&mock), None);
    }

    #[tokio::test]
    async fn activate_is_refused_to_a_request_from_nobody_signed_in() {
        let (engine, _mock) = engine_with_password().await;

        let refused = refusal(engine.activate(None).await);

        assert_eq!((refused.kind, refused.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
        assert!(!engine.setup().unwrap().status.activated);
    }

    #[tokio::test]
    async fn devices_placed_on_the_devices_step_are_routed_by_their_groups_from_activate_and_the_black_hole_stays_black_holed()
     {
        let (engine, mock) = engine_with_password().await;
        let macs =
            ["02:00:00:00:00:01", "02:00:00:00:00:02", "02:00:00:00:00:03", "02:00:00:00:00:04", "02:00:00:00:00:05"];
        for (n, mac) in macs.iter().enumerate() {
            engine.observed(lease(mac, &format!("device-{n}"))).await.unwrap();
        }
        let ids: Vec<_> = engine.devices().unwrap().into_iter().map(|d| d.id).collect();
        engine.update_setup(&SetupSpecPatch { step: Some(Step::Devices) }).unwrap();

        // On the Devices step: one in each group, one moved away and back to Untrusted, and the last
        // left where it landed.
        engine.update_device(&ids[0], &move_to(GroupId::home())).await.unwrap();
        engine.update_device(&ids[1], &move_to(GroupId::visitors())).await.unwrap();
        engine.update_device(&ids[2], &move_to(GroupId::home())).await.unwrap();
        engine.update_device(&ids[2], &move_to(GroupId::untrusted())).await.unwrap();
        engine.update_device(&ids[3], &move_to(GroupId::black_hole())).await.unwrap();
        assert_eq!(mock.reachability(), Some(nothing_routed(&macs)), "before Activate");

        engine.activate(root_on_the_web()).await.unwrap();

        assert_eq!(
            mock.reachability(),
            Some(Reachability {
                groups: routed(&[macs[0]], &[macs[1]], &[macs[2], macs[4]]),
                black_hole: vec![macs[3].into()],
            })
        );
    }

    #[tokio::test]
    async fn after_activate_a_device_moved_to_another_group_is_routed_there_at_once() {
        let (engine, mock) = engine_with_password().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();

        engine.update_device(&id, &move_to(GroupId::home())).await.unwrap();
        assert_eq!(
            mock.reachability(),
            Some(Reachability { groups: routed(&["02:00:00:00:00:01"], &[], &[]), black_hole: vec![] })
        );

        engine.update_device(&id, &move_to(GroupId::black_hole())).await.unwrap();
        assert_eq!(mock.reachability(), Some(nothing_routed(&["02:00:00:00:00:01"])));
    }

    #[tokio::test]
    async fn after_activate_a_new_device_lands_in_untrusted_and_is_routed_as_untrusted() {
        let (engine, mock) = engine_with_password().await;
        engine.activate(root_on_the_web()).await.unwrap();

        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        assert_eq!(engine.devices().unwrap()[0].spec.group, GroupId::untrusted());
        assert_eq!(
            mock.reachability(),
            Some(Reachability { groups: routed(&[], &[], &["02:00:00:00:00:01"]), black_hole: vec![] })
        );
    }

    #[tokio::test]
    async fn nothing_saved_before_activate_is_a_revision() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();

        engine.update_setup(&SetupSpecPatch { step: Some(Step::Password) }).unwrap();
        engine.save_password(PASSWORD).await.unwrap();
        engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
        engine.update_device(&id, &rename("Kitchen tablet")).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(3)).await.unwrap();
        engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208").await.unwrap();
        assert_eq!(engine.revisions().unwrap(), vec![]);

        engine.activate(root_on_the_web()).await.unwrap();

        let ids: Vec<_> = engine.revisions().unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![RevisionId(1)], "history starts at Activate");
        assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet", "what was saved before stays");
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(3));
    }

    #[tokio::test]
    async fn activate_runs_once_and_the_wizard_is_gone_after_it() {
        let (engine, _mock) = engine_with_password().await;
        engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
        engine.activate(root_on_the_web()).await.unwrap();

        let again = refusal(engine.activate(root_on_the_web()).await);
        let Err(Error::Refused(moved)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Check) }) else {
            panic!("the wizard moved after Activate")
        };

        assert_eq!((again.kind, again.code()), (RefusalKind::Conflict, "activated"));
        assert_eq!(engine.revisions().unwrap().len(), 1);
        assert_eq!((moved.kind, moved.code()), (RefusalKind::Invalid, "activated"));
        assert_eq!(engine.setup().unwrap().spec.step, Step::Ready);
    }

    #[tokio::test]
    async fn after_activate_a_lease_on_another_port_does_not_move_the_wan() {
        let (engine, mock) = engine_with_password().await;
        engine.observed(upstream(1, 0, None, false)).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();

        // Before Activate this would make port 2 the WAN at once.
        engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(1));
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(1));
        assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
        assert_eq!(dhcp_ports(&mock), vec![3, 4], "another router on port 2 gets no DHCP");
    }

    #[tokio::test]
    async fn activated_with_no_wan_a_lease_later_makes_no_wan_by_itself() {
        let (engine, mock) = engine_with_password().await;
        engine.activate(root_on_the_web()).await.unwrap();

        engine.observed(upstream(2, 5, Some(6), true)).await.unwrap();

        assert_eq!(wan_port(&mock), None, "a travel router on a LAN port never becomes the WAN");
        assert_eq!(engine.wans().unwrap()[0].spec.port, None);
    }

    #[tokio::test]
    async fn after_a_restart_the_appliance_is_still_activated_and_the_hal_is_handed_the_same_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let first = MockHal::new();
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
            engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
            engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
            engine.save_password(PASSWORD).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        assert!(engine.setup().unwrap().status.activated, "known before any HAL connects");
        let second = MockHal::new();
        engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

        let areas = |mock: &MockHal| (mock.networks(), mock.reachability(), mock.dhcp());
        assert_eq!(areas(&second), areas(&first));
        assert_eq!(second.networks(), Some(Networks { wan: Some(1) }), "the WAN, before any port reports");
        assert_eq!(engine.revisions().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn while_no_hal_is_connected_activate_is_refused() {
        let (engine, _mock) = engine_with_password().await;
        engine.disconnected().await;

        let refused = refusal(engine.activate(root_on_the_web()).await);

        assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "no_hal"));
        assert!(!engine.setup().unwrap().status.activated);
    }

    #[tokio::test]
    async fn activate_holds_even_when_the_hal_fails_to_take_it_and_a_hal_that_connects_gets_it() {
        let (engine, mock) = engine_with_password().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        mock.set_failing(true);

        engine.activate(root_on_the_web()).await.unwrap();
        engine.disconnected().await;
        let later = MockHal::new();
        engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

        assert!(engine.setup().unwrap().status.activated);
        assert_eq!(later.reachability().unwrap().groups, routed(&[], &[], &["02:00:00:00:00:01"]));
    }
}
