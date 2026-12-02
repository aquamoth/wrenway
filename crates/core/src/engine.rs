//! The change engine: the one place where the state changes and observations land. After each
//! change it derives the HAL's desired state, hands the HAL every area that changed, and tells
//! every live subscriber what changed.
//!
//! History starts at Activate ([`Engine::activate`]), which saves revision 1. The wizard's saves
//! before it are not revisions; from Activate on, every change people make is one, the way
//! [`Engine::commit`] says.
//!
//! **The confirm window.** A risky change (the rules decide which: a rollback, the WAN, a group's
//! management access) is applied at once and stays pending for [`CONFIRM_WITHIN`], by the HAL's
//! clock. The client that made it confirms it ([`Engine::confirm`]) once it reaches the appliance
//! under the new state; otherwise it reverts, and the revert is a revision of its own. Every change
//! made while the window is open joins it, risky or not, and restarts the 90 seconds: the changes
//! in it are confirmed or reverted together, all or none. The window is a row of its own in the
//! store, so it survives a HAL reconnect, and one still open when the core starts is reverted
//! before the HAL is handed anything. Its deadline joins the alarm (below): the core keeps no timer
//! of its own for it either.
//!
//! **The scan** ([`Engine::scan`]) is a job: it runs on by itself, and clients follow it on the
//! `jobs` topic. What it finds is observed, not set: the switches and access points, and the devices
//! with a fixed address, go in the store as observations, like a lease.
//!
//! Its locks, each for its own purpose:
//! - `connection` (an async lock) is held for a whole change, HAL calls included, so changes happen one
//!   at a time and areas reach the HAL in the order they were decided;
//! - `store` (a plain lock) is held only for quick, blocking database calls, never across a HAL
//!   call, so reads such as `GET /api/v1/devices` never wait on a slow HAL;
//! - `ports`, `online` and `clock` (plain locks) guard the box's ports, the hardware addresses on
//!   the network and the last reading of the HAL's clock, which is live state kept in memory, never
//!   in the store (see [`Ports`] and [`Online`]). When `store` is needed too, it is taken first;
//!   these three are never held together;
//! - `jobs` (a plain lock) guards the jobs, held only to read or change them, never with another;
//! - `checks` (a plain lock) guards how the latest check of each switch and access point went, live
//!   state kept in memory (see [`Checks`]). When `store` is needed too, it is taken first; it is never
//!   held with `ports`, `online`, `clock` or `jobs`;
//! - `revert_notice` (a plain lock) guards the revert notice, held only to read or change it, its file
//!   beside the store included, never with another.
//!
//! **Time.** Whatever depends on the time (which schedule blocks run, so which groups' internet is
//! off) is worked out from the last reading of the HAL's clock. The engine asks the HAL to wake it
//! at the next moment that changes anything (the alarm, worked out with the rest of the HAL's
//! desired state), and the HAL then sends a fresh reading on the observation stream. It sends one
//! too when its clock jumps. Each reading is handled like any other observation: everything is
//! worked out again, the HAL is handed what changed, and clients hear of it. So between two readings
//! nothing time-dependent can change, and the reading is right. The box runs on UTC: the time of day
//! is told in the time zone in the store, saved with the admin password, and UTC until then.

use std::{
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard},
};

use futures_util::{StreamExt, stream::BoxStream};

use jiff::Zoned;
use tokio::sync::broadcast;
use wrenway_hal::{Alarm, Drift, Hal, HalError, InstallPhase as HalPhase, Observation};

use crate::{
    changeset::{self, Made, Operation, find_wan, no_device, no_group, no_infrastructure, no_schedule, no_wifi},
    configuration::{self, Origin},
    credentials,
    derive::{self, Desired},
    disks, factory_reset, lan_pick,
    observations::{Checks, Online, Ports, SeenDevice, SeenInfrastructure},
    random,
    recovery::{self, Hearing},
    refusal::Refusal,
    resources::{
        Account, AppliedChangeset, AppliedStatus, Author, ChangesetSpec, ConfirmWindow, Device, Group, Infrastructure,
        InstallDisk, InstallPhase, Job, JobId, JobKind, JobState, JobStatus, Preview, PreviewStatus, Progress,
        REVISIONS_PER_PAGE, RevertNotice, RevertNoticeStatus, Revision, RevisionId, RevisionStatus, ScanResult,
        Schedule, Setup, System, Via, Wan, WanId, Wifi,
    },
    revert_notice,
    rules::{self, Verdict},
    scan::{Found, Range, Scanner},
    snapshot::{self, Snapshot},
    state::{
        self, AccountId, DeviceId, DeviceSpecPatch, GroupId, GroupSpecPatch, InfrastructureId, InfrastructureSpecPatch,
        OverrideKind, Role, ScheduleId, ScheduleSpec, ScheduleSpecPatch, SetupSpecPatch, WanSpecPatch, WifiSpecPatch,
    },
    store::{SqliteStore, Store, StoreError, WindowAfter},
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
    /// Every device, as they are now: after one is gone, so that clients drop it (a scan found it as a
    /// switch or an access point, which is no device).
    Devices(Vec<Device>),
    Group(Group),
    Wan(Wan),
    /// A new revision: every change people make from Activate on is one (see [`Engine::commit`]).
    Revision(Revision),
    Schedule(Schedule),
    /// Every schedule, as they are now: after one is deleted, so that clients drop it.
    Schedules(Vec<Schedule>),
    /// The confirm window as it is now: open, or `None` once it is confirmed or reverted.
    ConfirmWindow(Option<ConfirmWindow>),
    /// Setup as it is now: the wizard moved, the password was saved, setup was taken over, or the
    /// appliance was activated.
    Setup(Setup),
    /// A switch or an access point as it is now: a scan found it, people changed it, or the appliance
    /// checked it.
    Infrastructure(Infrastructure),
    /// A job as it is now: it started, went on, or ended.
    Job(Job),
    /// The household's Wi-Fi as it is now: people changed it, the first trusted access point brought
    /// it in, an access point that serves it came or went, or `None` once a rollback took it away.
    Wifi(Option<Wifi>),
    /// The revert notice as it is now: a confirm window reverted since nobody confirmed it in time, or
    /// `None` once someone dismissed it.
    RevertNotice(Option<RevertNotice>),
}

/// How long a risky change stays pending, by the HAL's clock, before it reverts unless the client
/// that made it confirms: 90 seconds, time enough for a client to reach the appliance again under the
/// new state.
pub const CONFIRM_WITHIN: jiff::SignedDuration = jiff::SignedDuration::from_secs(90);

pub struct Engine {
    store: Mutex<Box<dyn Store>>,
    connection: tokio::sync::Mutex<HalConnection>,
    /// The box's ports and what each sees upstream, as the connected HAL named and reported them;
    /// `None` while no HAL is connected, since then nobody can tell. Started afresh whenever a HAL
    /// connects, so the WAN check runs again with each HAL connection: after a restart of the core
    /// or the HAL, a cable that moved meanwhile is noticed.
    ports: Mutex<Option<Ports>>,
    /// The hardware addresses the connected HAL sees on the network now. Emptied whenever a HAL
    /// connects or goes away, so a device is online, and a switch or an access point reachable, only
    /// while a HAL says so.
    online: Mutex<Online>,
    /// The last reading of the HAL's clock, in the appliance's time zone; `None` until a HAL has
    /// connected since the core started, since then nobody can tell the time. It is read when a HAL
    /// connects, when a schedule changes, and whenever the HAL sends a reading (its alarm, a jump).
    /// It is kept while the HAL is away, as the best there is, and read afresh when one connects.
    clock: Mutex<Option<Reading>>,
    live: broadcast::Sender<Changed>,
    /// How many password hashes may be worked out at once (see [`HASHES_AT_ONCE`]).
    hashing: tokio::sync::Semaphore,
    /// How a scan reads the network; `None` for a core that scans no address.
    scanner: Option<Scanner>,
    /// The jobs since the core started: kept in memory only, since what a job did is kept where it
    /// belongs (see [`MOST_JOBS`]).
    jobs: Mutex<Jobs>,
    /// How the latest check of each switch and access point went, since the core started: live state,
    /// in memory only (see [`Checks`]).
    checks: Mutex<Checks>,
    /// The core's files that a factory reset erases, once the core named them ([`Engine::erases`]);
    /// a core that names none, as in a test, only stops to finish one.
    files: std::sync::OnceLock<factory_reset::Files>,
    /// Whether a factory reset was asked for: the core then stops serving and finishes it
    /// ([`Engine::factory_reset_asked`]).
    factory_reset: tokio::sync::watch::Sender<bool>,
    /// Whether a restore was asked for: the core then stops serving, and starts again on what was
    /// restored ([`Engine::restore_asked`]).
    restore: tokio::sync::watch::Sender<bool>,
    /// How many files are encrypted or opened at once: one (see [`Engine::with_scrypt`]).
    scrypt: tokio::sync::Semaphore,
    /// The box the connected HAL named in its handshake, which a configuration file records.
    on_box: Mutex<Option<Origin>>,
    /// Where a restore stands in this run of the core.
    restoring: Mutex<Restoring>,
    /// Whether the box runs live, from the install stick, its state in memory: as the HAL said at its
    /// last handshake. False until a HAL has connected. The box decides it once, at boot.
    runs_live: std::sync::atomic::AtomicBool,
    /// Whether an install runs: one at a time.
    installing: std::sync::atomic::AtomicBool,
    /// The latest revert nobody dismissed yet, as kept next to the store ([`crate::revert_notice`]),
    /// read from there once the core names its files.
    revert_notice: Mutex<Option<RevertNotice>>,
}

/// Where a restore stands in this run of the core.
#[derive(Debug, Default)]
struct Restoring {
    /// The core started on a configuration just restored: the first HAL to connect opens its
    /// confirm window.
    started_on: bool,
    /// The open confirm window is the restore's: unless it is confirmed, the core goes back to what
    /// it had before the restore, files and all, not to a revision.
    window: bool,
}

/// The jobs the engine keeps: the newest, at most [`MOST_JOBS`], oldest first.
#[derive(Default)]
struct Jobs {
    /// The number the next job gets.
    next: u64,
    list: Vec<Job>,
}

impl Jobs {
    /// A new job of `kind`, running, with `total` steps to go: kept, the oldest that ended making room
    /// for it.
    fn start(&mut self, kind: JobKind, total: u32, by: Option<Author>, at: jiff::Timestamp) -> Job {
        self.next += 1;
        let job = Job {
            id: JobId(self.next.to_string()),
            status: JobStatus {
                kind,
                state: JobState::Running,
                progress: Progress { done: 0, total },
                started_by: by,
                started_at: at,
                result: None,
                phase: None,
                error: None,
            },
        };
        if self.list.len() == MOST_JOBS
            && let Some(oldest) = self.list.iter().position(|j| j.status.state != JobState::Running)
        {
            self.list.remove(oldest);
        }
        self.list.push(job.clone());
        job
    }
}

/// How many jobs the engine keeps, the running ones included: a client needs the one it started,
/// and the latest of each kind.
const MOST_JOBS: usize = 16;

/// How many password hashes the engine works out at once. Each takes 19 MiB of memory and tens of
/// milliseconds of CPU, and signing in needs no session, so without a limit anyone on the network
/// could start enough sign-ins at once to run a small router out of memory. Past the limit, a
/// sign-in waits its turn.
const HASHES_AT_ONCE: usize = 2;

/// A reading of the HAL's clock, as the engine keeps it: the time, in the appliance's time zone, and
/// how long ago the box booted then.
#[derive(Debug, Clone)]
struct Reading {
    now: Zoned,
    since_boot: jiff::SignedDuration,
}

/// The engine's side of the link to the HAL.
struct HalConnection {
    /// The HAL, while one is connected.
    hal: Option<Arc<dyn Hal>>,
    /// What the HAL was last handed, so that only the areas that changed are handed again. Empty
    /// after a (re)connect, so a new connection gets every area.
    handed: Option<Desired>,
    /// Whether a HAL has connected since the core started. The first that does gets a confirm window
    /// left open when the core stopped reverted before it is handed anything (see
    /// [`Engine::connected`]).
    connected_since_start: bool,
}

impl Engine {
    /// An engine on `store` whose scan reads no address: for tests that don't scan.
    pub fn new(store: impl Store + 'static) -> Arc<Self> {
        Self::build(store, None)
    }

    /// An engine on `store` whose scan reads the network with `scanner`.
    pub fn with_scanner(store: impl Store + 'static, scanner: Scanner) -> Arc<Self> {
        Self::build(store, Some(scanner))
    }

    fn build(store: impl Store + 'static, scanner: Option<Scanner>) -> Arc<Self> {
        Arc::new(Engine {
            store: Mutex::new(Box::new(store)),
            connection: tokio::sync::Mutex::new(HalConnection {
                hal: None,
                handed: None,
                connected_since_start: false,
            }),
            ports: Mutex::new(None),
            online: Mutex::new(Online::new()),
            clock: Mutex::new(None),
            live: broadcast::channel(256).0,
            hashing: tokio::sync::Semaphore::new(HASHES_AT_ONCE),
            scanner,
            jobs: Mutex::new(Jobs::default()),
            checks: Mutex::new(Checks::new()),
            files: std::sync::OnceLock::new(),
            factory_reset: tokio::sync::watch::channel(false).0,
            restore: tokio::sync::watch::channel(false).0,
            scrypt: tokio::sync::Semaphore::new(1),
            on_box: Mutex::new(None),
            restoring: Mutex::new(Restoring::default()),
            runs_live: std::sync::atomic::AtomicBool::new(false),
            installing: std::sync::atomic::AtomicBool::new(false),
            revert_notice: Mutex::new(None),
        })
    }

    /// Whether the box runs live, from the install stick, as the HAL said at its last handshake.
    pub fn runs_live(&self) -> bool {
        self.runs_live.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// What the HAL said at its handshake: whether the box runs live.
    pub fn handshake_says_live(&self, live: bool) {
        self.runs_live.store(live, std::sync::atomic::Ordering::Relaxed);
    }

    /// Names the core's files that a factory reset erases. Only the first naming counts.
    pub fn erases(&self, files: factory_reset::Files) {
        let notice = revert_notice::read(&files);
        if self.files.set(files).is_ok() {
            *self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = notice;
        }
    }

    /// Every change from now on. Subscribe before reading the current state, so nothing falls in
    /// between.
    pub fn subscribe(&self) -> broadcast::Receiver<Changed> {
        self.live.subscribe()
    }

    pub fn devices(&self) -> Result<Vec<Device>, Error> {
        let store = self.store();
        Ok(derive::devices(&store.state()?, &store.seen_devices()?, &self.online()))
    }

    /// The device a request from `address` comes from: the one whose latest lease has that address,
    /// as the HAL reported it. `None` when no device's has, such as the appliance's own `127.0.0.1`.
    /// This is the only way the core tells which device a client uses: by the source address of its
    /// connection, never by anything the client says.
    pub fn device_at(&self, address: IpAddr) -> Result<Option<DeviceId>, Error> {
        // An IPv4 client of a listener on IPv6 shows as `::ffff:192.0.2.10`; leases are IPv4.
        let seen = self.store().seen_device_at(&address.to_canonical().to_string())?;
        Ok(seen.map(|d| d.id))
    }

    pub fn device(&self, id: &DeviceId) -> Result<Device, Error> {
        let store = self.store();
        let seen = store.seen_device(id)?.ok_or_else(|| no_device(id))?;
        Ok(derive::device(&store.state()?, &seen, &self.online()))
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
    pub async fn update_wan(&self, id: &WanId, patch: &WanSpecPatch, by: Option<Author>) -> Result<Wan, Error> {
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let ports = self.ports().clone();
        let operation = Operation::UpdateWan { id: id.clone(), spec: patch.clone() };
        let context = changeset::Context { ports: ports.as_ref(), ..Default::default() };
        let Some(Made { state, summary }) = operation.apply(&before, &context)? else {
            return Ok(find_wan(derive::wans(&before, ports.as_ref()), id)?);
        };
        let desired = self.commit(&mut conn, by, &state, summary).await?;
        let wan = find_wan(derive::wans(&state, ports.as_ref()), id)?;
        self.saved(&mut conn, desired, Changed::Wan(wan.clone())).await;
        Ok(wan)
    }

    /// Changes what people set for a device. The change is saved before this returns. `caller` is the
    /// device the request comes from, when the core can tell: the lockout rules keep it from pausing
    /// or moving itself ([`rules::check`]).
    pub async fn update_device(
        &self,
        id: &DeviceId,
        patch: &DeviceSpecPatch,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Device, Error> {
        let mut conn = self.connection.lock().await;
        let (seen, before) = {
            let store = self.store();
            (store.seen_devices()?, store.state()?)
        };
        let operation = Operation::UpdateDevice { id: id.clone(), spec: patch.clone() };
        let context = changeset::Context { seen: &seen, ..Default::default() };
        let made = operation.apply(&before, &context)?;
        let seen = seen.iter().find(|seen| seen.id == *id).ok_or_else(|| no_device(id))?;
        let Some(Made { state, summary }) = made else {
            return Ok(derive::device(&before, seen, &self.online()));
        };
        let desired = self.commit_change(&mut conn, by, &state, summary, false, caller).await?;
        let device = derive::device(&state, seen, &self.online());
        self.saved(&mut conn, desired, Changed::Device(device.clone())).await;
        Ok(device)
    }

    /// Every access group, in the order they are offered.
    pub fn groups(&self) -> Result<Vec<Group>, Error> {
        Ok(derive::groups(&self.store().state()?, self.now().as_ref()))
    }

    pub fn group(&self, id: &GroupId) -> Result<Group, Error> {
        Ok(derive::group(&self.store().state()?, id, self.now().as_ref()).ok_or_else(|| no_group(id))?)
    }

    /// Changes what people set for an access group, such as its name. The change is saved before
    /// this returns. `caller` is the device the request comes from, when the core can tell: the
    /// lockout rules keep it from pausing the group it is in ([`rules::check`]).
    pub async fn update_group(
        &self,
        id: &GroupId,
        patch: &GroupSpecPatch,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Group, Error> {
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let operation = Operation::UpdateGroup { id: id.clone(), spec: patch.clone() };
        let context = changeset::Context::default();
        let Some(Made { state, summary }) = operation.apply(&before, &context)? else {
            return Ok(derive::group(&before, id, self.now().as_ref()).ok_or_else(|| no_group(id))?);
        };
        let desired = self.commit_change(&mut conn, by, &state, summary, false, caller).await?;
        let group = derive::group(&state, id, self.now().as_ref()).ok_or_else(|| no_group(id))?;
        self.saved(&mut conn, desired, Changed::Group(group.clone())).await;
        Ok(group)
    }

    /// Deletes an access group, or says why it can't be. A built-in group can't be deleted, and so
    /// far every group is built in: owners create groups of their own, and delete them, in a later
    /// build. Until then this only ever refuses.
    pub fn delete_group(&self, id: &GroupId) -> Result<(), Error> {
        let group = self.group(id)?;
        Err(Refusal::invalid("built_in", format!("{} is built in: it can't be deleted.", group.spec.name)).into())
    }

    // ---- schedules ----

    /// Every schedule, oldest first, with its running and next block by the HAL's clock.
    pub fn schedules(&self) -> Result<Vec<Schedule>, Error> {
        Ok(derive::schedules(&self.store().state()?, self.now().as_ref()))
    }

    pub fn schedule(&self, id: &ScheduleId) -> Result<Schedule, Error> {
        Ok(derive::schedule(&self.store().state()?, id, self.now().as_ref()).ok_or_else(|| no_schedule(id))?)
    }

    /// Creates a schedule with this spec, under an id of the appliance's own. It is saved before this
    /// returns, and its blocks take effect at once: when one runs now, its groups' internet goes off.
    pub async fn create_schedule(&self, spec: &ScheduleSpec, by: Option<Author>) -> Result<Schedule, Error> {
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let id = ScheduleId::next(before.schedules.keys());
        let operation = Operation::CreateSchedule { spec: spec.clone() };
        let context = changeset::Context::default();
        let Made { state, summary } =
            operation.apply(&before, &context)?.expect("a new schedule always changes the state");
        self.commit(&mut conn, by, &state, summary).await?;
        self.schedule_saved(&mut conn, &before, &state).await;
        Ok(derive::schedule(&state, &id, self.now().as_ref()).ok_or_else(|| no_schedule(&id))?)
    }

    /// Changes what people set for a schedule: its name, its groups, its blocks, or whether it is
    /// active. A deactivated schedule turns nothing off until it is activated again.
    pub async fn update_schedule(
        &self,
        id: &ScheduleId,
        patch: &ScheduleSpecPatch,
        by: Option<Author>,
    ) -> Result<Schedule, Error> {
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let operation = Operation::UpdateSchedule { id: id.clone(), spec: patch.clone() };
        let now = self.now();
        let context = changeset::Context { now: now.as_ref(), ..Default::default() };
        let Some(Made { state, summary }) = operation.apply(&before, &context)? else {
            return self.schedule(id);
        };
        self.commit(&mut conn, by, &state, summary).await?;
        self.schedule_saved(&mut conn, &before, &state).await;
        Ok(derive::schedule(&state, id, self.now().as_ref()).ok_or_else(|| no_schedule(id))?)
    }

    /// Deletes a schedule: whatever it turned off comes back on at once.
    pub async fn delete_schedule(&self, id: &ScheduleId, by: Option<Author>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let operation = Operation::DeleteSchedule { id: id.clone() };
        let now = self.now();
        let context = changeset::Context { now: now.as_ref(), ..Default::default() };
        let Made { state, summary } =
            operation.apply(&before, &context)?.expect("deleting a schedule always changes the state");
        self.commit(&mut conn, by, &state, summary).await?;
        self.schedule_saved(&mut conn, &before, &state).await;
        Ok(())
    }

    /// Makes an override on one block of a schedule, named by when it starts as scheduled: skips it,
    /// delays it by 30 minutes, or ends it. It is a revision like any change, and takes effect at
    /// once, as a change to the schedule would. Whether the block runs is decided by the HAL's clock
    /// read now (the last reading, should it not answer).
    pub async fn override_block(
        &self,
        id: &ScheduleId,
        kind: OverrideKind,
        block: jiff::Timestamp,
        by: Option<Author>,
    ) -> Result<Schedule, Error> {
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let operation = Operation::OverrideBlock { id: id.clone(), kind, block };
        let now = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
        let context = changeset::Context { now: now.as_ref(), ..Default::default() };
        let Some(Made { state, summary }) = operation.apply(&before, &context)? else {
            return self.schedule(id);
        };
        self.commit(&mut conn, by, &state, summary).await?;
        self.schedule_saved(&mut conn, &before, &state).await;
        Ok(derive::schedule(&state, id, self.now().as_ref()).ok_or_else(|| no_schedule(id))?)
    }

    /// The end of every change to the schedules, once it is saved: the HAL's clock is read afresh,
    /// so the blocks are worked out from the time now, the HAL is handed what follows, and clients
    /// hear of every schedule and access group that changed with it.
    async fn schedule_saved(&self, conn: &mut HalConnection, before: &state::State, after: &state::State) {
        let earlier = self.now();
        if let Some(reading) = self.read_clock(conn).await {
            *self.clock() = Some(reading);
        }
        let changed = differences((before, earlier.as_ref()), (after, self.now().as_ref()));
        match self.desired() {
            Ok(desired) => hand_over_saved(conn, desired).await,
            Err(e) => tracing::error!("the HAL wasn't handed the change: {e}"),
        }
        self.announce_all(changed);
    }

    // ---- changesets: several operations at once ----

    /// Previews a changeset: works out what applying it would do now, and saves nothing, keeps
    /// nothing and tells the HAL nothing. It is refused as applying it would be, and otherwise
    /// answers what would change, and the revision it was previewed against (the newest, which
    /// the current state is) as the changeset's `base`, ready to apply.
    ///
    /// `caller` is the device the request comes from, when the core can tell.
    pub async fn preview(&self, changeset: &ChangesetSpec, caller: Option<&DeviceId>) -> Result<Preview, Error> {
        let conn = self.connection.lock().await;
        let now = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
        let current = self.current()?;
        self.check_base(changeset, &current)?;
        let context = current.context(now.as_ref());
        let status = match changeset::apply_all(&current.state, &changeset.operations, &context)? {
            Some(made) => {
                // The rules that commit asks when it is applied: whether it may be made, and why it
                // is risky.
                let change = rules::Change {
                    before: &current.state,
                    after: &made.state,
                    rollback: false,
                    caller: current.device(caller),
                };
                let risky = rules::check(&change)? == Verdict::Risky;
                PreviewStatus {
                    diff: changeset::diff(&current.state, &made.state, &context, &self.online()),
                    summary: Some(made.summary),
                    warnings: rules::warnings(&change),
                    risky,
                    // Every change made while a window is open joins it (see `commit`).
                    joins: self.confirm_window()?,
                }
            }
            None => PreviewStatus { summary: None, diff: vec![], warnings: vec![], risky: false, joins: None },
        };
        Ok(Preview { spec: ChangesetSpec { base: current.revision, ..changeset.clone() }, status })
    }

    /// Applies a changeset: every one of its operations, in order, all or none, saved as one
    /// revision through [`Engine::commit`], like any single change, so the rules and the confirm
    /// window apply to it the same way. The HAL is handed what follows, and clients hear every
    /// device, access group, WAN and schedule that changed.
    ///
    /// `caller` is the device the request comes from, when the core can tell.
    pub async fn apply(
        &self,
        changeset: &ChangesetSpec,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<AppliedChangeset, Error> {
        let mut conn = self.connection.lock().await;
        // The time an override is worked out at, as for a single one.
        let now = self.read_clock(&conn).await.map(|r| r.now).or_else(|| self.now());
        let current = self.current()?;
        self.check_base(changeset, &current)?;
        let before = &current.state;
        let applied = |revision, pending| AppliedChangeset {
            spec: changeset.clone(),
            status: AppliedStatus { revision, pending },
        };
        let made = changeset::apply_all(before, &changeset.operations, &current.context(now.as_ref()))?;
        let Some(Made { state, summary }) = made else {
            return Ok(applied(None, None));
        };
        self.commit_change(&mut conn, by, &state, summary, false, caller).await?;
        // Under the connection lock nothing else saves a revision, so the newest is this one.
        let revision = match before.activated {
            true => self.store().latest_revisions(None, 1)?.pop(),
            false => None,
        };
        // The devices, WANs, switches and access points, the Wi-Fi and the wizard's steps that changed;
        // the access groups and schedules follow, with the HAL's clock read afresh, as after any change
        // to the schedules.
        let items: Vec<Changed> = self
            .state_changed(before, &state)?
            .into_iter()
            .filter(|changed| {
                matches!(
                    changed,
                    Changed::Device(_)
                        | Changed::Wan(_)
                        | Changed::Infrastructure(_)
                        | Changed::Wifi(_)
                        | Changed::Setup(_)
                )
            })
            .collect();
        self.schedule_saved(&mut conn, before, &state).await;
        self.announce_all(items);
        let pending = self
            .confirm_window()?
            .filter(|window| revision.as_ref().is_some_and(|r| window.status.revisions.contains(r)));
        Ok(applied(revision, pending))
    }

    // ---- the scan, switches and access points, and jobs ----

    /// Every switch and access point a scan has found, in the order first found.
    pub fn infrastructure(&self) -> Result<Vec<Infrastructure>, Error> {
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let (checks, online) = self.checks_and_online();
        Ok(derive::infrastructure(&state, &seen, &checks, &online))
    }

    pub fn infrastructure_item(&self, id: &InfrastructureId) -> Result<Infrastructure, Error> {
        let (state, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure_item(id)?.ok_or_else(|| no_infrastructure(id))?)
        };
        let (checks, online) = self.checks_and_online();
        Ok(derive::infrastructure_item(&state, &seen, &checks, &online))
    }

    /// Changes what people set for a switch or an access point: its name, its access group (the Black
    /// hole, or out of it), and whether it is trusted, which is refused until its latest check has
    /// passed ([`Engine::check`]). The change is saved before this returns, the HAL is handed what
    /// follows (from Activate on, a switch in the Black hole is black-holed), and clients hear the
    /// item as it is now, and the Wi-Fi when its access points changed: the first access point
    /// trusted brings it in, with the wizard's Wi-Fi step, which they hear in `setup`.
    pub async fn update_infrastructure(
        &self,
        id: &InfrastructureId,
        patch: &InfrastructureSpecPatch,
        by: Option<Author>,
    ) -> Result<Infrastructure, Error> {
        let mut conn = self.connection.lock().await;
        let (seen, before) = {
            let store = self.store();
            (store.seen_infrastructure()?, store.state()?)
        };
        let (checks, online) = self.checks_and_online();
        let operation = Operation::UpdateInfrastructure { id: id.clone(), spec: patch.clone() };
        let context = changeset::Context { infrastructure: &seen, checks: Some(&checks), ..Default::default() };
        let made = operation.apply(&before, &context)?;
        let seen = seen.iter().find(|seen| seen.id == *id).ok_or_else(|| no_infrastructure(id))?;
        let Some(Made { state, summary }) = made else {
            return Ok(derive::infrastructure_item(&before, seen, &checks, &online));
        };
        // It places no device, so it hands the rules no caller.
        let desired = self.commit(&mut conn, by, &state, summary).await?;
        let item = derive::infrastructure_item(&state, seen, &checks, &online);
        let changed = self.state_changed(&before, &state)?;
        hand_over_saved(&mut conn, desired).await;
        self.announce_all(changed);
        Ok(item)
    }

    // ---- the household's Wi-Fi ----

    /// The household's Wi-Fi, or `None` while the appliance has none to configure.
    pub fn wifi(&self) -> Result<Option<Wifi>, Error> {
        let store = self.store();
        Ok(derive::wifi(&store.state()?, &store.seen_infrastructure()?))
    }

    /// Changes the household's Wi-Fi: its name, its password, or both. Refused while there is none
    /// (404 `no_wifi`). It is saved the one way every change is ([`Engine::commit`]), a revision from
    /// Activate on, and clients hear the Wi-Fi as it is now. Nothing reaches the HAL: the access points
    /// that serve it are set up by hand, and the owner sets the same on each.
    pub async fn update_wifi(&self, patch: &WifiSpecPatch, by: Option<Author>) -> Result<Wifi, Error> {
        let mut conn = self.connection.lock().await;
        let (before, seen) = {
            let store = self.store();
            (store.state()?, store.seen_infrastructure()?)
        };
        let made = Operation::UpdateWifi { spec: patch.clone() }.apply(&before, &changeset::Context::default())?;
        let Some(Made { state, summary }) = made else {
            return derive::wifi(&before, &seen).ok_or_else(|| no_wifi().into());
        };
        let desired = self.commit(&mut conn, by, &state, summary).await?;
        let wifi = derive::wifi(&state, &seen).ok_or_else(no_wifi)?;
        self.saved(&mut conn, desired, Changed::Wifi(Some(wifi.clone()))).await;
        Ok(wifi)
    }

    /// Checks a switch or an access point set up by hand: the appliance reads it over SNMP at its
    /// address (where a scan found it, or its latest lease since), as the scan reads each address,
    /// waiting as briefly for each answer. It passes when it answers with the hardware address the scan
    /// found it by, so that it is that item and not something else that took its address. How it went is kept in memory (see
    /// [`Checks`]), and clients hear the item with it. It needs no HAL and changes no state, so it is
    /// a short request rather than a job: one address, read in a second or two at most.
    pub async fn check(&self, id: &InfrastructureId) -> Result<Infrastructure, Error> {
        let seen = self.store().seen_infrastructure_item(id)?.ok_or_else(|| no_infrastructure(id))?;
        let passed = match (&self.scanner, seen.ip_address.parse()) {
            (Some(scanner), Ok(address)) => {
                scanner.read(address).await.is_some_and(|found| found.hardware_address == seen.hardware_address)
            }
            _ => false,
        };
        // Kept and told under the connection lock (not held for the read itself, which may take a
        // second), so that clients never hear the item as it was before a change made meanwhile.
        let _conn = self.connection.lock().await;
        let seen = self.store().seen_infrastructure_item(id)?.unwrap_or(seen);
        let state = self.store().state()?;
        // Changed and read again in two steps, which is safe under the connection lock: nothing else
        // changes the checks meanwhile.
        self.checks().insert(id.clone(), passed);
        let (checks, online) = self.checks_and_online();
        let item = derive::infrastructure_item(&state, &seen, &checks, &online);
        self.announce(Changed::Infrastructure(item.clone()));
        Ok(item)
    }

    /// Every job since the core started, at most [`MOST_JOBS`] of the newest, oldest first.
    pub fn jobs(&self) -> Vec<Job> {
        self.held_jobs().list.clone()
    }

    pub fn job(&self, id: &JobId) -> Result<Job, Error> {
        self.held_jobs().list.iter().find(|job| job.id == *id).cloned().ok_or_else(|| no_job(id).into())
    }

    /// Starts a scan of the network, as a job, and answers it at once; the scan runs on by itself.
    /// While one runs, it answers that one instead, so two clients that start one at once follow the
    /// same scan. Clients hear the job as it starts, as it goes (every whole percent of the addresses
    /// read) and once it is done, and what it finds as it is found: each switch and access point, and
    /// each device with a fixed address that no lease had shown.
    ///
    /// Whatever it finds is stamped with the time the scan started, by the HAL's clock, or the last
    /// reading of it while no HAL is connected; with no reading at all it is refused (422 `no_hal`).
    pub async fn scan(self: &Arc<Self>, by: Option<Author>) -> Result<Job, Error> {
        let fresh = self.read_clock(&*self.connection.lock().await).await.map(|r| r.now);
        let at = fresh.or_else(|| self.now()).ok_or_else(|| no_hal("it can't scan"))?.timestamp();
        let range = self.scan_range()?;
        let total = range.map_or(0, |r| r.len());
        let job = {
            let mut jobs = self.held_jobs();
            let running =
                jobs.list.iter().find(|j| j.status.kind == JobKind::Scan && j.status.state == JobState::Running);
            if let Some(running) = running {
                return Ok(running.clone());
            }
            jobs.start(JobKind::Scan, u32::try_from(total).unwrap_or(u32::MAX), by, at)
        };
        self.announce(Changed::Job(job.clone()));
        tokio::spawn(self.clone().run_scan(job.id.clone(), at, range));
        Ok(job)
    }

    /// The addresses a scan reads: the scanner's own range when it was given one (as in
    /// development, where the hardware simulator's switches answer on the computer's loopback), and
    /// otherwise the LAN subnet, so the scan follows it when it moves. `None` for a core that scans
    /// nothing, or before the subnet is picked.
    fn scan_range(&self) -> Result<Option<Range>, Error> {
        let Some(scanner) = &self.scanner else { return Ok(None) };
        Ok(match scanner.range {
            Some(range) => Some(range),
            None => self.store().state()?.lan.map(Range::from),
        })
    }

    /// Runs the scan of job `id`, started `at`, over `range`, to its end.
    async fn run_scan(self: Arc<Self>, id: JobId, at: jiff::Timestamp, range: Option<Range>) {
        let mut sweep = match (&self.scanner, range) {
            (Some(scanner), Some(range)) => scanner.sweep(range).boxed(),
            _ => futures_util::stream::empty().boxed(),
        };
        let mut result = ScanResult::default();
        let mut failed = None;
        while let Some(read) = sweep.next().await {
            if let Some(found) = read {
                match self.found(&found, at).await {
                    Ok(Recorded::Infrastructure(item)) => result.infrastructure.push(item),
                    Ok(Recorded::Device(device)) => result.devices.push(device),
                    Err(e) => {
                        tracing::error!("the scan couldn't keep what it found at {}: {e}", found.ip_address);
                        failed = Some(e.to_string());
                    }
                }
            }
            self.change_job(&id, |status| {
                let before = percent(&status.progress);
                status.progress.done += 1;
                before != percent(&status.progress)
            });
        }
        self.change_job(&id, |status| {
            status.state = if failed.is_some() { JobState::Failed } else { JobState::Done };
            status.error = failed;
            status.result = Some(result);
            true
        });
    }

    /// Keeps what a scan found, stamped `at`, and tells clients: a switch or an access point as
    /// infrastructure, anything else as a device. Each is placed at the HAL at once, by its hardware
    /// address, as one that asked for an address would be: in the setup group until Activate, and
    /// from then on in its access group (Untrusted until someone moves it). One that asked for an
    /// address is no device from then on, and clients hear every device without it.
    async fn found(&self, found: &Found, at: jiff::Timestamp) -> Result<Recorded, Error> {
        let mut conn = self.connection.lock().await;
        if let Some(kind) = found.kind {
            let (seen, gone, state) = {
                let mut store = self.store();
                let devices = store.seen_devices()?.len();
                let seen = store.record_infrastructure(found, kind, at)?;
                (seen, store.seen_devices()?.len() < devices, store.state()?)
            };
            let (checks, online) = self.checks_and_online();
            let item = derive::infrastructure_item(&state, &seen, &checks, &online);
            // It is placed at the HAL by its access group.
            hand_over_saved(&mut conn, self.desired()?).await;
            // A device that asked for an address and is this item is a device no more.
            if gone {
                self.announce(Changed::Devices(self.devices()?));
            }
            self.announce(Changed::Infrastructure(item));
            return Ok(Recorded::Infrastructure(seen.id));
        }
        let (seen, new) = self.store().record_found_device(found, at)?;
        if new {
            let device = derive::device(&self.store().state()?, &seen, &self.online());
            let desired = self.desired()?;
            self.saved(&mut conn, desired, Changed::Device(device)).await;
        }
        Ok(Recorded::Device(seen.id))
    }

    /// Changes job `id` with `change`, and tells clients when it says the change is worth telling.
    fn change_job(&self, id: &JobId, change: impl FnOnce(&mut JobStatus) -> bool) {
        let changed = {
            let mut jobs = self.held_jobs();
            let Some(job) = jobs.list.iter_mut().find(|j| j.id == *id) else { return };
            change(&mut job.status).then(|| job.clone())
        };
        if let Some(job) = changed {
            self.announce(Changed::Job(job));
        }
    }

    fn held_jobs(&self) -> MutexGuard<'_, Jobs> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.jobs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What a changeset is worked out on: the current state, the revision it is (`None` before
    /// Activate), and what the appliance observes now.
    fn current(&self) -> Result<Current, Error> {
        let checks = self.checks().clone();
        let store = self.store();
        Ok(Current {
            state: store.state()?,
            revision: store.latest_revisions(None, 1)?.pop().map(|r| r.id),
            seen: store.seen_devices()?,
            ports: self.ports().clone(),
            infrastructure: store.seen_infrastructure()?,
            checks,
        })
    }

    /// Refuses a changeset previewed against a revision (its `base`) once anything it touches has
    /// changed since; one with no `base` applies to whatever is there now.
    fn check_base(&self, changeset: &ChangesetSpec, current: &Current) -> Result<(), Error> {
        let Some(base) = changeset.base else { return Ok(()) };
        let previewed = self.store().revision_state(base)?.ok_or_else(|| no_revision(base))?;
        Ok(changeset::check_unchanged(&changeset.operations, base, &previewed, &current.state)?)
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
            place = place.moved_to(step, &state)?;
            store.save_wizard_place(&place)?;
        }
        let setup = derive::setup(&state, &place);
        self.announce(Changed::Setup(setup.clone()));
        Ok(setup)
    }

    /// Takes setup for `caller`, the device the request comes from (`None` when the core can't
    /// tell): the device that opens setup while nobody drives it, or a second device taking it over
    /// from the one that does ([`rules::claim`]). Before the admin password exists anyone may; once
    /// it exists the API lets only a signed-in browser ask, so a takeover needs the password.
    ///
    /// The device that drove setup goes back to Untrusted, loses its internet, and every session
    /// started on it ends, so its browser is signed out and its live sockets close. The new one is
    /// placed in Home and, once the password is saved, has the internet. After a takeover from
    /// another device the wizard starts again at its first step, with everything saved kept and
    /// Forward still reaching as far as it went; taking setup nobody drove keeps its place. Asked by
    /// the device driving setup already, nothing changes. Refused once the appliance is activated.
    pub async fn take_over(&self, caller: Option<&DeviceId>) -> Result<Setup, Error> {
        let mut conn = self.connection.lock().await;
        let (setup, desired, before, state) = {
            let mut store = self.store();
            let before = store.state()?;
            state::check_wizard_open(&before)?;
            let seen = store.seen_devices()?;
            let state = rules::claim(&before, seen.iter().find(|seen| Some(&seen.id) == caller));
            let mut place = store.wizard_place()?;
            if state == before {
                return Ok(derive::setup(&before, &place));
            }
            store.save_state(&state)?;
            if let Some(first) = &before.driving_setup {
                store.end_sessions_on(first)?;
                place = place.started_again();
                store.save_wizard_place(&place)?;
            }
            let ports = self.ports().clone().unwrap_or_default();
            let desired = derive::desired(
                &state,
                &seen,
                &store.seen_infrastructure()?,
                &ports,
                self.now().as_ref(),
                self.since_boot(),
                None,
            );
            (derive::setup(&state, &place), desired, before, state)
        };
        // Clients hear of both devices and of setup. The first device's live sockets, their session
        // ended, close on the first of these.
        self.setup_saved(&mut conn, (&before, &state), desired, setup.clone()).await?;
        Ok(setup)
    }

    /// What follows a change of the state saved in first boot that moves who drives setup (the
    /// password saved, a takeover): like any change of the state, the HAL is handed what follows from
    /// it, and clients hear every device that changed, then `setup` as it is now.
    async fn setup_saved(
        &self,
        conn: &mut HalConnection,
        (before, after): (&state::State, &state::State),
        desired: Desired,
        setup: Setup,
    ) -> Result<(), Error> {
        let changed = self.state_changed(before, after);
        hand_over_saved(conn, desired).await;
        self.announce_all(changed?);
        self.announce(Changed::Setup(setup));
        Ok(())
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
    /// From then on every change people make is a revision too (see [`Engine::commit`]).
    pub async fn activate(&self, by: Option<Author>) -> Result<Revision, Error> {
        let mut conn = self.connection.lock().await;
        state::check_activate(&self.store().state()?)?;
        // While no HAL is connected nobody knows what the ports see either, so the WAN couldn't be
        // fixed.
        let Stamp { made_at, made_by } = stamp_revision(&conn, by, "it can't be activated").await?;
        let (revision, desired) = {
            let mut store = self.store();
            let mut state = store.state()?;
            let ports = self.ports().clone().unwrap_or_default();
            state.wan_port = derive::wan_port(&state, Some(&ports.leases));
            state.activated = true;
            // First boot is over: nobody drives setup, and the device that did is routed as its
            // group says, in Home unless someone moved it.
            state.driving_setup = None;
            let made =
                RevisionStatus { made_at, made_by: Some(made_by), summary: "Activated".into(), same_as_now: true };
            let revision = store.save_revision(&state, &made, WindowAfter::Unchanged)?;
            // Announced once saved, as `commit` does with every revision after it.
            self.announce(Changed::Revision(revision.clone()));
            self.announce(Changed::Setup(derive::setup(&state, &store.wizard_place()?)));
            (
                revision,
                derive::desired(
                    &state,
                    &store.seen_devices()?,
                    &store.seen_infrastructure()?,
                    &ports,
                    self.now().as_ref(),
                    self.since_boot(),
                    None,
                ),
            )
        };
        hand_over_saved(&mut conn, desired).await;
        Ok(revision)
    }

    /// Every revision, oldest first. Empty until Activate.
    pub fn revisions(&self) -> Result<Vec<Revision>, Error> {
        Ok(self.store().revisions()?)
    }

    /// The latest revisions, newest first: the activity log as clients list it. A page of
    /// [`REVISIONS_PER_PAGE`] at most, from the newest, or with `before`, from the one before that.
    /// Each has when, who and what changed; the whole state it holds stays in the store.
    pub fn latest_revisions(&self, before: Option<RevisionId>) -> Result<Vec<Revision>, Error> {
        Ok(self.store().latest_revisions(before, REVISIONS_PER_PAGE)?)
    }

    /// Whether the admin password is saved. From then on every request needs a session.
    pub fn password_saved(&self) -> Result<bool, Error> {
        Ok(self.store().state()?.password_saved())
    }

    /// Whether the appliance is activated: first boot is over.
    pub fn activated(&self) -> Result<bool, Error> {
        Ok(self.store().state()?.activated)
    }

    /// The appliance's own address on the LAN, once it has picked a LAN subnet.
    pub fn lan_address(&self) -> Result<Option<std::net::Ipv4Addr>, Error> {
        Ok(self.store().state()?.lan.map(|lan| lan.address()))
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
    pub async fn change_password(&self, id: &AccountId, password: &str, by: Option<Author>) -> Result<Account, Error> {
        state::check_password(password)?;
        if !self.store().state()?.accounts.contains_key(id) {
            return Err(no_account(id).into());
        }
        let hash = self.hash_password(password).await;
        let mut conn = self.connection.lock().await;
        let mut state = self.store().state()?;
        let saved = state.accounts.get_mut(id).ok_or_else(|| no_account(id))?;
        saved.password_hash = hash;
        let account = derive::account(id, saved);
        let desired = self.commit(&mut conn, by, &state, format!("Changed the password of {id}")).await?;
        hand_over_saved(&mut conn, desired).await;
        Ok(account)
    }

    /// Restarts the box, keeping everything: the HAL reboots it, which stops the core too, and the
    /// box starts again with all that is in the store. It is no change to the state, so it is no
    /// revision: History doesn't list it. Refused from nobody signed in, and while no HAL is
    /// connected.
    pub async fn restart(&self, by: Option<Author>) -> Result<(), Error> {
        let by = by.ok_or_else(Refusal::not_signed_in)?;
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't restart"))?;
        tracing::warn!("restarting the box, as {} asked", by.account);
        hal.reboot().await?;
        Ok(())
    }

    /// Starts a factory reset, once `password` is the admin password, typed again: from now on it is
    /// under way, even across a power cut (see [`crate::factory_reset`]), and the core stops serving to
    /// finish it ([`Engine::factory_reset_asked`]). A wrong password is refused, as at sign-in, and
    /// so is any before the admin password is saved. It is no revision: History is erased with
    /// everything else.
    pub async fn factory_reset(&self, password: &str) -> Result<(), Error> {
        let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
        let Some(hash) = hash else {
            return Err(Refusal::wrong_password().into());
        };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        self.begin_factory_reset("with the admin password")
    }

    /// Starts a factory reset without the password, the last resort for an owner who forgot it, once
    /// the recovery is open to `caller`, the device asking ([`Engine::recovery_open`]): it is alone
    /// with the box, soon after the box booted. From then on it goes as with the password: under
    /// way even across a power cut, and the box powers off once it is done. Refused (422
    /// `not_alone`) while the recovery isn't open to that device. It is no revision either.
    pub async fn factory_reset_alone(&self, caller: Option<&DeviceId>) -> Result<(), Error> {
        if !self.recovery_open(caller).await? {
            return Err(Refusal::invalid(
                "not_alone",
                "A factory reset without the password needs this device alone with the router, within 10 minutes \
                 of starting it: unplug everything else, restart the router, and connect only this device by \
                 cable.",
            )
            .into());
        }
        self.begin_factory_reset("without the password, from the one device alone with the box")
    }

    /// Begins the factory reset: its marker is written, so it is finished even after a power cut, and
    /// the core stops serving to finish it ([`Engine::factory_reset_asked`]). `how` says how it was
    /// asked for, in the journal.
    fn begin_factory_reset(&self, how: &str) -> Result<(), Error> {
        if let Some(files) = self.files.get() {
            files.begin().map_err(|e| StoreError::new(format!("the factory reset couldn't begin: {e}")))?;
        }
        tracing::warn!("a factory reset was asked for, {how}");
        self.factory_reset.send_replace(true);
        Ok(())
    }

    /// Whether the recovery is open to `caller`, the device a request comes from: the box booted
    /// less than 10 minutes ago, and the HAL has heard that device, and nothing else, on its ports for
    /// a minute at least ([`recovery::alone`]). The HAL's clock is read afresh, so the ten minutes
    /// are the box's own, to the moment. `false` from no device the core can tell, while no HAL is
    /// connected, and when its clock can't be read: the recovery opens only on proof.
    pub async fn recovery_open(&self, caller: Option<&DeviceId>) -> Result<bool, Error> {
        let Some(caller) = caller else { return Ok(false) };
        let Some(hal) = self.connection.lock().await.hal.clone() else { return Ok(false) };
        let since_boot = match hal.now().await {
            Ok(reading) => reading.since_boot(),
            Err(e) => {
                tracing::warn!("the HAL's clock couldn't be read, so the recovery stays closed: {e}");
                return Ok(false);
            }
        };
        let store = self.store();
        let state = store.state()?;
        let ports = self.ports().clone().unwrap_or_default();
        let Some(admitted) = recovery::alone(&state, &ports, Some(since_boot)) else { return Ok(false) };
        Ok(store.seen_device(caller)?.is_some_and(|device| device.hardware_addresses.contains(&admitted)))
    }

    /// Resolves once a factory reset was asked for ([`Engine::factory_reset`]).
    pub async fn factory_reset_asked(&self) {
        let mut asked = self.factory_reset.subscribe();
        let _ = asked.wait_for(|asked| *asked).await;
    }

    // ---- installing onto the box's disk, from the install stick ----

    /// The appliance itself, as `GET /system` answers it: whether the box runs live, and then the
    /// disks it may be installed onto, named ([`crate::disks`]), as the HAL lists them now. None
    /// while no HAL is connected, or while it can't list them.
    pub async fn system(&self) -> System {
        let live = self.runs_live();
        let disks = if live { self.install_disks().await.unwrap_or_default() } else { vec![] };
        System::now(live, disks)
    }

    /// The disks an install may use, named, as the HAL lists them now.
    async fn install_disks(&self) -> Result<Vec<InstallDisk>, Error> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't list its disks"))?;
        match hal.disks().await {
            Ok(listed) => Ok(disks::offered(&listed)),
            Err(e) => {
                tracing::warn!("the HAL couldn't list the disks: {e}");
                Err(e.into())
            }
        }
    }

    /// Installs the system onto `disk` (an id of [`Engine::system`]'s disks), from the install stick
    /// the box runs live from, carrying everything the router has now, or the configuration file
    /// `brought`: the HAL erases the disk, copies the system onto it and puts the carried snapshot
    /// ([`Snapshot::carry`]) on its new `/var`, so the installed router starts on that setup, with the
    /// live box's certificate (a file holds none). It is a job: it answers at once, and clients follow
    /// its phases on the `jobs` topic, up to "remove the stick", once the disk is ready. Then the box
    /// restarts from its disk as soon as the stick is out, and the job is done. A failure fails the
    /// job, and the live router goes on as it was.
    ///
    /// What the router has now is carried with the wizard past its first page, should it be there:
    /// installing was the welcome's choice, so the installed router goes on at the check. A file brought
    /// is carried as it is, and opens as a restore's does: before the admin password is saved,
    /// `password` is the file's; once it is, `password` is the admin password, which opens the file too
    /// unless `file_password` is needed ([`Engine::restore`]).
    ///
    /// Refused while the box doesn't run live (409 `not_live`), while an install runs (409
    /// `installing`), with a wrong admin password once there is one (401 `wrong_password`), a file
    /// that doesn't open or is from another box as a restore refuses it, and for a disk that isn't
    /// offered (422 `no_such_disk`). It is no revision: it changes nothing of the live router's setup.
    pub async fn install(
        self: &Arc<Self>,
        disk: &str,
        password: &str,
        brought: Option<Brought>,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        if !self.runs_live() {
            return Err(Refusal::conflict(
                "not_live",
                "The router runs from its own disk already, not from the USB stick: there is nothing to install.",
            )
            .into());
        }
        let snapshot = match brought {
            Some(brought) => {
                let imported = self.open(brought.file, password, brought.file_password.as_deref()).await?;
                self.check_box(&imported, brought.another_box)?;
                Some(imported.store)
            }
            None => {
                let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
                if let Some(hash) = hash
                    && !self.password_matches(password, &hash).await
                {
                    return Err(Refusal::wrong_password().into());
                }
                None
            }
        };
        if self.installing.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(Refusal::conflict("installing", "The router is installing already.").into());
        }
        let started = self.start_install(disk, snapshot, by).await;
        if started.is_err() {
            self.installing.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        started
    }

    async fn start_install(
        self: &Arc<Self>,
        disk: &str,
        brought: Option<Vec<u8>>,
        by: Option<Author>,
    ) -> Result<Job, Error> {
        let hal = self.connection.lock().await.hal.clone().ok_or_else(|| no_hal("it can't install"))?;
        let offered = disks::offered(&hal.disks().await?);
        let named = offered.into_iter().find(|d| d.id == disk).ok_or_else(|| {
            Refusal::invalid(
                "no_such_disk",
                format!("There is no disk {disk:?} to install onto: choose one the router offers."),
            )
        })?;
        let at = self.now().ok_or_else(|| no_hal("it can't install"))?.timestamp();
        let files = self.files.get().ok_or_else(|| StoreError::new("this core keeps no files to carry"))?;
        let what = if brought.is_some() { "the configuration file brought" } else { "the setup" };
        // Either way with the live box's certificate: a file holds none, and the box keeps its own.
        let store = match brought {
            Some(store) => store,
            None => self.carried_image()?,
        };
        let carry = Snapshot::of(files, store)
            .and_then(|snapshot| snapshot.carry(files))
            .map_err(|e| StoreError::new(format!("the setup couldn't be written to carry onto the disk: {e}")))?;
        let stream = match hal.install(disk, &carry.to_string_lossy()).await {
            Ok(stream) => stream,
            Err(e) => {
                discard_carried(files);
                return Err(e.into());
            }
        };
        let job = self.held_jobs().start(JobKind::Install, INSTALL_PHASES, by, at);
        tracing::warn!("installing onto {} ({}), carrying {what}", named.name, named.technical);
        self.announce(Changed::Job(job.clone()));
        tokio::spawn(self.clone().run_install(job.id.clone(), stream));
        Ok(job)
    }

    /// The store as an install carries it: as it is, but with the wizard past its first page, the
    /// welcome, should it be there, since installing was the welcome's choice. The live router's own
    /// wizard stays where it is.
    fn carried_image(&self) -> Result<Vec<u8>, Error> {
        let mut store = self.store();
        let place = store.wizard_place()?;
        if place.step != state::Step::Welcome {
            return Ok(store.image()?);
        }
        store.save_wizard_place(&place.started_again())?;
        let image = store.image();
        store.save_wizard_place(&place)?;
        Ok(image?)
    }

    /// Follows the install of job `id`, phase by phase, to its end: done once the disk is ready and
    /// the HAL goes away as the box restarts, failed otherwise. A failed install's carried snapshot
    /// goes from the live box. Once done, the core stops to start again ([`Engine::restore_asked`]) on
    /// what it carried, left in place: on a box the reboot is under way and the core never starts
    /// again on the stick; the simulator's box keeps its core, which then starts as the installed
    /// box's does.
    async fn run_install(self: Arc<Self>, id: JobId, mut phases: BoxStream<'static, Result<HalPhase, HalError>>) {
        let mut ready = false;
        let mut failed = None;
        while let Some(phase) = phases.next().await {
            let phase = match phase {
                Ok(phase) => phase,
                Err(e) => {
                    failed = Some(format!("The install failed: {e}"));
                    break;
                }
            };
            let (phase, done) = match phase {
                HalPhase::Erasing => (InstallPhase::Erasing, 1),
                HalPhase::Copying => (InstallPhase::Copying, 2),
                HalPhase::Finishing => (InstallPhase::Finishing, 3),
                HalPhase::RemoveMedia => (InstallPhase::RemoveStick, 4),
            };
            ready = phase == InstallPhase::RemoveStick;
            if ready {
                tracing::warn!("the disk is ready: the box restarts from it once the stick is out");
            }
            self.change_job(&id, |status| {
                status.phase = Some(phase);
                status.progress.done = done;
                true
            });
        }
        if failed.is_none() && !ready {
            failed = Some("The install stopped before the disk was ready: the router lost its hardware.".into());
        }
        let done = failed.is_none();
        match &failed {
            Some(why) => {
                tracing::error!("{why}");
                if let Some(files) = self.files.get() {
                    discard_carried(files);
                }
            }
            None => tracing::info!("the stick is out: the box restarts from its disk"),
        }
        self.installing.store(false, std::sync::atomic::Ordering::SeqCst);
        self.change_job(&id, |status| {
            status.state = if failed.is_some() { JobState::Failed } else { JobState::Done };
            status.error = failed;
            true
        });
        if done {
            tracing::warn!("the core starts again on what the install carried, as the box does from its disk");
            self.restore.send_replace(true);
        }
    }

    /// The configuration file, encrypted with `password`, once it is the admin password: the whole
    /// store and the box it is made on ([`crate::configuration`]), but not the certificate, which is
    /// the box's, with its file name, which says the day by the HAL's clock in the appliance's time
    /// zone. A wrong password is refused, as at sign-in, and so is any before the admin password is
    /// saved. It changes nothing.
    pub async fn configuration(&self, password: &str) -> Result<(String, Vec<u8>), Error> {
        let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
        let Some(hash) = hash else {
            return Err(Refusal::wrong_password().into());
        };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        let image = self.store().image()?;
        let day = self.clock().as_ref().map(|reading| reading.now.date());
        let from = self.this_box();
        let password = password.to_owned();
        let file = self.with_scrypt(move || configuration::export(&image, from.as_ref(), &password)).await;
        tracing::info!("the configuration was downloaded");
        Ok((configuration::file_name(day), file))
    }

    /// The box the connected HAL named in its handshake ([`crate::hal_link`] says so as it connects).
    pub fn is_on_box(&self, from: Origin) {
        *self.on_box.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(from);
    }

    fn this_box(&self) -> Option<Origin> {
        self.on_box.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Restores the configuration file `file`. Both ways are risky changes: they open the confirm
    /// window, and unless a client confirms it in time, the router goes back to what it had.
    ///
    /// - **On a router with History** (activated), the file's state (what a revision holds: names,
    ///   groups, pauses, schedules, the WAN, the LAN, the accounts with their passwords) is put in
    ///   place as a new revision, "Restored a configuration", as a rollback puts an earlier one
    ///   ([`Engine::roll_back`]): answered with the confirm window, and reverted as any change in it.
    ///   The router keeps its own History, its sessions, what it observed, its wizard's place and its
    ///   certificate, and the core goes on serving. A file from before Activate is put in place
    ///   activated, as Activate would leave it: every revision holds the router activated.
    /// - **On a router without History yet** (first boot, live before Activate), the file replaces
    ///   the whole store, History included: from now on its snapshot is put in place at the core's
    ///   next start, even after a power cut ([`crate::snapshot`]), and the core stops serving to start
    ///   again on it ([`Engine::restore_asked`]). Once it has, a file with History opens its confirm
    ///   window, and unless a client confirms it in time, the core goes back to the store it had
    ///   before.
    ///
    /// Either way the box keeps its own certificate: a file holds none (one made before files held
    /// none has it ignored), so a browser that trusts the router now trusts it after the restore.
    ///
    /// Before the admin password is saved, anyone may restore, as anyone may take setup over:
    /// `password` is the file's. Once it is saved, the caller is signed in and `password` must be the
    /// admin password (refused as at sign-in otherwise), which opens the file too, unless the file was
    /// downloaded with another: then `file_password` opens it, and while there is none the restore is
    /// refused with 422 `file_password_needed`. A file made on another box is refused with 409
    /// `another_box`, before anything changes, unless `another_box` says to go on. `by` and `caller`
    /// are as for a rollback: a restore is never refused for what it does to the caller's device.
    pub async fn restore(
        &self,
        file: Vec<u8>,
        password: &str,
        file_password: Option<&str>,
        another_box: bool,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<Restored, Error> {
        let imported = self.open(file, password, file_password).await?;
        self.check_box(&imported, another_box)?;
        self.put_in_place(&imported.store, by, caller, "").await
    }

    /// What the configuration file `file` holds, opened as a restore or an install opens it: before
    /// the admin password is saved, with `password`, the file's; once it is, `password` must be the
    /// admin password (refused as at sign-in otherwise), which opens the file too, unless the file was
    /// downloaded with another: then `file_password` opens it, and while there is none it is refused
    /// with 422 `file_password_needed`.
    async fn open(
        &self,
        file: Vec<u8>,
        password: &str,
        file_password: Option<&str>,
    ) -> Result<configuration::Imported, Error> {
        let hash = self.store().state()?.accounts.get(&AccountId::root()).map(|a| a.password_hash.clone());
        let Some(hash) = hash else { return self.import(file, password).await };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        match (self.import(file, file_password.unwrap_or(password)).await, file_password) {
            (Err(Error::Refused(r)), None) if r.code() == "wrong_password" => Err(Refusal::invalid(
                "file_password_needed",
                "The admin password doesn't open this file: type the password it was downloaded with.",
            )
            .into()),
            (Err(Error::Refused(r)), Some(_)) if r.code() == "wrong_password" => {
                Err(Refusal::wrong("wrong_file_password", "Incorrect file password.").into())
            }
            (imported, _) => imported,
        }
    }

    /// Restores the configuration file `file` without signing in, with the password it was downloaded
    /// with, from the one device alone with the box soon after it booted ([`Engine::recovery_open`]):
    /// the way back for an owner who forgot the router's password and has a file whose password they
    /// know. Otherwise as [`Engine::restore`]: on a router with History, the revision is the root
    /// account's, and the device signs in with the file's password to confirm it. Refused (422
    /// `not_alone`) while the recovery isn't open to `caller`.
    pub async fn restore_alone(
        &self,
        caller: Option<&DeviceId>,
        file: Vec<u8>,
        password: &str,
        another_box: bool,
    ) -> Result<Restored, Error> {
        if !self.recovery_open(caller).await? {
            return Err(Refusal::invalid(
                "not_alone",
                "Restoring without the router's password needs this device alone with the router, within 10 \
                 minutes of starting it: unplug everything else, restart the router, and connect only this device \
                 by cable.",
            )
            .into());
        }
        let imported = self.import(file, password).await?;
        self.check_box(&imported, another_box)?;
        let root = Author { account: AccountId::root(), via: Via::Web };
        let how = ", without the router's password, from the one device alone with the box";
        self.put_in_place(&imported.store, Some(root), caller, how).await
    }

    /// Refuses a file made on another box than this one (409 `another_box`), unless the owner said to
    /// go on: its ports and devices may not match. A file that names no box, or a HAL that named none,
    /// can't be told apart, and goes on.
    fn check_box(&self, imported: &configuration::Imported, another_box: bool) -> Result<(), Error> {
        let (Some(from), Some(here)) = (&imported.from, self.this_box()) else { return Ok(()) };
        if another_box || from.id.is_empty() || here.id.is_empty() || from.id == here.id {
            return Ok(());
        }
        Err(Refusal::conflict("another_box", from.another_box()).into())
    }

    /// What the configuration file `file` holds, opened with `password`, or why it can't be restored.
    async fn import(&self, file: Vec<u8>, password: &str) -> Result<configuration::Imported, Error> {
        let password = password.to_owned();
        let imported = self.with_scrypt(move || configuration::import(&file, &password)).await;
        imported.map_err(|refused| {
            match refused {
                configuration::Refused::WrongPassword => Refusal::wrong("wrong_password", "Incorrect file password."),
                configuration::Refused::NotAConfiguration => {
                    Refusal::invalid("not_a_configuration", NOT_A_CONFIGURATION)
                }
                configuration::Refused::TooNew => Refusal::invalid(
                    "too_new",
                    "This file was made by a newer version of Wrenway: update this router first.",
                ),
            }
            .into()
        })
    }

    /// `work`, which runs scrypt, on a thread of its own and one at a time: scrypt takes a second
    /// and 256 MiB on purpose, and a restore before sign-in needs no session, so without a limit
    /// anyone on the network could run the router out of memory.
    async fn with_scrypt<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static) -> T {
        let _turn = self.scrypt.acquire().await.expect("the semaphore is never closed");
        tokio::task::spawn_blocking(work).await.expect("scrypt never panics")
    }

    /// Puts the restored `snapshot` in place, as [`Engine::restore`] says: as a revision on a router
    /// with History, or as the whole store on one without. `how` says how it was asked for, in the
    /// journal.
    async fn put_in_place(
        &self,
        store: &[u8],
        by: Option<Author>,
        caller: Option<&DeviceId>,
        how: &str,
    ) -> Result<Restored, Error> {
        if !self.activated()? {
            self.begin_restore(store, how)?;
            return Ok(Restored::StartsAgain);
        }
        let file = SqliteStore::from_image(store).and_then(|store| store.state()).map_err(|e| {
            tracing::warn!("a configuration file's store doesn't read: {e}");
            Refusal::invalid("not_a_configuration", NOT_A_CONFIGURATION)
        })?;
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let state = activated_as_activate_leaves_it(file, self.ports().as_ref());
        let summary = "Restored a configuration".to_owned();
        let desired = self.commit_change(&mut conn, by, &state, summary, true, caller).await?;
        let changed = self.state_changed(&before, &state);
        hand_over_saved(&mut conn, desired).await;
        self.announce_all(changed?);
        tracing::warn!("a configuration is restored{how}, as a revision pending until it is confirmed");
        let window = self.confirm_window()?.ok_or_else(|| Error::Refused(not_pending(None)))?;
        Ok(Restored::InHistory(window))
    }

    /// Begins a restore: the snapshot is written next to the store, with its marker, so it is put in
    /// place at the core's next start even after a power cut, and the core stops serving to start
    /// again on it ([`Engine::restore_asked`]). `how` says how it was asked for, in the journal.
    fn begin_restore(&self, store: &[u8], how: &str) -> Result<(), Error> {
        if let Some(files) = self.files.get() {
            Snapshot::restoring(store.to_vec())
                .write(files)
                .map_err(|e| StoreError::new(format!("the restore couldn't begin: {e}")))?;
        }
        tracing::warn!("a configuration is being restored{how}: the core starts again on it");
        self.restore.send_replace(true);
        Ok(())
    }

    /// Says that the core started on a configuration just restored ([`crate::snapshot::put_in_place`]):
    /// the first HAL to connect opens its confirm window.
    pub fn started_on_a_restore(&self) {
        self.restoring.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).started_on = true;
    }

    fn restoring(&self) -> MutexGuard<'_, Restoring> {
        self.restoring.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether a restore made before this start is still unconfirmed: the core restarted (a power cut,
    /// a crash) before anyone confirmed it, so it goes back to what it had before, as any change
    /// pending at a start is reverted.
    fn restore_unconfirmed_at_start(&self) -> bool {
        !self.restoring().started_on && self.files.get().is_some_and(snapshot::pending)
    }

    /// Opens the confirm window of the restore the core just started on, `now` by the HAL's clock: a
    /// revision of the restored state as it is, by the root account, pending for [`CONFIRM_WITHIN`].
    /// A configuration from before Activate opens none: then every device reaches the setup anyway,
    /// so nobody can be cut off, and the restore is kept at once.
    fn open_restore_window(&self, now: jiff::Timestamp) -> Result<Vec<Changed>, Error> {
        let mut store = self.store();
        let state = store.state()?;
        if !state.activated {
            drop(store);
            self.keep_restore();
            return Ok(vec![]);
        }
        let made = RevisionStatus {
            made_at: now,
            made_by: Some(Author { account: AccountId::root(), via: Via::Web }),
            summary: "Restored a configuration".into(),
            same_as_now: true,
        };
        let revision = store.save_revision(&state, &made, WindowAfter::Pending { deadline: now + CONFIRM_WITHIN })?;
        self.restoring().window = true;
        tracing::warn!("the restored configuration is pending until it is confirmed");
        Ok(vec![Changed::Revision(revision), Changed::ConfirmWindow(confirm_window_in(&**store, self.now().as_ref())?)])
    }

    /// The restore is confirmed (or there is nothing to confirm): what the core had before it goes.
    fn keep_restore(&self) {
        self.restoring().window = false;
        if let Some(files) = self.files.get()
            && let Err(e) = snapshot::keep(files)
        {
            tracing::error!("what the router had before the restore couldn't be removed: {e}");
        }
    }

    /// The restore wasn't confirmed: the core stops, and starts again on what it had before it
    /// ([`crate::snapshot::revert`]), as a box that restarts. `why` is for the journal.
    fn revert_restore(&self, why: &str) {
        self.restoring().window = false;
        if let Some(files) = self.files.get()
            && let Err(e) = snapshot::revert(files)
        {
            tracing::error!("the restore couldn't be reverted: {e}");
            return;
        }
        tracing::warn!("the restored configuration is reverted, {why}: the core starts again on what it had before");
        self.restore.send_replace(true);
    }

    /// Resolves once a restore was asked for ([`Engine::restore`]), or reverted: the core then stops,
    /// and starts again on what was restored, or on what it had before.
    pub async fn restore_asked(&self) {
        let mut asked = self.restore.subscribe();
        let _ = asked.wait_for(|asked| *asked).await;
    }

    /// `device` is the device the request comes from, when the core can tell: the session is
    /// started on it, and ends should another device take setup over from it.
    pub async fn sign_in(&self, id: &AccountId, password: &str, device: Option<&DeviceId>) -> Result<String, Error> {
        let hash = {
            let state = self.store().state()?;
            let account = state.accounts.get(id).ok_or_else(|| no_account(id))?;
            account.password_hash.clone()
        };
        if !self.password_matches(password, &hash).await {
            return Err(Refusal::wrong_password().into());
        }
        if let Some(device) = device
            && self.activated()?
            && self.recovery_open(Some(device)).await?
        {
            self.recover(device, id).await?;
        }
        let (token, token_hash) = credentials::new_session();
        self.store().add_session(&token_hash, id, device)?;
        Ok(token)
    }

    /// The recovery sign-in: `device`, alone with the box soon after it booted, signed in to
    /// `account`, so it moves into Home, resumed, as the owner's trusted device. Everything else is
    /// kept. It is a revision by that account, which History lists. A move the rules refuse (Home has
    /// no management access) is logged and left: the device still reaches the management while the
    /// recovery lasts.
    async fn recover(&self, device: &DeviceId, account: &AccountId) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        let (seen, before) = {
            let store = self.store();
            (store.seen_devices()?, store.state()?)
        };
        let patch = DeviceSpecPatch { group: Some(GroupId::home()), paused: Some(false), ..Default::default() };
        let operation = Operation::UpdateDevice { id: device.clone(), spec: patch };
        let context = changeset::Context { seen: &seen, ..Default::default() };
        let Some(Made { state, summary }) = operation.apply(&before, &context)? else {
            return Ok(());
        };
        let by = Author { account: account.clone(), via: Via::Web };
        let summary = format!("{summary}, signing in on it alone with the router");
        let desired = match self.commit_change(&mut conn, Some(by), &state, summary, false, Some(device)).await {
            Err(Error::Refused(refusal)) => {
                tracing::warn!("the recovery sign-in couldn't move {device} into Home: {refusal}");
                return Ok(());
            }
            desired => desired?,
        };
        tracing::warn!("{device} signed in alone with the box, and is in Home now");
        let seen = seen.iter().find(|seen| seen.id == *device).ok_or_else(|| no_device(device))?;
        let moved = derive::device(&state, seen, &self.online());
        self.saved(&mut conn, desired, Changed::Device(moved)).await;
        Ok(())
    }

    /// Saves the admin password, which creates the root account, and starts a session for the
    /// browser that saved it. It answers with the account and the new session's token. Refused
    /// when the root account exists already: from then on its password is changed, not saved.
    ///
    /// `caller` is the device the request comes from, when the core can tell: it claims setup
    /// ([`rules::claim`]), as a takeover would, and its session is started on it. From now on it
    /// drives setup, is placed in Home, and alone has the internet until Activate; clients hear of
    /// it. Saved from no device the core can tell, nobody drives setup.
    ///
    /// `time_zone` is the time zone of the browser that saves it, sent without asking: from now on
    /// the appliance tells the time of day in it (UTC until then), and clients hear of every
    /// schedule and access group that it changes. Refused when the time zone database doesn't know
    /// it, and then nothing is saved.
    pub async fn save_password(
        &self,
        password: &str,
        time_zone: Option<&str>,
        caller: Option<&DeviceId>,
    ) -> Result<(Account, String), Error> {
        state::check_password(password)?;
        time_zone.map(state::check_time_zone).transpose()?;
        let hash = self.hash_password(password).await;
        let mut conn = self.connection.lock().await;
        let (account, token, desired, before, state, setup, earlier) = {
            let mut store = self.store();
            let before = store.state()?;
            let seen = store.seen_devices()?;
            let caller = seen.iter().find(|seen| Some(&seen.id) == caller);
            let mut state = rules::claim(&before, caller);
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
            if let Some(zone) = time_zone {
                state.time_zone = Some(zone.to_owned());
            }
            store.save_state(&state)?;
            let earlier = self.rezone_clock(&state);
            let (token, token_hash) = credentials::new_session();
            store.add_session(&token_hash, &root, caller.map(|device| &device.id))?;
            let ports = self.ports().clone().unwrap_or_default();
            let desired = derive::desired(
                &state,
                &seen,
                &store.seen_infrastructure()?,
                &ports,
                self.now().as_ref(),
                self.since_boot(),
                None,
            );
            let setup = derive::setup(&state, &store.wizard_place()?);
            (account, token, desired, before, state, setup, earlier)
        };
        // Clients hear of the device that claimed setup, now in Home, and of what the time zone changed.
        self.setup_saved(&mut conn, (&before, &state), desired, setup).await?;
        self.announce_all(differences((&state, earlier.as_ref()), (&state, self.now().as_ref())));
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

    /// Saves a change people made: `state` is the whole state with the change made, and `summary`
    /// says what changed. This is the one way every change is saved, from a rename to a new
    /// password, so every kind of change becomes a revision the same way. It answers what the HAL
    /// should be handed now, for [`Engine::saved`].
    ///
    /// Called under the connection lock, once the change is checked and known to change something:
    /// a change that can't be made, or makes no difference, is answered before this, without the
    /// HAL's clock. Nothing else changes the state while the connection lock is held, so the state
    /// read for the check is still the current one here.
    ///
    /// - Before Activate, the state is saved as it is, and is no revision: history starts at
    ///   Activate.
    /// - From Activate on, it is saved as a revision too, stamped with the time by the HAL's clock
    ///   and who made it (`by`), and every live subscriber hears of the new revision. A change from
    ///   nobody signed in is refused then, and so is one while no HAL is connected, since there is no
    ///   clock to stamp it with.
    /// - The rules ([`rules::check`]) decide whether it may be made, and whether it is risky. A risky
    ///   change is saved the same way, at once, and opens the confirm window in the same
    ///   transaction: it reverts [`CONFIRM_WITHIN`] after it was made, by the HAL's clock, unless it
    ///   is confirmed ([`Engine::confirm`]). Every live subscriber hears of the window too.
    /// - While a window is open, every change joins it, whoever makes it and whether or not it is
    ///   risky by itself: it is saved at once, in the window, and the deadline moves to
    ///   [`CONFIRM_WITHIN`] after it. The changes in the window are confirmed or reverted together.
    ///   A change made once the deadline has passed by the HAL's clock comes too late to join: the
    ///   window reverts then and there, and the change is refused, since it was made on top of
    ///   what was just reverted.
    ///
    /// It takes the HAL connection to change (`&mut`), not only to read, because a change that comes
    /// too late hands the HAL the reverted state itself, before it is refused.
    ///
    /// It hands the rules no caller: it is for the single writes that never pause or move a device,
    /// nor pause a group (the WAN, the schedules and their overrides, a new password). Those that may
    /// call [`Engine::commit_change`] with the device the request comes from.
    async fn commit(
        &self,
        conn: &mut HalConnection,
        by: Option<Author>,
        state: &state::State,
        summary: String,
    ) -> Result<Desired, Error> {
        self.commit_change(conn, by, state, summary, false, None).await
    }

    /// [`Engine::commit`], for a change that is a rollback when `rollback` is set, asked from the device
    /// `caller` when the core can tell, which the rules need: the lockout rules, and whether it cuts
    /// the caller's own management access. A single write that may pause or move a device, or pause
    /// a group, hands its caller in here, as a changeset does.
    async fn commit_change(
        &self,
        conn: &mut HalConnection,
        by: Option<Author>,
        state: &state::State,
        summary: String,
        rollback: bool,
        caller: Option<&DeviceId>,
    ) -> Result<Desired, Error> {
        // The time is asked of the HAL while the store is not locked: the store's lock is never held
        // while the engine waits on the HAL. (The state and the window are read in a statement of
        // their own, so the lock taken to read them is let go before the wait.)
        let (before, window, caller) = {
            let store = self.store();
            let caller = caller.map(|id| store.seen_device(id)).transpose()?.flatten();
            (store.state()?, store.window()?, caller)
        };
        let verdict =
            rules::check(&rules::Change { before: &before, after: state, rollback, caller: caller.as_ref() })?;
        let stamp = match before.activated {
            true => Some(stamp_revision(conn, by, "nothing can be changed").await?),
            false => None,
        };
        // The window may have run out before the HAL's reading of its deadline reached the core.
        // Then its changes revert, and this change, worked out on top of them, isn't made: it would
        // bring them back.
        if let Some(Stamp { made_at, .. }) = &stamp
            && self.revert_if_run_out(conn, *made_at).await?
        {
            return Err(Refusal::conflict(
                "reverted",
                "The changes waiting to be confirmed were reverted just now, since nobody confirmed them in \
                 time, and this change was made on top of them. Look again, and make it again if it is still \
                 wanted.",
            )
            .into());
        }
        let mut store = self.store();
        match stamp {
            None => store.save_state(state)?,
            Some(Stamp { made_at, made_by }) => {
                let made = RevisionStatus { made_at, made_by: Some(made_by), summary, same_as_now: true };
                // A risky change opens the window. While one is open, every change joins it, risky
                // or not: a revert returns to the last confirmed revision, so it takes back every
                // change made since, and each one gets the full 90 seconds to be confirmed.
                let pending = verdict == Verdict::Risky || window.is_some();
                let window_after = match pending {
                    true => WindowAfter::Pending { deadline: made_at + CONFIRM_WITHIN },
                    false => WindowAfter::Unchanged,
                };
                let revision = store.save_revision(state, &made, window_after)?;
                self.announce(Changed::Revision(revision));
                if pending {
                    self.announce(Changed::ConfirmWindow(confirm_window_in(&**store, self.now().as_ref())?));
                }
            }
        }
        let ports = self.ports().clone().unwrap_or_default();
        let deadline = store.window()?.map(|w| w.deadline);
        Ok(derive::desired(
            state,
            &store.seen_devices()?,
            &store.seen_infrastructure()?,
            &ports,
            self.now().as_ref(),
            self.since_boot(),
            deadline,
        ))
    }

    // ---- rollback and the confirm window ----

    /// Rolls the appliance back to revision `to`: it returns to that revision's state, exactly as it
    /// was then, as a new revision of its own, so that it can be undone the same way. It is a risky
    /// change: it opens the confirm window (or joins the one open), which it answers with, and
    /// reverts unless that window is confirmed in time.
    ///
    /// Exactly as it was then means the whole state anyone set: names, groups, pauses, schedules,
    /// the WAN, and the accounts, their passwords included. What isn't in a revision stays as it is:
    /// who is signed in (so a rollback signs nobody out, and the client can confirm), the wizard's
    /// place, and everything the appliance only observes. Every revision holds the appliance
    /// activated, so no rollback goes back to first boot.
    ///
    /// `caller` is the device the request comes from, when the core can tell: a rollback that would
    /// pause or move it, or pause its group, is refused as any change is ([`rules::check`]).
    pub async fn roll_back(
        &self,
        to: RevisionId,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<ConfirmWindow, Error> {
        let mut conn = self.connection.lock().await;
        let (before, state) = {
            let store = self.store();
            (store.state()?, store.revision_state(to)?.ok_or_else(|| no_revision(to))?)
        };
        if state == before {
            // The page rules it out, by the revision's `same_as_now`; this is the backstop.
            let message = format!("Nothing would change: the router is already set up as at revision {}.", to.0);
            return Err(Refusal::invalid("already_there", message).into());
        }
        let summary = format!("Rolled back to revision {}", to.0);
        let desired = self.commit_change(&mut conn, by, &state, summary, true, caller).await?;
        let changed = self.state_changed(&before, &state);
        hand_over_saved(&mut conn, desired).await;
        self.announce_all(changed?);
        self.confirm_window()?.ok_or_else(|| Error::Refused(not_pending(None)))
    }

    /// Confirms the confirm window `id`: every change in it stays, and it no longer reverts. The
    /// client that made a risky change confirms it once it reaches the appliance under the new
    /// state, which proves the change didn't cut it off.
    ///
    /// Refused when that window isn't open (it was confirmed or reverted already, or another one is
    /// open), from nobody signed in, and while no HAL is connected: then nobody can tell whether the
    /// change is in effect at all, so the window keeps running, and the client confirms once the HAL
    /// is back. A confirm that comes after the deadline by the HAL's clock is too late, even when the
    /// HAL's reading of the deadline hasn't arrived yet: the change reverts then and there.
    pub async fn confirm(&self, id: RevisionId, by: Option<Author>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        by.ok_or_else(Refusal::not_signed_in)?;
        if self.confirm_window()?.is_none_or(|window| window.id != id) {
            return Err(not_pending(Some(id)).into());
        }
        let Some(hal) = conn.hal.clone() else {
            return Err(no_hal("it can't be confirmed").into());
        };
        // The window may have run out before the HAL's reading of its deadline reached the core:
        // then the confirm is too late.
        let now = hal.now().await?.now.0;
        if self.revert_if_run_out(&mut conn, now).await? {
            return Err(not_pending(Some(id)).into());
        }
        self.store().close_window()?;
        self.announce(Changed::ConfirmWindow(None));
        if self.restoring().window {
            tracing::info!("the restored configuration is confirmed");
            self.keep_restore();
        }
        // The alarm no longer needs to wake the core for the deadline.
        hand_over_saved(&mut conn, self.desired()?).await;
        Ok(())
    }

    /// Whether the open confirm window has run out by `now`, a time just read from the HAL's clock,
    /// before the HAL's reading of its deadline reached the core. If so, its changes revert then and
    /// there, as that reading would have made them: the HAL is handed what follows, and clients hear
    /// of it. This is for a confirm or a change that comes in just then: either is too late.
    async fn revert_if_run_out(&self, conn: &mut HalConnection, now: jiff::Timestamp) -> Result<bool, Error> {
        if self.store().window()?.is_none_or(|window| now < window.deadline) {
            return Ok(false);
        }
        let changed = self.revert(now, Unconfirmed::Deadline)?;
        hand_over_saved(conn, self.desired()?).await;
        self.announce_all(changed);
        Ok(true)
    }

    /// Checks the confirm window against a reading of the HAL's clock, `now`, and gives what clients
    /// must hear: once its deadline has come, the window reverts.
    ///
    /// The deadline is a time by the HAL's clock, so a clock that jumps forward past it (NTP setting a
    /// clock that was behind) reverts the change at once: the safe side, back to a confirmed state. A
    /// clock that jumps back would leave the window open for as long as it jumped, an hour or a year,
    /// with a change that may have cut the owner off. So by any reading at most [`CONFIRM_WITHIN`]
    /// are left: the deadline moves back to that. (A short jump back, to after the change was made,
    /// can still lengthen the window, by less than [`CONFIRM_WITHIN`].)
    fn check_window(&self, now: jiff::Timestamp) -> Result<Vec<Changed>, Error> {
        let Some(window) = self.store().window()? else { return Ok(vec![]) };
        if now >= window.deadline {
            return self.revert(now, Unconfirmed::Deadline);
        }
        if window.deadline > now + CONFIRM_WITHIN {
            self.store().move_deadline(now + CONFIRM_WITHIN)?;
            return Ok(vec![Changed::ConfirmWindow(self.confirm_window()?)]);
        }
        Ok(vec![])
    }

    /// Reverts the open confirm window: the state of the last confirmed revision becomes the current
    /// state again, as a new revision that the appliance makes by itself, with no author. Every
    /// change in the window is taken back at once, by this one revision. It is stamped `at`, a
    /// reading of the HAL's clock, and its summary says which revisions it reverted, and `why`.
    /// It leaves the revert notice ([`Engine::revert_notice`]). Gives what clients must hear: the
    /// revert, its notice, the window gone, and every item it changed. The caller hands the HAL what
    /// follows.
    fn revert(&self, at: jiff::Timestamp, why: Unconfirmed) -> Result<Vec<Changed>, Error> {
        // A restore's window goes back to what the core had before the restore, files and all. Its
        // notice is kept first, beside the store, so it is still there once the core starts again.
        if self.restoring().window {
            let notice = self.note_revert(self.window_summary()?, at);
            self.revert_restore("since nobody confirmed it in time");
            return Ok(vec![notice]);
        }
        let (before, after, revision, what) = {
            let mut store = self.store();
            let Some(window) = confirm_window_in(&**store, None)? else { return Ok(vec![]) };
            let what = summaries(&window);
            let reverts_to = window.status.reverts_to;
            let after = store
                .revision_state(reverts_to)?
                .ok_or_else(|| StoreError::new(format!("revision {} to revert to is gone", reverts_to.0)))?;
            let last = window.status.revisions.last().map_or(window.id, |revision| revision.id);
            let summary = revert_summary(window.id, last, why);
            let made = RevisionStatus { made_at: at, made_by: None, summary, same_as_now: true };
            (store.state()?, after.clone(), store.save_revision(&after, &made, WindowAfter::Closed)?, what)
        };
        let notice = self.note_revert(what, at);
        let mut changed = vec![Changed::Revision(revision), notice, Changed::ConfirmWindow(None)];
        changed.extend(self.state_changed(&before, &after)?);
        Ok(changed)
    }

    /// The confirm window, while one is open.
    pub fn confirm_window(&self) -> Result<Option<ConfirmWindow>, Error> {
        confirm_window_in(&**self.store(), self.now().as_ref())
    }

    /// The revert notice: the latest confirm window that reverted because nobody confirmed it in
    /// time, until someone dismisses it ([`Engine::dismiss_revert_notice`]). It survives a restart
    /// of the core, and a whole-store restore going back, since it is kept beside the store
    /// ([`crate::revert_notice`]).
    pub fn revert_notice(&self) -> Option<RevertNotice> {
        self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Dismisses the revert notice, for every client: they hear it gone. Nothing to dismiss, nothing
    /// to do, so two clients that dismiss it at once both succeed.
    pub fn dismiss_revert_notice(&self) -> Result<(), Error> {
        let mut notice = self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if notice.is_none() {
            return Ok(());
        }
        if let Some(files) = self.files.get() {
            revert_notice::remove(files)
                .map_err(|e| StoreError::new(format!("the revert notice couldn't be removed: {e}")))?;
        }
        *notice = None;
        drop(notice);
        self.announce(Changed::RevertNotice(None));
        Ok(())
    }

    /// Keeps the notice of a revert made `at`, by the HAL's clock, of the changes `summary` names, in
    /// place of any before it: beside the store and on the disk before the core goes on, so it
    /// survives a restart that follows at once. Gives what clients must hear. One that can't be
    /// written is logged, and kept in memory still.
    fn note_revert(&self, summary: String, at: jiff::Timestamp) -> Changed {
        let notice = RevertNotice { status: RevertNoticeStatus { summary, reverted_at: at } };
        // Held while the file is written, so a dismiss never comes in between.
        let mut kept = self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(files) = self.files.get()
            && let Err(e) = revert_notice::write(files, &notice)
        {
            tracing::error!("the revert notice couldn't be kept: {e}");
        }
        *kept = Some(notice.clone());
        Changed::RevertNotice(Some(notice))
    }

    /// What the open confirm window holds, as its revert notice says it ([`summaries`]). A
    /// restore's window always holds its revision; should it not, the notice says what it was.
    fn window_summary(&self) -> Result<String, Error> {
        Ok(confirm_window_in(&**self.store(), None)?
            .map_or_else(|| "Restored a configuration".to_owned(), |window| summaries(&window)))
    }

    /// What clients must hear when the whole state changed from `before` to `after` at once, as with
    /// a rollback or a revert: every device, access group, WAN, schedule, switch and access point that
    /// isn't as it was, the Wi-Fi when it isn't, and `setup` when the wizard's steps aren't.
    fn state_changed(&self, before: &state::State, after: &state::State) -> Result<Vec<Changed>, Error> {
        let (seen, infrastructure) = {
            let store = self.store();
            (store.seen_devices()?, store.seen_infrastructure()?)
        };
        let (checks, online) = self.checks_and_online();
        let ports = self.ports().clone();
        let now = self.now();
        let devices_before = derive::devices(before, &seen, &online);
        let mut changed: Vec<Changed> = derive::devices(after, &seen, &online)
            .into_iter()
            .filter(|device| !devices_before.contains(device))
            .map(Changed::Device)
            .collect();
        let wans_before = derive::wans(before, ports.as_ref());
        changed.extend(
            derive::wans(after, ports.as_ref()).into_iter().filter(|wan| !wans_before.contains(wan)).map(Changed::Wan),
        );
        let infrastructure_before = derive::infrastructure(before, &infrastructure, &checks, &online);
        changed.extend(
            derive::infrastructure(after, &infrastructure, &checks, &online)
                .into_iter()
                .filter(|item| !infrastructure_before.contains(item))
                .map(Changed::Infrastructure),
        );
        let wifi = derive::wifi(after, &infrastructure);
        if derive::wifi(before, &infrastructure) != wifi {
            changed.push(Changed::Wifi(wifi));
        }
        // The Wi-Fi brings in the wizard's step for it (or a rollback takes both away).
        if state::steps(before) != state::steps(after) {
            changed.push(Changed::Setup(derive::setup(after, &self.store().wizard_place()?)));
        }
        changed.extend(differences((before, now.as_ref()), (after, now.as_ref())));
        Ok(changed)
    }

    /// The end of every change people make, once it is saved: hands the HAL the areas that changed
    /// (see [`hand_over_saved`]) and tells every live subscriber.
    async fn saved(&self, conn: &mut HalConnection, desired: Desired, changed: Changed) {
        hand_over_saved(conn, desired).await;
        self.announce(changed);
    }

    /// A HAL connected, on a box with these ports, as its handshake named them: from now on it gets
    /// every change. Its clock is read, and it is handed every area right away, so a schedule's block
    /// that runs now takes effect at once, after a restart too. The WAN check starts afresh: the
    /// ports have what this HAL reports, and nothing until it does. So does who is on the network.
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
        conn.hal = Some(hal);
        conn.handed = None;
        // In order and each once, whatever the HAL sent, so that every list of ports the core
        // derives from them (the WAN's, the DHCP area's) reads the same however a HAL wrote them.
        ports.sort_unstable();
        ports.dedup();
        let mut changed = self.change_ports(|known| *known = Some(Ports { all: ports, ..Ports::default() }))?;
        // At first start the LAN subnet is picked here, before the HAL is handed anything.
        self.pick_lan()?;
        changed.extend(self.change_online(Online::clear)?);
        let reading = self.read_clock(&conn).await;
        if let Some(reading) = &reading {
            changed.extend(self.change_clock(reading.clone())?);
        }
        match (conn.connected_since_start, reading.map(|r| r.now.timestamp())) {
            (true, Some(now)) => changed.extend(self.check_window(now)?),
            (true, None) => {}
            (false, Some(now)) if self.restore_unconfirmed_at_start() => {
                // The core starts again on what it had before. Meanwhile the HAL is handed what it
                // has had since the restore anyway. The notice is kept first, beside the store.
                changed.push(self.note_revert(self.window_summary()?, now));
                self.revert_restore("since the appliance restarted before it was confirmed");
            }
            (false, Some(now)) => {
                changed.extend(self.revert(now, Unconfirmed::Restart)?);
                if self.restoring().started_on {
                    changed.extend(self.open_restore_window(now)?);
                }
            }
            (false, None)
                if self.store().window()?.is_some()
                    || self.restoring().started_on
                    || self.restore_unconfirmed_at_start() =>
            {
                self.announce_all(changed);
                conn.hal = None;
                return Err(HalError::Failed(
                    "its clock can't be read, so the change pending at the start can't be reverted yet".into(),
                )
                .into());
            }
            (false, None) => {}
        }
        conn.connected_since_start = true;
        self.announce_all(changed);
        let desired = self.desired()?;
        hand_over(&mut conn, desired).await?;
        Ok(())
    }

    /// The HAL went away. Before Activate, changes are still saved, and handed over when one connects
    /// again; from Activate on, a change waits for it, since its revision needs the HAL's clock. What
    /// it saw is forgotten: the WAN is being checked, and no device is seen on the network, until a
    /// HAL reports again.
    pub async fn disconnected(&self) {
        let mut conn = self.connection.lock().await;
        conn.hal = None;
        conn.handed = None;
        let changed = self.change_ports(|known| *known = None).and_then(|mut changed| {
            changed.extend(self.change_online(Online::clear)?);
            Ok(changed)
        });
        match changed {
            Ok(changed) => self.announce_all(changed),
            Err(e) => tracing::error!("clients didn't hear that the HAL went away: {e}"),
        }
    }

    /// Something the HAL saw. A device's lease is stamped with the HAL's clock as it arrives; what a
    /// port sees upstream carries the HAL's own times; a device coming or going changes only whether
    /// it is online. A reading of the HAL's clock (its alarm went off, or its clock jumped) is the
    /// time from now on: whatever depends on the time is worked out again from it. A drift is only
    /// logged.
    pub async fn observed(&self, mut observation: Observation) -> Result<(), Error> {
        if let Some(drift) = observation.drift.take() {
            log_drift(&drift);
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
        }
        if let Some(lease) = &observation.lease {
            let now = hal.now().await?.now.0;
            let mut store = self.store();
            let seen = store.record_lease(lease, now)?;
            // A switch or an access point that asked for an address is no device: its lease is where it
            // is now, which its check reads.
            if store.seen_device(&seen.id)?.is_some() {
                changed.push(Changed::Device(derive::device(&store.state()?, &seen, &self.online())));
            } else if let Some(item) = store
                .seen_infrastructure()?
                .into_iter()
                .find(|item| seen.hardware_addresses.contains(&item.hardware_address))
            {
                let (checks, online) = self.checks_and_online();
                changed.push(Changed::Infrastructure(derive::infrastructure_item(
                    &store.state()?,
                    &item,
                    &checks,
                    &online,
                )));
            }
        }
        if let Some(presence) = observation.presence {
            // Lowercase, as the store keeps hardware addresses, whatever case a HAL wrote.
            let address = presence.hardware_address.to_ascii_lowercase();
            changed.extend(self.change_online(|online| {
                if presence.online {
                    online.insert(address);
                } else {
                    online.remove(&address);
                }
            })?);
        }
        if let Some(heard) = observation.heard {
            // The HAL has listened at least since the core first heard from it: how long ago the box
            // booted then, by a fresh reading, is kept for as long as this HAL is connected.
            let kept = self.ports().as_ref().and_then(|p| p.hearing.as_ref()).map(|h| h.since);
            let since = match kept {
                Some(since) => since,
                None => hal.now().await?.since_boot(),
            };
            changed.extend(self.change_ports(|known| {
                known.get_or_insert_with(Ports::default).hearing = Some(Hearing::new(since, heard.addresses));
            })?);
        }
        let mut settled = Ok(());
        if let Some(upstream) = observation.upstream {
            changed.extend(self.change_ports(|known| {
                let known = known.get_or_insert_with(Ports::default);
                match upstream.lease {
                    Some(lease) => known.leases.insert(upstream.port, lease),
                    None => known.leases.remove(&upstream.port),
                };
                match upstream.listened {
                    true => known.listened.insert(upstream.port),
                    false => known.listened.remove(&upstream.port),
                };
            })?);
            // Before Activate, a lease that landed in the LAN subnet moves it.
            settled = self.pick_lan();
        }
        let handed = match settled.and_then(|()| self.desired()) {
            Ok(desired) => hand_over(&mut conn, desired).await.map_err(Error::from),
            Err(e) => Err(e),
        };
        // What was observed is kept whatever the HAL or the store says, so clients hear of it.
        self.announce_all(changed);
        handed
    }

    /// Makes `reading` the time from now on, and gives the announcements for every access group and
    /// schedule that changed with it, such as a group whose block began. As with the ports, the
    /// change is made even when the store can't be read.
    fn change_clock(&self, reading: Reading) -> Result<Vec<Changed>, Error> {
        let state = self.store().state();
        let earlier = self.clock().replace(reading).map(|r| r.now);
        let state = state?;
        Ok(differences((&state, earlier.as_ref()), (&state, self.now().as_ref())))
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

    /// Changes which hardware addresses the HAL sees on the network with `change`, and gives the
    /// announcements for every device, switch and access point that came or went with it. As with the
    /// ports, the change is made even when the store can't be read.
    fn change_online(&self, change: impl FnOnce(&mut Online)) -> Result<Vec<Changed>, Error> {
        let store = self.store();
        let (state, seen, infrastructure) = (store.state(), store.seen_devices(), store.seen_infrastructure());
        let checks = self.checks().clone();
        let mut online = self.online();
        let before = online.clone();
        change(&mut online);
        let (state, seen, infrastructure) = (state?, seen?, infrastructure?);
        let devices = seen
            .iter()
            .filter(|device| device.is_online(&before) != device.is_online(&online))
            .map(|device| Changed::Device(derive::device(&state, device, &online)));
        let items = infrastructure
            .iter()
            .filter(|item| before.contains(&item.hardware_address) != online.contains(&item.hardware_address))
            .map(|item| Changed::Infrastructure(derive::infrastructure_item(&state, item, &checks, &online)));
        Ok(devices.chain(items).collect())
    }

    /// Runs the LAN subnet pick ([`lan_pick::pick`]) on what the ports see upstream now, and saves
    /// the subnet when it is new: at first start, and before Activate when an upstream lease landed
    /// in it. It is saved as the state, not as a revision: from Activate on it only stays. The HAL
    /// gets it with the networks area, and the scan reads it.
    fn pick_lan(&self) -> Result<(), Error> {
        let mut store = self.store();
        let mut state = store.state()?;
        let leases = self.ports().as_ref().map(|p| p.leases.clone()).unwrap_or_default();
        let lan = lan_pick::pick(state.lan, &leases, state.activated, random::below);
        if state.lan == Some(lan) {
            return Ok(());
        }
        match state.lan {
            Some(before) => {
                tracing::warn!("an upstream lease is in the LAN subnet {before}, so the LAN moves to {lan}")
            }
            None => tracing::info!("the LAN subnet is {lan}"),
        }
        state.lan = Some(lan);
        store.save_state(&state)?;
        Ok(())
    }

    fn desired(&self) -> Result<Desired, Error> {
        let store = self.store();
        let ports = self.ports().clone().unwrap_or_default();
        let deadline = store.window()?.map(|w| w.deadline);
        Ok(derive::desired(
            &store.state()?,
            &store.seen_devices()?,
            &store.seen_infrastructure()?,
            &ports,
            self.now().as_ref(),
            self.since_boot(),
            deadline,
        ))
    }

    /// Asks the HAL's clock for the time, when a HAL is connected, and tells it in the appliance's
    /// time zone. `None`, with a warning, when it can't tell: then the last reading stands, and
    /// whatever asked goes on without a fresh one.
    async fn read_clock(&self, conn: &HalConnection) -> Option<Reading> {
        let hal = conn.hal.clone()?;
        match hal.now().await {
            Ok(reading) => {
                Some(Reading { now: self.in_the_time_zone(reading.now.0), since_boot: reading.since_boot() })
            }
            Err(e) => {
                tracing::warn!("the HAL's clock couldn't be read; the last reading stands: {e}");
                None
            }
        }
    }

    /// `moment`, a reading of the HAL's clock, as the clocks at home tell it: in the time zone in
    /// the store (see [`state::State::time_zone`]). The box runs on UTC; so does a store that can't
    /// be read.
    fn in_the_time_zone(&self, moment: jiff::Timestamp) -> Zoned {
        let zone = match self.store().state() {
            Ok(state) => state.time_zone(),
            Err(e) => {
                tracing::warn!("the store couldn't be read for the time zone; telling the time in UTC: {e}");
                jiff::tz::TimeZone::UTC
            }
        };
        moment.to_zoned(zone)
    }

    /// Tells the last reading of the HAL's clock in `state`'s time zone from now on, as when the
    /// time zone is saved, and gives the reading as it was. Called with the store locked, which is
    /// taken before the clock.
    fn rezone_clock(&self, state: &state::State) -> Option<Zoned> {
        let mut clock = self.clock();
        let rezoned = clock
            .as_ref()
            .map(|r| Reading { now: r.now.timestamp().to_zoned(state.time_zone()), since_boot: r.since_boot });
        std::mem::replace(&mut *clock, rezoned).map(|r| r.now)
    }

    /// The last reading of the HAL's clock, in the appliance's time zone; `None` while nobody can
    /// tell the time.
    fn now(&self) -> Option<Zoned> {
        self.clock().as_ref().map(|r| r.now.clone())
    }

    /// How long ago the box booted, by the last reading of the HAL's clock; `None` while nobody can
    /// tell.
    fn since_boot(&self) -> Option<jiff::SignedDuration> {
        self.clock().as_ref().map(|r| r.since_boot)
    }

    fn clock(&self) -> MutexGuard<'_, Option<Reading>> {
        // Every change to it is one whole assignment, so a poisoned lock is still safe to use.
        self.clock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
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

    fn online(&self) -> MutexGuard<'_, Online> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.online.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn ports(&self) -> MutexGuard<'_, Option<Ports>> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.ports.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn checks(&self) -> MutexGuard<'_, Checks> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.checks.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What a switch or an access point shows besides the state, as it is now: how the latest check
    /// of each went, and who is on the network. Copied one after the other, since the two locks are
    /// never held together.
    fn checks_and_online(&self) -> (Checks, Online) {
        let checks = self.checks().clone();
        (checks, self.online().clone())
    }
}

/// Logs what the HAL found changed behind its back: a warning when it put the area back, an error
/// when it couldn't. The core keeps nothing of it and shows it to nobody. The time is the HAL's,
/// since the core's log has none of its own.
fn log_drift(drift: &Drift) {
    let Drift { area, detail, seen, repaired } = drift;
    if *repaired {
        tracing::warn!("the HAL found drift in {area} at {} and repaired it: {detail}", seen.0);
    } else {
        tracing::error!("the HAL found drift in {area} at {} and couldn't repair it: {detail}", seen.0);
    }
}

/// What the scan kept of one thing it found.
enum Recorded {
    Infrastructure(InfrastructureId),
    Device(DeviceId),
}

/// How far a job has come, in whole percent.
fn percent(progress: &Progress) -> u64 {
    match progress.total {
        0 => 100,
        total => u64::from(progress.done) * 100 / u64::from(total),
    }
}

fn no_job(id: &JobId) -> Refusal {
    Refusal::not_found("no_such_job", format!("There is no job {id}."))
}

/// What a changeset is worked out on (see [`Engine::current`]).
struct Current {
    state: state::State,
    /// The newest revision: the one the current state is. `None` before Activate.
    revision: Option<RevisionId>,
    seen: Vec<SeenDevice>,
    ports: Option<Ports>,
    infrastructure: Vec<SeenInfrastructure>,
    checks: Checks,
}

impl Current {
    /// The device `id` as the appliance has seen it; `None` for no device, or one it hasn't seen.
    fn device(&self, id: Option<&DeviceId>) -> Option<&SeenDevice> {
        self.seen.iter().find(|seen| Some(&seen.id) == id)
    }

    /// What the operations read besides the state, with `now`, the time they are worked out at.
    fn context<'a>(&'a self, now: Option<&'a Zoned>) -> changeset::Context<'a> {
        changeset::Context {
            seen: &self.seen,
            ports: self.ports.as_ref(),
            now,
            infrastructure: &self.infrastructure,
            checks: Some(&self.checks),
        }
    }
}

/// When a change is made, by the HAL's clock, and who makes it: what its revision records.
struct Stamp {
    made_at: jiff::Timestamp,
    made_by: Author,
}

/// Stamps a change that becomes a revision: now, by the HAL's clock, and `by`. Refused when nobody
/// is signed in (`by` is `None`), and while no HAL is connected, since then there is no clock. `what`
/// ends that refusal's message, after "so": "it can't be activated".
async fn stamp_revision(conn: &HalConnection, by: Option<Author>, what: &str) -> Result<Stamp, Error> {
    let made_by = by.ok_or_else(Refusal::not_signed_in)?;
    let hal = conn.hal.clone().ok_or_else(|| no_hal(what))?;
    Ok(Stamp { made_at: hal.now().await?.now.0, made_by })
}

/// How many phases an install's job counts: erasing, copying, finishing, and the stick to remove.
const INSTALL_PHASES: u32 = 4;

/// How a restore went ([`Engine::restore`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Restored {
    /// The router has History: the file's state is a new revision, pending in this confirm window.
    InHistory(ConfirmWindow),
    /// The router has no History yet: the core stops, and starts again on the whole file.
    StartsAgain,
}

/// Why a file that isn't a whole configuration file can't be restored.
const NOT_A_CONFIGURATION: &str =
    "This isn't a Wrenway configuration file, or it is damaged: choose the file you downloaded.";

/// A restored file's state as a revision holds it on an activated router: as it is when the file was
/// saved after Activate, and otherwise as Activate leaves it, with the WAN fixed where it was picked
/// (by the leases on `ports`, should the file have none) and nobody driving setup.
fn activated_as_activate_leaves_it(mut state: state::State, ports: Option<&Ports>) -> state::State {
    if !state.activated {
        state.wan_port = derive::wan_port(&state, ports.map(|ports| &ports.leases));
        state.activated = true;
        state.driving_setup = None;
    }
    state
}

/// A configuration file brought to an install ([`Engine::install`]), to carry in place of what the
/// router has now.
pub struct Brought {
    pub file: Vec<u8>,
    /// The password the file was downloaded with, only when the admin password doesn't open it.
    pub file_password: Option<String>,
    /// To install a file made on another box all the same, once an install said so.
    pub another_box: bool,
}

/// Throws away the snapshot an install carried, on the live box, once the install failed.
fn discard_carried(files: &factory_reset::Files) {
    if let Err(e) = snapshot::discard(files) {
        tracing::error!("the setup written for the install couldn't be removed: {e}");
    }
}

/// Refuses what can't be done while no HAL is connected. `what` ends the message, after "so": "it
/// can't be activated".
fn no_hal(what: &str) -> Refusal {
    Refusal::invalid(
        "no_hal",
        format!("The appliance can't reach its hardware right now, so {what}. Try again in a moment."),
    )
}

/// Hands the HAL each area whose desired state differs from what it was last handed. Networks go
/// first of the areas, since the others are about the networks they name.
///
/// The alarm goes before them all. Should an area fail, the HAL still wakes the core when the alarm
/// goes off, and since nothing counts as handed after a failure, every area is handed again then.
/// (The HAL's reading arrives on the observation stream, which the engine follows one observation
/// at a time under the connection lock, so an alarm that goes off at once is handled after this.)
async fn hand_over(conn: &mut HalConnection, desired: Desired) -> Result<(), HalError> {
    let Some(hal) = conn.hal.clone() else {
        return Ok(());
    };
    let before = conn.handed.take();
    if before.as_ref().map(|b| &b.alarm) != Some(&desired.alarm) {
        hal.apply_alarm(desired.alarm.clone()).await?;
    }
    if before.as_ref().map(|b| &b.networks) != Some(&desired.networks) {
        hal.apply_networks(desired.networks.clone()).await?;
    }
    if before.as_ref().map(|b| &b.reachability) != Some(&desired.reachability) {
        hal.apply_reachability(desired.reachability.clone()).await?;
    }
    if before.as_ref().map(|b| &b.rate_limits) != Some(&desired.rate_limits) {
        hal.apply_rate_limits(desired.rate_limits.clone()).await?;
    }
    if before.as_ref().map(|b| &b.internet_off) != Some(&desired.internet_off) {
        hal.apply_internet_off(desired.internet_off.clone()).await?;
    }
    if before.as_ref().map(|b| &b.dhcp) != Some(&desired.dhcp) {
        hal.apply_dhcp(desired.dhcp.clone()).await?;
    }
    conn.handed = Some(desired);
    Ok(())
}

/// What clients must hear when the state, or the time it is worked out at, changed from `before`
/// to `after`: every access group and schedule that isn't as it was. When a schedule is gone, they
/// hear every schedule as it is now instead, so that they drop it.
fn differences(before: (&state::State, Option<&Zoned>), after: (&state::State, Option<&Zoned>)) -> Vec<Changed> {
    let groups_before = derive::groups(before.0, before.1);
    let mut changed: Vec<Changed> = derive::groups(after.0, after.1)
        .into_iter()
        .filter(|group| !groups_before.contains(group))
        .map(Changed::Group)
        .collect();
    let (schedules_before, schedules) = (derive::schedules(before.0, before.1), derive::schedules(after.0, after.1));
    if schedules_before.iter().any(|old| !schedules.iter().any(|s| s.id == old.id)) {
        changed.push(Changed::Schedules(schedules));
    } else {
        changed.extend(schedules.into_iter().filter(|s| !schedules_before.contains(s)).map(Changed::Schedule));
    }
    changed
}

/// Hands the HAL the areas a saved change made differ. The change is saved, which is what the
/// client asked for, so a HAL that can't take it now only gets a warning: it gets every area again
/// when it reconnects.
async fn hand_over_saved(conn: &mut HalConnection, desired: Desired) {
    if let Err(e) = hand_over(conn, desired).await {
        tracing::warn!("the HAL didn't take the change yet: {e}");
    }
}

/// The confirm window as clients see it, while one is open in `store`: its deadline in the time
/// zone of `now`, the last reading of the HAL's clock (UTC while there is none).
fn confirm_window_in(store: &dyn Store, now: Option<&Zoned>) -> Result<Option<ConfirmWindow>, Error> {
    let Some(window) = store.window()? else { return Ok(None) };
    let revisions = store.revisions_after(window.reverts_to)?;
    Ok(Some(derive::confirm_window(&window, revisions, now)))
}

/// What a confirm window holds, as its revert notice says it: the History summary of each change in
/// it, oldest first, joined with commas, as the confirm window's banner names them.
fn summaries(window: &ConfirmWindow) -> String {
    let summaries: Vec<&str> =
        window.status.revisions.iter().map(|revision| revision.status.summary.as_str()).collect();
    summaries.join(", ")
}

/// Why a confirm window reverted, as the revert's summary tells it.
#[derive(Debug, Clone, Copy)]
enum Unconfirmed {
    /// Its deadline came, by the HAL's clock, and nobody had confirmed it.
    Deadline,
    /// It was still open when the core started, so its client can't have confirmed it.
    Restart,
}

/// The summary of the revert of a window that held the revisions from `first` to `last`, as the
/// owner reads it in the history: "Reverted revision 4: nobody confirmed it", and for several,
/// "Reverted revisions 4 and 5: nobody confirmed them", or "Reverted revisions 4 to 6: …".
fn revert_summary(first: RevisionId, last: RevisionId, why: Unconfirmed) -> String {
    let (what, several) = match last.0.saturating_sub(first.0) {
        0 => (format!("revision {}", first.0), false),
        1 => (format!("revisions {} and {}", first.0, last.0), true),
        _ => (format!("revisions {} to {}", first.0, last.0), true),
    };
    let why = match (why, several) {
        (Unconfirmed::Deadline, false) => "nobody confirmed it",
        (Unconfirmed::Deadline, true) => "nobody confirmed them",
        (Unconfirmed::Restart, false) => "the appliance restarted before it was confirmed",
        (Unconfirmed::Restart, true) => "the appliance restarted before they were confirmed",
    };
    format!("Reverted {what}: {why}")
}

fn no_revision(id: RevisionId) -> Refusal {
    Refusal::not_found("no_such_revision", format!("There is no revision {}.", id.0))
}

/// Refuses a confirm of window `id` (any, with `None`) when it isn't open.
pub(crate) fn not_pending(id: Option<RevisionId>) -> Refusal {
    let message = match id {
        Some(id) => format!("No change is pending in window {}: it was confirmed or reverted.", id.0),
        None => "No change is pending.".into(),
    };
    Refusal::not_found("not_pending", message)
}

fn no_account(id: &AccountId) -> Refusal {
    Refusal::not_found("no_such_account", format!("There is no account {id}."))
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{
        AccessGroup, ClockReading, Dhcp, GroupRateLimit, InternetOff, InternetOffGroup, Lease, Presence, RateLimits,
        Reachability, Time, Upstream, UpstreamLease,
        mock::{Call, MockHal},
    };

    use super::*;
    use crate::{
        refusal::RefusalKind,
        resources::{Access, Difference, PreviewStatus, RevisionId, RevisionStatus, Via, WanLease},
        state::{DeviceSpec, GroupId, Step},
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
            captive: false,
        };
        vec![
            group("home", home, &["home"], true),
            group("visitors", visitors, &[], false),
            group("untrusted", untrusted, &[], false),
        ]
    }

    /// The reachability area before Activate, with nobody driving setup: these addresses in the
    /// setup group, which is captive, reaches the management and nothing else, and is the default
    /// group; nobody routed and nobody black-holed.
    fn in_setup(setup: &[&str]) -> Reachability {
        let mut groups = routed(&[], &[], &[]);
        groups.push(AccessGroup {
            id: "setup".into(),
            devices: setup.iter().map(|d| d.to_string()).collect(),
            reaches: vec![],
            internet: false,
            management: true,
            captive: true,
        });
        Reachability { groups, default_group: "setup".into(), black_hole: vec![], paused: vec![] }
    }

    /// The reachability area from Activate on: these groups (see [`routed`]), these addresses
    /// black-holed, nobody paused, and Untrusted the default group.
    fn activated_area(groups: Vec<AccessGroup>, black_hole: &[&str]) -> Reachability {
        Reachability {
            groups,
            default_group: "untrusted".into(),
            black_hole: black_hole.iter().map(|a| a.to_string()).collect(),
            paused: vec![],
        }
    }

    #[tokio::test]
    async fn a_hal_that_connects_is_handed_every_area() {
        let (engine, first) = connected_engine().await;
        // Before Activate, no port is served until the HAL has listened on it.
        let no_port = Dhcp::default();
        let networks = first.networks().expect("the HAL was handed the networks");
        assert_eq!(
            first.calls(),
            vec![
                Call::Now,
                Call::ApplyAlarm(Alarm::default()),
                Call::ApplyNetworks(networks.clone()),
                Call::ApplyReachability(in_setup(&[])),
                Call::ApplyRateLimits(throttled(&[])),
                Call::ApplyInternetOff(InternetOff::default()),
                Call::ApplyDhcp(no_port.clone()),
            ]
        );
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.disconnected().await;

        let second = MockHal::new();
        engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(
            second.calls(),
            vec![
                Call::Now,
                Call::ApplyAlarm(Alarm::default()),
                Call::ApplyNetworks(networks.clone()),
                Call::ApplyReachability(in_setup(&["02:00:00:00:00:01"])),
                Call::ApplyRateLimits(throttled(&[])),
                Call::ApplyInternetOff(InternetOff::default()),
                Call::ApplyDhcp(no_port),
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
    async fn a_device_is_found_at_its_leased_address_also_written_as_ipv4_mapped_ipv6() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let tablet = Some(engine.devices().unwrap()[0].id.clone());

        assert_eq!(engine.device_at("192.0.2.10".parse().unwrap()).unwrap(), tablet);
        // As an IPv4 caller of a listener on IPv6 shows.
        assert_eq!(engine.device_at("::ffff:192.0.2.10".parse().unwrap()).unwrap(), tablet);
        assert_eq!(engine.device_at("::ffff:192.0.2.11".parse().unwrap()).unwrap(), None);
    }

    #[tokio::test]
    async fn before_activate_a_new_device_is_in_the_setup_group_at_the_hal() {
        let (engine, mock) = connected_engine().await;

        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:01"])));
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

        engine.update_device(&id, &rename("tablet"), None, None).await.unwrap();
        engine.observed(lease("02:00:00:00:00:01", "android-7f3a")).await.unwrap();

        assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
    }

    #[tokio::test]
    async fn a_renamed_device_keeps_its_new_name_and_it_is_announced() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        let renamed = engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();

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

        engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();

        assert_eq!(mock.calls(), vec![]);
    }

    #[tokio::test]
    async fn a_rename_is_saved_while_no_hal_is_connected_and_handed_over_when_one_connects() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        engine.disconnected().await;

        engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
        let later = MockHal::new();
        engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet");
        assert_eq!(later.reachability(), Some(in_setup(&["02:00:00:00:00:01"])));
    }

    #[tokio::test]
    async fn renaming_a_device_that_does_not_exist_is_refused() {
        let (engine, _mock) = connected_engine().await;

        let err = engine.update_device(&DeviceId("7".into()), &rename("Kitchen tablet"), None, None).await.unwrap_err();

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

        let err = engine.update_device(&id, &rename(" "), None, None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!(refusal.kind, RefusalKind::Invalid);
        assert_eq!(engine.device(&id).unwrap().spec.name, "tablet");
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    // ---- a device on the network, or not ----

    fn presence(mac: &str, online: bool) -> Observation {
        Observation::presence(Presence { hardware_address: mac.into(), online })
    }

    fn online(engine: &Engine) -> Vec<bool> {
        engine.devices().unwrap().into_iter().map(|d| d.status.online).collect()
    }

    #[tokio::test]
    async fn a_device_is_offline_until_the_hal_sees_it_and_each_change_is_announced() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        assert_eq!(online(&engine), [false], "a lease alone says nothing about it");
        mock.clear_calls();
        let mut live = engine.subscribe();

        engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
        let Ok(Changed::Device(device)) = live.try_recv() else { panic!("the device was announced") };
        assert!(device.status.online);
        assert_eq!(engine.devices().unwrap(), [device]);

        engine.observed(presence("02:00:00:00:00:01", false)).await.unwrap();
        let Ok(Changed::Device(device)) = live.try_recv() else { panic!("the device was announced") };
        assert!(!device.status.online);
        assert_eq!(online(&engine), [false]);
        assert_eq!(mock.calls(), vec![], "nothing the HAL is handed depends on it");
    }

    #[tokio::test]
    async fn a_report_that_changes_nothing_is_not_announced() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
        let mut live = engine.subscribe();

        engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
        engine.observed(presence("02:00:00:00:00:09", false)).await.unwrap();

        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    /// What the core logs while `f` runs, one line per event, without colours or times:
    /// `WARN wrenway_core::engine: …`. The engine's tests run on one thread, so the log of this
    /// thread is the engine's.
    async fn logged<F: Future>(f: F) -> (F::Output, String) {
        #[derive(Clone, Default)]
        struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .without_time()
            .with_max_level(tracing::Level::TRACE)
            .finish();
        let output = {
            let _guard = tracing::subscriber::set_default(subscriber);
            f.await
        };
        let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        (output, text)
    }

    fn drift(area: &str, repaired: bool) -> Observation {
        Observation::drift(Drift {
            area: area.into(),
            detail: "a rule was added to the inet table by nft (pid 4242)".into(),
            seen: Time("2030-01-01T10:00:00Z".parse().unwrap()),
            repaired,
        })
    }

    #[tokio::test]
    async fn drift_the_hal_repaired_is_logged_as_a_warning_and_nothing_else_happens() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let state = engine.store().state().unwrap();
        mock.clear_calls();
        let mut live = engine.subscribe();

        let (handled, log) = logged(engine.observed(drift("reachability", true))).await;

        handled.unwrap();
        let line = log.lines().find(|l| l.contains("drift")).expect("the drift is logged");
        assert!(line.trim_start().starts_with("WARN"), "{line}");
        assert!(line.contains("reachability"), "{line}");
        assert!(line.contains("a rule was added to the inet table by nft (pid 4242)"), "{line}");
        assert!(line.contains("2030-01-01T10:00:00Z"), "{line}");
        assert_eq!(engine.store().state().unwrap(), state, "nothing is stored");
        assert!(live.try_recv().is_err(), "nothing is announced");
        assert_eq!(mock.calls(), vec![], "the HAL is asked nothing and handed nothing");
    }

    #[tokio::test]
    async fn drift_the_hal_could_not_repair_is_logged_as_an_error() {
        let (engine, mock) = connected_engine().await;
        mock.clear_calls();
        let mut live = engine.subscribe();

        let (handled, log) = logged(engine.observed(drift("standing", false))).await;

        handled.unwrap();
        let line = log.lines().find(|l| l.contains("drift")).expect("the drift is logged");
        assert!(line.trim_start().starts_with("ERROR"), "{line}");
        assert!(line.contains("standing"), "{line}");
        assert!(live.try_recv().is_err(), "nothing is announced");
        assert_eq!(mock.calls(), vec![], "the HAL is asked nothing and handed nothing");
    }

    #[tokio::test]
    async fn a_device_the_hal_sees_before_its_lease_is_online_once_it_appears() {
        let (engine, _mock) = connected_engine().await;

        engine.observed(presence("02:00:00:00:00:0A", true)).await.unwrap();
        engine.observed(lease("02:00:00:00:00:0a", "tablet")).await.unwrap();

        assert_eq!(online(&engine), [true]);
    }

    #[tokio::test]
    async fn when_the_hal_goes_away_every_device_is_offline_until_a_hal_sees_it_again() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
        let mut live = engine.subscribe();

        engine.disconnected().await;
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        let devices: Vec<_> =
            announced.iter().filter_map(|c| if let Changed::Device(d) = c { Some(d) } else { None }).collect();
        assert_eq!(devices.len(), 1, "the device was announced: {announced:?}");
        assert!(!devices[0].status.online, "nobody sees it now");

        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        assert_eq!(online(&engine), [false], "what the last HAL saw is forgotten");
        engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
        assert_eq!(online(&engine), [true]);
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

        let moved = engine.update_device(&id, &move_to(GroupId::visitors()), None, None).await.unwrap();

        assert_eq!(moved.spec.group, GroupId::visitors());
        assert_eq!(moved.spec.name, "tablet");
        assert_eq!(engine.device(&id).unwrap(), moved);
        assert_eq!(live.try_recv().unwrap(), Changed::Device(moved));
    }

    #[tokio::test]
    async fn before_activate_a_device_moved_out_of_untrusted_stays_in_the_setup_group() {
        let (engine, mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        let [tablet, laptop] = [0, 1].map(|i| engine.devices().unwrap()[i].id.clone());
        let handed = mock.calls();

        engine.update_device(&tablet, &move_to(GroupId::home()), None, None).await.unwrap();
        engine.update_device(&laptop, &move_to(GroupId::visitors()), None, None).await.unwrap();

        assert_eq!(mock.calls(), handed, "nothing is routed until Activate, so the HAL is handed nothing new");
        assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:01", "02:00:00:00:00:02"])));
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
            engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
            engine.update_device(&id, &move_to(GroupId::black_hole()), None, None).await.unwrap();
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

        let err = engine.update_device(&id, &move_to(GroupId("garage".into())), None, None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_group"));
        assert_eq!(engine.device(&id).unwrap().spec.group, GroupId::untrusted());
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    // ---- access groups ----

    fn rename_group(name: &str) -> GroupSpecPatch {
        GroupSpecPatch { name: Some(name.into()), ..Default::default() }
    }

    #[tokio::test]
    async fn the_built_in_groups_are_listed_and_each_is_read_by_its_id() {
        let (engine, _mock) = connected_engine().await;

        let names: Vec<_> = engine.groups().unwrap().into_iter().map(|g| g.spec.name).collect();

        assert_eq!(names, ["Home", "Visitors", "Untrusted", "Black hole"]);
        assert_eq!(engine.group(&GroupId::untrusted()).unwrap().spec.name, "Untrusted");
        let Err(Error::Refused(refusal)) = engine.group(&GroupId("garage".into())) else { panic!("garage was found") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
        assert_eq!(refusal.message(), "There is no access group garage.");
    }

    #[tokio::test]
    async fn home_renamed_keeps_its_new_name_and_it_is_announced() {
        let (engine, mock) = connected_engine().await;
        mock.clear_calls();
        let mut live = engine.subscribe();

        let renamed = engine.update_group(&GroupId::home(), &rename_group("Family"), None, None).await.unwrap();

        assert_eq!(renamed.spec.name, "Family");
        assert_eq!(engine.group(&GroupId::home()).unwrap(), renamed);
        assert_eq!(live.try_recv().unwrap(), Changed::Group(renamed));
        assert_eq!(mock.calls(), vec![], "a name changes nothing at the HAL");
    }

    #[tokio::test]
    async fn a_fixed_group_keeps_its_name_and_nothing_is_announced() {
        let (engine, _mock) = connected_engine().await;
        let mut live = engine.subscribe();

        let err = engine.update_group(&GroupId::visitors(), &rename_group("Guests"), None, None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "fixed_group"));
        assert_eq!(engine.group(&GroupId::visitors()).unwrap().spec.name, "Visitors");
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    #[tokio::test]
    async fn renaming_a_group_that_does_not_exist_is_refused() {
        let (engine, _mock) = connected_engine().await;

        let err =
            engine.update_group(&GroupId("garage".into()), &rename_group("Garage"), None, None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
    }

    #[tokio::test]
    async fn a_group_name_survives_a_restart_of_the_core() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
            engine.update_group(&GroupId::home(), &rename_group("Family"), None, None).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());

        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
    }

    #[tokio::test]
    async fn a_built_in_group_can_not_be_deleted() {
        let (engine, _mock) = connected_engine().await;
        let mut live = engine.subscribe();

        for id in GroupId::built_in() {
            let name = engine.group(&id).unwrap().spec.name;
            let Err(Error::Refused(refusal)) = engine.delete_group(&id) else { panic!("{id} was deleted") };
            assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "built_in"), "for {id}");
            assert_eq!(refusal.message(), format!("{name} is built in: it can't be deleted."));
        }
        let Err(Error::Refused(refusal)) = engine.delete_group(&GroupId("garage".into())) else {
            panic!("garage was deleted")
        };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_group"));
        assert_eq!(engine.groups().unwrap().len(), 4);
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
            listened: true,
        })
    }

    /// The cable on `port` was pulled.
    fn unplugged(port: u32) -> Observation {
        Observation::upstream(Upstream { port, lease: None, listened: false })
    }

    /// The HAL has listened on `port` long enough, and nothing there hands out addresses.
    fn quiet(port: u32) -> Observation {
        Observation::upstream(Upstream { port, lease: None, listened: true })
    }

    /// The HAL has listened on every port of the box.
    async fn listened_on_every_port(engine: &Engine) {
        for port in BOX {
            engine.observed(quiet(*port)).await.unwrap();
        }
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
        mock.clear_calls();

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

        let wan = engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();

        assert_eq!(wan_port(&mock), Some(4));
        assert_eq!(wan.spec.port, Some(4));
        assert_eq!((&wan.status.lease, wan.status.internet), (&None, false), "port 4 has no lease");
        assert_eq!(engine.wans().unwrap()[0], wan);
        assert_eq!(live.try_recv().unwrap(), Changed::Wan(wan));
    }

    #[tokio::test]
    async fn a_hand_choice_is_not_overridden_by_a_later_lease_on_another_port() {
        let (engine, mock) = connected_engine().await;
        engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();

        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        assert_eq!(wan_port(&mock), Some(4));
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(4));
    }

    #[tokio::test]
    async fn choosing_the_port_the_appliance_picked_keeps_it_when_another_port_reaches_the_internet() {
        let (engine, mock) = connected_engine().await;
        engine.observed(upstream(1, 0, None, false)).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(1), None).await.unwrap();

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
            engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();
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

        let err = engine.update_wan(&WanId::first(), &by_hand(9), None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_port"));
        assert_eq!(engine.wans().unwrap()[0].spec.port, None);
        assert_eq!(mock.calls(), vec![]);
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    #[tokio::test]
    async fn while_no_hal_is_connected_the_wan_is_not_set_by_hand() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

        let err = engine.update_wan(&WanId::first(), &by_hand(2), None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "ports_unknown"));
    }

    #[tokio::test]
    async fn setting_a_wan_that_does_not_exist_is_refused() {
        let (engine, _mock) = connected_engine().await;

        let err = engine.update_wan(&WanId("2".into()), &by_hand(2), None).await.unwrap_err();

        let Error::Refused(refusal) = err else { panic!("{err:?}") };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_such_wan"));
    }

    // ---- DHCP, and other routers on the ports ----

    fn dhcp_ports(mock: &MockHal) -> Vec<u32> {
        mock.dhcp().expect("the HAL was handed DHCP").ports
    }

    #[tokio::test]
    async fn with_nothing_upstream_the_dhcp_server_serves_every_port_of_the_box_once_the_hal_has_listened_there() {
        let (engine, mock) = connected_engine().await;
        assert_eq!(dhcp_ports(&mock), Vec::<u32>::new(), "nothing listened on yet");

        engine.observed(quiet(3)).await.unwrap();
        assert_eq!(dhcp_ports(&mock), vec![3]);
        listened_on_every_port(&engine).await;

        assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
        assert_eq!(engine.wans().unwrap()[0].status.ports, vec![1, 2, 3, 4]);
    }

    #[tokio::test]
    async fn another_router_on_a_port_that_is_not_the_wan_is_named_and_that_port_gets_no_dhcp() {
        let (engine, mock) = connected_engine().await;
        listened_on_every_port(&engine).await;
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

        // The old router is taken away, and a device plugged in in its place.
        engine.observed(quiet(3)).await.unwrap();
        assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
        assert_eq!(engine.wans().unwrap()[0].status.other_routers, Vec::<u32>::new());
    }

    #[tokio::test]
    async fn a_wan_set_by_hand_gets_no_dhcp_even_with_no_lease_and_the_modem_elsewhere_is_another_router() {
        let (engine, mock) = connected_engine().await;
        listened_on_every_port(&engine).await;
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        engine.update_wan(&WanId::first(), &by_hand(4), None).await.unwrap();

        assert_eq!(dhcp_ports(&mock), vec![1, 3]);
        assert_eq!(engine.wans().unwrap()[0].status.other_routers, vec![2]);
    }

    #[tokio::test]
    async fn before_activate_a_port_whose_link_went_down_is_served_again_once_the_hal_has_listened_there_again() {
        let (engine, mock) = connected_engine().await;
        listened_on_every_port(&engine).await;

        engine.observed(unplugged(2)).await.unwrap();
        assert_eq!(dhcp_ports(&mock), vec![1, 3, 4]);
        engine.observed(quiet(2)).await.unwrap();
        assert_eq!(dhcp_ports(&mock), vec![1, 2, 3, 4]);
    }

    // ---- Activate ----

    const PASSWORD: &str = "otter-maple-canyon-ember-417";

    fn root_on_the_web() -> Option<Author> {
        Some(Author { account: AccountId::root(), via: Via::Web })
    }

    async fn engine_with_password() -> (Arc<Engine>, Arc<MockHal>) {
        let (engine, mock) = connected_engine().await;
        engine.save_password(PASSWORD, None, None).await.unwrap();
        (engine, mock)
    }

    fn refusal(result: Result<Revision, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_device_that_saves_the_password_is_announced_in_home_with_setup_and_another_device_is_not() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        let tablet = DeviceId("1".into());
        let mut live = engine.subscribe();

        engine.save_password(PASSWORD, None, Some(&tablet)).await.unwrap();

        let Ok(Changed::Device(device)) = live.try_recv() else { panic!("the tablet is announced") };
        assert_eq!((device.id, device.spec.group), (tablet.clone(), GroupId::home()));
        let Ok(Changed::Setup(setup)) = live.try_recv() else { panic!("then setup") };
        assert_eq!((setup.status.password_saved, setup.status.driven_by), (true, Some(tablet)));
        assert!(live.try_recv().is_err(), "and nothing else");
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
                made_by: Some(Author { account: AccountId::root(), via: Via::Web }),
                summary: "Activated".into(),
                same_as_now: true,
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
        engine.update_device(&ids[0], &move_to(GroupId::home()), None, None).await.unwrap();
        engine.update_device(&ids[1], &move_to(GroupId::visitors()), None, None).await.unwrap();
        engine.update_device(&ids[2], &move_to(GroupId::home()), None, None).await.unwrap();
        engine.update_device(&ids[2], &move_to(GroupId::untrusted()), None, None).await.unwrap();
        engine.update_device(&ids[3], &move_to(GroupId::black_hole()), None, None).await.unwrap();
        assert_eq!(mock.reachability(), Some(in_setup(&macs)), "before Activate");

        engine.activate(root_on_the_web()).await.unwrap();

        assert_eq!(
            mock.reachability(),
            Some(activated_area(routed(&[macs[0]], &[macs[1]], &[macs[2], macs[4]]), &[macs[3]]))
        );
    }

    #[tokio::test]
    async fn from_activate_on_every_port_but_the_wan_is_served_whether_the_hal_has_listened_there_or_not() {
        let (engine, mock) = engine_with_password().await;
        engine.observed(upstream(1, 0, Some(0), true)).await.unwrap();
        assert_eq!(dhcp_ports(&mock), Vec::<u32>::new(), "before Activate");

        engine.activate(root_on_the_web()).await.unwrap();

        assert_eq!(dhcp_ports(&mock), vec![2, 3, 4]);
    }

    #[tokio::test]
    async fn after_activate_a_device_moved_to_another_group_is_routed_there_at_once() {
        let (engine, mock) = engine_with_password().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();

        engine.update_device(&id, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        assert_eq!(mock.reachability(), Some(activated_area(routed(&["02:00:00:00:00:01"], &[], &[]), &[])));

        engine.update_device(&id, &move_to(GroupId::black_hole()), root_on_the_web(), None).await.unwrap();
        assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &["02:00:00:00:00:01"])));
    }

    #[tokio::test]
    async fn after_activate_a_new_device_lands_in_untrusted_and_is_routed_as_untrusted() {
        let (engine, mock) = engine_with_password().await;
        engine.activate(root_on_the_web()).await.unwrap();

        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();

        assert_eq!(engine.devices().unwrap()[0].spec.group, GroupId::untrusted());
        assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &["02:00:00:00:00:01"]), &[])));
    }

    #[tokio::test]
    async fn nothing_saved_before_activate_is_a_revision() {
        let (engine, _mock) = connected_engine().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();

        engine.update_setup(&SetupSpecPatch { step: Some(Step::Password) }).unwrap();
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.update_setup(&SetupSpecPatch { step: Some(Step::Ready) }).unwrap();
        engine.update_device(&id, &rename("Kitchen tablet"), None, None).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(3), None).await.unwrap();
        engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", None).await.unwrap();
        assert_eq!(engine.revisions().unwrap(), vec![]);

        engine.activate(root_on_the_web()).await.unwrap();

        let ids: Vec<_> = engine.revisions().unwrap().into_iter().map(|r| r.id).collect();
        assert_eq!(ids, vec![RevisionId(1)], "history starts at Activate");
        assert_eq!(engine.device(&id).unwrap().spec.name, "Kitchen tablet", "what was saved before stays");
        assert_eq!(engine.wans().unwrap()[0].spec.port, Some(3));
    }

    // ---- every change after Activate is a revision ----

    fn summaries(engine: &Engine) -> Vec<String> {
        engine.revisions().unwrap().into_iter().map(|r| r.status.summary).collect()
    }

    /// An activated appliance with one device, `tablet`, in Untrusted, and that device's id.
    async fn activated_with_a_tablet() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
        let (engine, mock) = engine_with_password().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let id = engine.devices().unwrap()[0].id.clone();
        engine.activate(root_on_the_web()).await.unwrap();
        (engine, mock, id)
    }

    #[tokio::test]
    async fn after_activate_each_rename_is_a_revision_by_the_hals_clock_with_who_made_it_and_what_changed() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        mock.set_time("2031-06-07T08:09:10Z".parse().unwrap());

        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();

        let revisions = engine.revisions().unwrap();
        assert_eq!(
            summaries(&engine),
            [
                "Activated",
                "Renamed device \"tablet\" to \"Kitchen tablet\"",
                "Renamed access group \"Home\" to \"Family\""
            ]
        );
        let renamed = &revisions[1];
        assert_eq!(renamed.id, RevisionId(2));
        assert_eq!(renamed.status.made_at, "2031-06-07T08:09:10Z".parse().unwrap());
        assert_eq!(renamed.status.made_by, Some(Author { account: AccountId::root(), via: Via::Web }));
    }

    #[tokio::test]
    async fn after_activate_a_move_the_wan_and_a_new_password_are_revisions_too() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;

        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        let both = DeviceSpecPatch {
            name: Some("Kitchen tablet".into()),
            group: Some(GroupId::visitors()),
            ..Default::default()
        };
        engine.update_device(&tablet, &both, root_on_the_web(), None).await.unwrap();
        engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();
        // The WAN is a risky change: it is confirmed before the next change is made.
        engine.confirm(RevisionId(4), root_on_the_web()).await.unwrap();
        engine.change_password(&AccountId::root(), "harbor-violet-quartz-meadow-208", root_on_the_web()).await.unwrap();

        assert_eq!(
            summaries(&engine),
            [
                "Activated",
                "Moved device \"tablet\" to Home",
                "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Visitors",
                "Set the WAN to port 4",
                "Changed the password of root",
            ]
        );
    }

    /// The revisions announced to `live` so far, by their summaries.
    fn announced_revisions(live: &mut broadcast::Receiver<Changed>) -> Vec<(RevisionId, String)> {
        std::iter::from_fn(|| live.try_recv().ok())
            .filter_map(|changed| match changed {
                Changed::Revision(revision) => Some((revision.id, revision.status.summary)),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn activate_and_each_change_after_it_announce_their_revision_to_live_subscribers() {
        let (engine, _mock) = engine_with_password().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        engine.activate(root_on_the_web()).await.unwrap();
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();

        assert_eq!(
            announced_revisions(&mut live),
            [
                (RevisionId(1), "Activated".into()),
                (RevisionId(2), "Renamed device \"tablet\" to \"Kitchen tablet\"".into()),
                (RevisionId(3), "Renamed access group \"Home\" to \"Family\"".into()),
            ],
            "a change that changes nothing makes no revision to announce"
        );
    }

    #[tokio::test]
    async fn the_latest_revisions_come_newest_first_a_hundred_at_a_time() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;
        for n in 2..=101 {
            engine.update_device(&tablet, &rename(&format!("tablet {n}")), root_on_the_web(), None).await.unwrap();
        }
        let ids = |page: Vec<Revision>| page.into_iter().map(|r| r.id.0).collect::<Vec<_>>();

        let newest = engine.latest_revisions(None).unwrap();
        assert_eq!(ids(newest.clone()), (2..=101).rev().collect::<Vec<_>>());
        assert_eq!(newest[0].status.summary, "Renamed device \"tablet 100\" to \"tablet 101\"");
        assert_eq!(ids(engine.latest_revisions(Some(RevisionId(2))).unwrap()), [1], "the page before");
    }

    #[tokio::test]
    async fn before_activate_a_change_announces_no_revision() {
        let (engine, _mock) = engine_with_password().await;
        engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        let mut live = engine.subscribe();

        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

        assert_eq!(announced_revisions(&mut live), []);
    }

    #[tokio::test]
    async fn after_activate_signing_in_and_what_the_appliance_observes_make_no_revision() {
        let (engine, _mock, _tablet) = activated_with_a_tablet().await;
        let mut live = engine.subscribe();

        engine.sign_in(&AccountId::root(), PASSWORD, None).await.unwrap();
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        engine.observed(presence("02:00:00:00:00:01", true)).await.unwrap();
        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        assert_eq!(summaries(&engine), ["Activated"]);
        assert_eq!(announced_revisions(&mut live), []);
    }

    #[tokio::test]
    async fn after_activate_a_change_that_changes_nothing_makes_no_revision() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;

        engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Home"), root_on_the_web(), None).await.unwrap();

        assert_eq!(summaries(&engine), ["Activated"]);
    }

    #[tokio::test]
    async fn after_activate_a_change_from_nobody_signed_in_is_refused_and_nothing_changes() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;
        let mut live = engine.subscribe();

        let Err(Error::Refused(refusal)) = engine.update_device(&tablet, &rename("Kitchen tablet"), None, None).await
        else {
            panic!("a change from nobody was made")
        };

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
        assert_eq!(summaries(&engine), ["Activated"]);
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    #[tokio::test]
    async fn after_activate_a_change_while_no_hal_is_connected_is_refused_since_nothing_can_stamp_it() {
        let (engine, _mock, _tablet) = activated_with_a_tablet().await;
        engine.disconnected().await;

        let Err(Error::Refused(refusal)) =
            engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await
        else {
            panic!("the change was made")
        };

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_hal"));
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
        assert_eq!(summaries(&engine), ["Activated"]);
    }

    #[tokio::test]
    async fn while_no_hal_is_connected_a_change_is_checked_first_and_one_that_changes_nothing_is_answered() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;
        engine.disconnected().await;

        let unchanged =
            engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
        let Err(Error::Refused(missing)) =
            engine.update_device(&DeviceId("7".into()), &rename("Kitchen tablet"), root_on_the_web(), None).await
        else {
            panic!("device 7 was changed")
        };
        let Err(Error::Refused(empty)) =
            engine.update_group(&GroupId::home(), &rename_group(" "), root_on_the_web(), None).await
        else {
            panic!("the empty name was taken")
        };

        assert_eq!(unchanged.spec.name, "tablet");
        assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_device"));
        assert_eq!((empty.kind, empty.code()), (RefusalKind::Invalid, "invalid_name"));
        assert_eq!(summaries(&engine), ["Activated"]);
    }

    #[tokio::test]
    async fn after_activate_renames_survive_a_restart_of_the_core_as_the_current_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let tablet = {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
            let tablet = engine.devices().unwrap()[0].id.clone();
            engine.activate(root_on_the_web()).await.unwrap();
            engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
            engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
            tablet
        };

        let engine = Engine::new(SqliteStore::open(&path).unwrap());

        assert_eq!(engine.device(&tablet).unwrap().spec.name, "Kitchen tablet");
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
        assert_eq!(engine.revisions().unwrap().len(), 3);
    }

    // ---- pauses ----

    fn pause_group(paused: bool) -> GroupSpecPatch {
        GroupSpecPatch { paused: Some(paused), ..Default::default() }
    }

    fn pause_device(paused: bool) -> DeviceSpecPatch {
        DeviceSpecPatch { paused: Some(paused), ..Default::default() }
    }

    #[tokio::test]
    async fn pausing_a_group_pauses_its_devices_at_the_hal_is_announced_and_is_a_revision_and_so_is_a_resume() {
        let (engine, mock, _tablet) = activated_with_a_tablet().await;
        let before = mock.reachability();
        let mut live = engine.subscribe();

        let paused =
            engine.update_group(&GroupId::untrusted(), &pause_group(true), root_on_the_web(), None).await.unwrap();

        assert_eq!(paused.status.access, Access::Paused);
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::Group(paused)), "the group was announced: {announced:?}");
        assert_eq!(
            mock.reachability(),
            Some(Reachability {
                paused: vec!["02:00:00:00:00:01".into()],
                ..activated_area(routed(&[], &[], &["02:00:00:00:00:01"]), &[])
            })
        );

        let resumed =
            engine.update_group(&GroupId::untrusted(), &pause_group(false), root_on_the_web(), None).await.unwrap();

        assert_eq!(resumed.status.access, Access::Free);
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::Group(resumed)), "the group was announced: {announced:?}");
        assert_eq!(mock.reachability(), before, "the earlier reachability, back");
        assert_eq!(
            summaries(&engine),
            ["Activated", "Paused access group \"Untrusted\"", "Resumed access group \"Untrusted\""]
        );
    }

    #[tokio::test]
    async fn pausing_a_device_pauses_only_that_device_at_the_hal_and_is_a_revision() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();

        let paused = engine.update_device(&tablet, &pause_device(true), root_on_the_web(), None).await.unwrap();

        assert!(paused.spec.paused);
        assert_eq!(paused.spec.group, GroupId::untrusted(), "it stays in its group");
        assert_eq!(
            mock.reachability(),
            Some(Reachability {
                paused: vec!["02:00:00:00:00:01".into()],
                ..activated_area(routed(&[], &[], &["02:00:00:00:00:01", "02:00:00:00:00:02"]), &[])
            })
        );
        assert_eq!(engine.group(&GroupId::untrusted()).unwrap().status.access, Access::Free, "its group is untouched");
        assert_eq!(summaries(&engine), ["Activated", "Paused device \"tablet\""]);
    }

    #[tokio::test]
    async fn pauses_survive_a_restart_of_the_core_and_a_hal_that_connects_is_handed_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let (tablet, before) = {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            let mock = MockHal::new();
            engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
            engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
            let tablet = engine.devices().unwrap()[0].id.clone();
            engine.activate(root_on_the_web()).await.unwrap();
            engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
            engine.update_device(&tablet, &pause_device(true), root_on_the_web(), None).await.unwrap();
            engine.update_group(&GroupId::untrusted(), &pause_group(true), root_on_the_web(), None).await.unwrap();
            (tablet, mock.reachability())
        };

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

        assert!(engine.device(&tablet).unwrap().spec.paused);
        assert_eq!(engine.group(&GroupId::untrusted()).unwrap().status.access, Access::Paused);
        assert_eq!(mock.reachability(), before);
        assert_eq!(before.unwrap().paused, ["02:00:00:00:00:01", "02:00:00:00:00:02"]);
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
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        assert!(engine.setup().unwrap().status.activated, "known before any HAL connects");
        let second = MockHal::new();
        engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

        let areas = |mock: &MockHal| (mock.networks(), mock.reachability(), mock.dhcp());
        assert_eq!(areas(&second), areas(&first));
        assert_eq!(wan_port(&second), Some(1), "the WAN, before any port reports");
        assert_eq!(engine.revisions().unwrap().len(), 1);
    }

    // ---- the LAN subnet ----

    /// The LAN subnet the HAL was last handed, with the networks area.
    fn lan(mock: &MockHal) -> state::LanSubnet {
        let networks = mock.networks().expect("the HAL was handed the networks");
        let address: std::net::Ipv4Addr = networks.lan_address.parse().expect("an IPv4 address");
        let mask = u32::MAX << (32 - u32::from(networks.lan_prefix));
        state::LanSubnet { network: (u32::from(address) & mask).into(), prefix: networks.lan_prefix }
    }

    /// Port `port` got a lease from upstream at host 20 of `lan`, with host 1 as its gateway: the
    /// network upstream is the LAN's own.
    fn upstream_in(port: u32, lan: state::LanSubnet) -> Observation {
        let [a, b, c, _] = lan.network.octets();
        Observation::upstream(Upstream {
            port,
            lease: Some(UpstreamLease {
                address: format!("{a}.{b}.{c}.20"),
                gateway: Some(format!("{a}.{b}.{c}.1")),
                obtained: at(0),
                internet: true,
                reached_internet: Some(at(0)),
            }),
            listened: true,
        })
    }

    #[tokio::test]
    async fn the_first_hal_is_handed_a_random_192_168_x_0_24_with_the_appliance_on_its_first_address() {
        let (engine, mock) = connected_engine().await;

        let lan = lan(&mock);
        let [a, b, c, d] = lan.network.octets();
        assert_eq!(([a, b, d], lan.prefix), ([192, 168, 0], 24));
        assert!(!lan_pick::SKIPPED.contains(&c), "{lan} is a range home routers ship with");
        assert_eq!(mock.networks().unwrap().lan_address, format!("192.168.{c}.1"));
        assert_eq!(engine.store().state().unwrap().lan, Some(lan), "it is in the store");
    }

    #[tokio::test]
    async fn before_activate_an_upstream_lease_in_the_lan_subnet_makes_the_appliance_pick_another_and_hand_it_over() {
        let (engine, mock) = connected_engine().await;
        let first = lan(&mock);

        engine.observed(upstream_in(2, first)).await.unwrap();

        let second = lan(&mock);
        let [a, b, c, _] = first.network.octets();
        assert!(!second.contains(std::net::Ipv4Addr::new(a, b, c, 20)), "{second} has the upstream lease in it");
        assert_eq!(engine.store().state().unwrap().lan, Some(second), "the new subnet is in the store");
        assert_eq!(wan_port(&mock), Some(2), "the lease upstream is the WAN's, as before");
    }

    #[tokio::test]
    async fn an_upstream_lease_elsewhere_leaves_the_lan_subnet_as_it_is() {
        let (engine, mock) = connected_engine().await;
        let first = lan(&mock);

        engine.observed(upstream(2, 0, Some(0), true)).await.unwrap();

        assert_eq!(lan(&mock), first);
    }

    #[tokio::test]
    async fn after_activate_the_lan_subnet_stays_when_an_upstream_lease_lands_in_it() {
        let (engine, mock) = engine_with_password().await;
        engine.activate(root_on_the_web()).await.unwrap();
        let fixed = lan(&mock);

        engine.observed(upstream_in(2, fixed)).await.unwrap();

        assert_eq!(lan(&mock), fixed);
        assert_eq!(engine.store().state().unwrap().lan, Some(fixed));
    }

    #[tokio::test]
    async fn the_lan_subnet_survives_a_restart_of_the_core() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let first = MockHal::new();
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(first.clone(), BOX.to_vec()).await.unwrap();
            // A clash moves it first, so the subnet that survives is the second one picked.
            engine.observed(upstream_in(2, lan(&first))).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let second = MockHal::new();
        engine.connected(second.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(lan(&second), lan(&first));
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

    // ---- schedules ----
    //
    // The mock's clock tells UTC. 2030-01-07 is a Monday.

    fn time(text: &str) -> state::TimeOfDay {
        state::TimeOfDay::try_from(text.to_string()).unwrap()
    }

    /// A schedule on `groups`, every day from `start` to `end`.
    fn every_day(name: &str, groups: &[GroupId], start: &str, end: &str) -> ScheduleSpec {
        use state::Day::*;
        let days = vec![Monday, Tuesday, Wednesday, Thursday, Friday, Saturday, Sunday];
        let block = state::BlockSpec { days, start: time(start), end: time(end) };
        ScheduleSpec { name: name.into(), groups: groups.to_vec(), blocks: vec![block], active: true }
    }

    fn utc(text: &str) -> jiff::Timestamp {
        text.parse().unwrap()
    }

    /// The HAL's clock reaches `at`, and says so: its alarm went off, or it jumped.
    async fn clock_at(engine: &Engine, mock: &MockHal, at: &str) {
        mock.set_time(utc(at));
        engine
            .observed(Observation::clock(ClockReading::new(utc(at), jiff::SignedDuration::from_hours(1))))
            .await
            .unwrap();
    }

    /// An activated appliance whose HAL's clock stands at `at`.
    async fn activated_at(at: &str) -> (Arc<Engine>, Arc<MockHal>) {
        let (engine, mock) = engine_with_password().await;
        engine.activate(root_on_the_web()).await.unwrap();
        clock_at(&engine, &mock, at).await;
        (engine, mock)
    }

    fn off(groups: &[(&str, &str)]) -> Option<InternetOff> {
        let groups =
            groups.iter().map(|(id, until)| InternetOffGroup { id: (*id).into(), until: Some(Time(utc(until))) });
        Some(InternetOff { groups: groups.collect() })
    }

    fn wakes_at(at: &str) -> Option<Alarm> {
        Some(Alarm { wake_at: Some(Time(utc(at))) })
    }

    fn one() -> ScheduleId {
        ScheduleId("1".into())
    }

    /// When a block starts and ends, by UTC.
    fn times(block: &Option<crate::resources::Block>) -> Option<(String, String)> {
        block.as_ref().map(|b| (b.start.0.timestamp().to_string(), b.end.0.timestamp().to_string()))
    }

    fn from_to(start: &str, end: &str) -> Option<(String, String)> {
        Some((start.into(), end.into()))
    }

    #[tokio::test]
    async fn a_new_schedule_is_a_revision_and_the_hal_is_woken_when_its_next_block_starts() {
        let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
        let mut live = engine.subscribe();

        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        let schedule = engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

        assert_eq!(schedule.id, one());
        assert_eq!(schedule.spec, bedtime);
        assert_eq!(times(&schedule.status.running), None);
        assert_eq!(times(&schedule.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
        assert_eq!(engine.schedules().unwrap(), std::slice::from_ref(&schedule));
        assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Bedtime\""]);
        assert_eq!(mock.internet_off(), off(&[]), "nothing runs yet");
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
        let home = engine.group(&GroupId::home()).unwrap();
        assert_eq!(times(&home.status.next_block), times(&schedule.status.next));
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
        assert!(announced.contains(&Changed::Group(home)), "{announced:?}");
    }

    #[tokio::test]
    async fn while_a_block_runs_its_groups_internet_is_off_and_the_management_stays_reachable() {
        let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;

        let both = every_day("Bedtime", &[GroupId::home(), GroupId::visitors()], "21:00", "07:00");
        let schedule = engine.create_schedule(&both, root_on_the_web()).await.unwrap();

        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z"), ("visitors", "2030-01-08T07:00:00Z")]));
        assert_eq!(
            mock.reachability(),
            Some(activated_area(routed(&[], &[], &[]), &[])),
            "reachability, management included, is untouched"
        );
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T07:00:00Z"), "woken when it ends");
        assert_eq!(times(&schedule.status.running), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
        let home = engine.group(&GroupId::home()).unwrap().status;
        assert_eq!(home.access, crate::resources::Access::Limited);
        assert_eq!(times(&home.limited_by), times(&schedule.status.running));
        let untrusted = engine.group(&GroupId::untrusted()).unwrap().status;
        assert_eq!(untrusted.access, crate::resources::Access::Free);
    }

    #[tokio::test]
    async fn when_the_hals_alarm_goes_off_at_the_end_of_a_block_the_internet_is_back_on_and_clients_hear_it() {
        let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();
        let mut live = engine.subscribe();

        clock_at(&engine, &mock, "2030-01-08T07:00:00Z").await;

        assert_eq!(mock.internet_off(), off(&[]));
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"), "the next start");
        assert_eq!(engine.group(&GroupId::home()).unwrap().status.access, crate::resources::Access::Free);
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::Group(engine.group(&GroupId::home()).unwrap())), "{announced:?}");
        assert!(announced.contains(&Changed::Schedule(engine.schedule(&one()).unwrap())), "{announced:?}");
        assert_eq!(summaries(&engine).len(), 2, "a block ending is no revision: nobody changed anything");

        clock_at(&engine, &mock, "2030-01-08T21:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]));
    }

    #[tokio::test]
    async fn the_hal_is_handed_the_next_alarm_after_each_one_goes_off_even_when_it_is_the_same_time() {
        let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();
        mock.clear_calls();

        // A reading that changes nothing (the clock jumped a minute): the HAL may have dropped its
        // alarm, so it gets it again.
        clock_at(&engine, &mock, "2030-01-07T12:01:00Z").await;

        assert_eq!(mock.calls(), vec![Call::ApplyAlarm(Alarm { wake_at: Some(Time(utc("2030-01-07T21:00:00Z"))) })]);
    }

    #[tokio::test]
    async fn a_clock_that_jumps_into_a_block_turns_the_internet_off_and_one_that_jumps_back_out_turns_it_on() {
        let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();

        clock_at(&engine, &mock, "2030-01-10T02:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-10T07:00:00Z")]));
        assert_eq!(mock.alarm(), wakes_at("2030-01-10T07:00:00Z"));

        clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[]));
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
    }

    #[tokio::test]
    async fn a_deactivated_schedule_turns_nothing_off_until_it_is_activated_again() {
        let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();
        let deactivate = ScheduleSpecPatch { active: Some(false), ..Default::default() };
        let activate = ScheduleSpecPatch { active: Some(true), ..Default::default() };

        let off_now = engine.update_schedule(&one(), &deactivate, root_on_the_web()).await.unwrap();
        assert!(!off_now.spec.active);
        assert_eq!((times(&off_now.status.running), times(&off_now.status.next)), (None, None));
        assert_eq!(mock.internet_off(), off(&[]));
        assert_eq!(mock.alarm(), Some(Alarm { wake_at: None }));
        clock_at(&engine, &mock, "2030-01-08T22:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[]), "not the next night either");

        engine.update_schedule(&one(), &activate, root_on_the_web()).await.unwrap();
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]));
        assert_eq!(
            summaries(&engine)[1..],
            ["Created schedule \"Bedtime\"", "Deactivated schedule \"Bedtime\"", "Activated schedule \"Bedtime\""]
        );
    }

    #[tokio::test]
    async fn a_schedule_is_changed_whole_field_by_field_and_a_change_that_changes_nothing_makes_no_revision() {
        let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();

        let earlier = ScheduleSpecPatch {
            blocks: Some(every_day("", &[], "11:00", "13:00").blocks),
            groups: Some(vec![GroupId::untrusted()]),
            ..Default::default()
        };
        let changed = engine.update_schedule(&one(), &earlier, root_on_the_web()).await.unwrap();
        let same = ScheduleSpecPatch { name: Some("Bedtime".into()), ..Default::default() };
        engine.update_schedule(&one(), &same, root_on_the_web()).await.unwrap();

        assert_eq!(changed.spec.groups, vec![GroupId::untrusted()]);
        assert_eq!(times(&changed.status.running), from_to("2030-01-07T11:00:00Z", "2030-01-07T13:00:00Z"));
        assert_eq!(mock.internet_off(), off(&[("untrusted", "2030-01-07T13:00:00Z")]));
        assert_eq!(
            summaries(&engine)[1..],
            [
                "Created schedule \"Bedtime\"",
                "Set schedule \"Bedtime\" to cover Untrusted and set it to 11:00–13:00 every day"
            ]
        );
    }

    #[tokio::test]
    async fn a_schedule_that_can_not_be_made_is_refused_and_nothing_changes() {
        let (engine, mock) = activated_at("2030-01-07T12:00:00Z").await;
        mock.clear_calls();
        let mut live = engine.subscribe();

        let nobody = every_day("Bedtime", &[], "21:00", "07:00");
        let Err(Error::Refused(refusal)) = engine.create_schedule(&nobody, root_on_the_web()).await else {
            panic!("a schedule with no group was made")
        };
        let Err(Error::Refused(missing)) =
            engine.update_schedule(&ScheduleId("7".into()), &ScheduleSpecPatch::default(), root_on_the_web()).await
        else {
            panic!("schedule 7 was changed")
        };

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_groups"));
        assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_schedule"));
        assert_eq!(missing.message(), "There is no schedule 7.");
        assert_eq!(engine.schedules().unwrap(), []);
        assert_eq!(summaries(&engine), ["Activated"]);
        assert_eq!(mock.calls(), vec![], "the HAL was asked nothing");
        assert!(live.try_recv().is_err(), "nothing was announced");
    }

    #[tokio::test]
    async fn after_activate_a_schedule_from_nobody_signed_in_is_refused() {
        let (engine, _mock) = activated_at("2030-01-07T12:00:00Z").await;

        let Err(Error::Refused(refusal)) =
            engine.create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), None).await
        else {
            panic!("a schedule from nobody was made")
        };

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
        assert_eq!(engine.schedules().unwrap(), []);
    }

    #[tokio::test]
    async fn a_deleted_schedule_turns_nothing_off_any_more_and_clients_hear_every_schedule_without_it() {
        let (engine, mock) = activated_at("2030-01-07T22:00:00Z").await;
        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();
        let homework = engine
            .create_schedule(&every_day("Homework", &[GroupId::visitors()], "16:00", "18:00"), root_on_the_web())
            .await
            .unwrap();
        let mut live = engine.subscribe();

        engine.delete_schedule(&one(), root_on_the_web()).await.unwrap();

        assert_eq!(engine.schedules().unwrap(), std::slice::from_ref(&homework));
        assert_eq!(mock.internet_off(), off(&[]));
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T16:00:00Z"));
        assert_eq!(summaries(&engine).last().unwrap(), "Deleted schedule \"Bedtime\"");
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::Schedules(vec![homework])), "{announced:?}");
        let Err(Error::Refused(gone)) = engine.delete_schedule(&one(), root_on_the_web()).await else {
            panic!("deleted twice")
        };
        assert_eq!(gone.code(), "no_such_schedule");
    }

    #[tokio::test]
    async fn schedules_survive_a_restart_and_a_block_that_runs_is_handed_to_the_hal_as_it_connects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            let mock = MockHal::new();
            mock.set_time(utc("2030-01-07T12:00:00Z"));
            engine.connected(mock, BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
            let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
            engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        assert_eq!(engine.schedules().unwrap().len(), 1, "known before any HAL connects");
        let later = MockHal::new();
        later.set_time(utc("2030-01-07T23:30:00Z"));
        engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(later.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));
        assert_eq!(later.alarm(), wakes_at("2030-01-08T07:00:00Z"));
        let running = engine.schedule(&one()).unwrap().status.running;
        assert_eq!(times(&running), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    }

    #[tokio::test]
    async fn blocks_follow_the_time_zone_saved_with_the_admin_password() {
        let (engine, mock) = connected_engine().await;
        mock.set_time(utc("2030-01-07T12:00:00Z"));
        engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
        engine.activate(root_on_the_web()).await.unwrap();

        engine
            .create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), root_on_the_web())
            .await
            .unwrap();

        // 21:00 in New York is 02:00 UTC in winter.
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
        let next = engine.schedule(&one()).unwrap().status.next.unwrap();
        assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
    }

    #[tokio::test]
    async fn until_the_admin_password_is_saved_the_time_is_told_in_utc_and_then_in_the_zone_saved_with_it() {
        let (engine, mock) = connected_engine().await;
        mock.set_time(utc("2030-01-07T12:00:00Z"));
        engine.create_schedule(&every_day("Bedtime", &[GroupId::home()], "21:00", "07:00"), None).await.unwrap();
        let next = engine.schedule(&one()).unwrap().status.next.unwrap();
        assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00+00:00[UTC]");
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:00:00Z"));
        let mut live = engine.subscribe();

        engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();

        let next = engine.schedule(&one()).unwrap().status.next.unwrap();
        assert_eq!(next.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T02:00:00Z"));
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        let schedule = engine.schedule(&one()).unwrap();
        assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
    }

    #[tokio::test]
    async fn the_time_zone_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, Some("America/New_York"), None).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
            let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
            engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let later = MockHal::new();
        later.set_time(utc("2030-01-08T03:00:00Z"));
        engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

        // 22:00 in New York: in the block, which ends at 07:00 there, 12:00 UTC.
        assert_eq!(later.internet_off(), off(&[("home", "2030-01-08T12:00:00Z")]));
        let running = engine.schedule(&one()).unwrap().status.running.unwrap();
        assert_eq!(running.start.0.to_string(), "2030-01-07T21:00:00-05:00[America/New_York]");
    }

    #[tokio::test]
    async fn a_time_zone_the_appliance_does_not_know_is_refused_and_no_password_is_saved() {
        let (engine, _mock) = connected_engine().await;

        let Err(Error::Refused(refusal)) = engine.save_password(PASSWORD, Some("Atlantis/Lost"), None).await else {
            panic!("saved")
        };

        assert_eq!(refusal.code(), "unknown_time_zone");
        assert!(!engine.password_saved().unwrap());
    }

    // ---- overrides: skip, delay, end ----

    /// Makes an override of `kind` on the block of schedule 1 that starts at `block` as scheduled.
    async fn override_one(engine: &Engine, kind: state::OverrideKind, block: &str) -> Result<Schedule, Error> {
        engine.override_block(&one(), kind, utc(block), root_on_the_web()).await
    }

    /// An activated appliance whose HAL's clock stands at `at`, with Bedtime on Home every night from
    /// 21:00 to 07:00.
    async fn bedtime_at(at: &str) -> (Arc<Engine>, Arc<MockHal>) {
        let (engine, mock) = activated_at(at).await;
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
        (engine, mock)
    }

    #[tokio::test]
    async fn skipping_the_next_block_is_a_revision_and_the_internet_stays_on_through_it_until_the_block_after_it() {
        let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;
        let mut live = engine.subscribe();

        let schedule = override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();

        assert_eq!(times(&schedule.status.next), from_to("2030-01-08T21:00:00Z", "2030-01-09T07:00:00Z"));
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"));
        assert_eq!(summaries(&engine).last().unwrap(), "Skipped schedule \"Bedtime\" on Mon 7 Jan at 21:00");
        let home = engine.group(&GroupId::home()).unwrap();
        assert_eq!(times(&home.status.next_block), times(&schedule.status.next));
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::Schedule(schedule)), "{announced:?}");
        assert!(announced.contains(&Changed::Group(home)), "{announced:?}");

        clock_at(&engine, &mock, "2030-01-07T22:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[]), "on through the skipped block");
        clock_at(&engine, &mock, "2030-01-08T21:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-09T07:00:00Z")]), "the block after it runs");
    }

    #[tokio::test]
    async fn ending_the_running_block_turns_the_internet_back_on_at_once() {
        let (engine, mock) = bedtime_at("2030-01-07T22:10:00Z").await;
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));

        let schedule = override_one(&engine, state::OverrideKind::End, "2030-01-07T21:00:00Z").await.unwrap();

        assert_eq!(mock.internet_off(), off(&[]));
        assert_eq!(mock.alarm(), wakes_at("2030-01-08T21:00:00Z"));
        assert_eq!(times(&schedule.status.running), None);
        assert_eq!(engine.group(&GroupId::home()).unwrap().status.access, crate::resources::Access::Free);
        assert_eq!(summaries(&engine).last().unwrap(), "Ended schedule \"Bedtime\" early, on Mon 7 Jan at 22:10");
    }

    #[tokio::test]
    async fn a_delayed_block_turns_the_internet_off_30_minutes_later_when_the_hals_alarm_goes_off() {
        let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;

        let schedule = override_one(&engine, state::OverrideKind::Delay, "2030-01-07T21:00:00Z").await.unwrap();

        assert_eq!(times(&schedule.status.next), from_to("2030-01-07T21:30:00Z", "2030-01-08T07:00:00Z"));
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T21:30:00Z"));
        clock_at(&engine, &mock, "2030-01-07T21:00:00Z").await;
        assert_eq!(mock.internet_off(), off(&[]), "not at 21:00");
        clock_at(&engine, &mock, "2030-01-07T21:30:00Z").await;
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-08T07:00:00Z")]));
    }

    #[tokio::test]
    async fn an_override_that_can_not_be_made_is_refused_and_nothing_changes() {
        let (engine, mock) = bedtime_at("2030-01-07T20:00:00Z").await;
        mock.clear_calls();
        let mut live = engine.subscribe();

        let Err(Error::Refused(refusal)) =
            override_one(&engine, state::OverrideKind::End, "2030-01-07T21:00:00Z").await
        else {
            panic!("a block that hasn't started was ended")
        };
        let Err(Error::Refused(nobody)) =
            engine.override_block(&one(), state::OverrideKind::Skip, utc("2030-01-07T21:00:00Z"), None).await
        else {
            panic!("nobody signed in skipped a block")
        };

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "block_not_running"));
        assert_eq!(nobody.code(), "not_signed_in");
        assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Bedtime\""]);
        assert_eq!(handed(&mock), vec![], "the HAL was handed nothing");
        assert!(live.try_recv().is_err(), "nothing was announced");
        let next = engine.schedule(&one()).unwrap().status.next;
        assert_eq!(times(&next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    }

    #[tokio::test]
    async fn overrides_survive_a_restart_of_the_core() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            let mock = MockHal::new();
            mock.set_time(utc("2030-01-07T20:00:00Z"));
            engine.connected(mock, BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
            let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
            engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();
            override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();
        }

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let later = MockHal::new();
        later.set_time(utc("2030-01-07T22:00:00Z"));
        engine.connected(later.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(later.internet_off(), off(&[]), "still skipped");
        assert_eq!(later.alarm(), wakes_at("2030-01-08T21:00:00Z"));
    }

    #[tokio::test]
    async fn a_schedule_deleted_and_made_again_under_its_id_has_none_of_its_overrides() {
        let (engine, _mock) = bedtime_at("2030-01-07T20:00:00Z").await;
        override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();

        engine.delete_schedule(&one(), root_on_the_web()).await.unwrap();
        let bedtime = every_day("Bedtime", &[GroupId::home()], "21:00", "07:00");
        let again = engine.create_schedule(&bedtime, root_on_the_web()).await.unwrap();

        assert_eq!(again.id, one());
        assert_eq!(times(&again.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    }

    #[tokio::test]
    async fn a_block_moved_to_another_start_and_back_has_none_of_its_overrides() {
        let (engine, _mock) = bedtime_at("2030-01-07T20:00:00Z").await;
        override_one(&engine, state::OverrideKind::Skip, "2030-01-07T21:00:00Z").await.unwrap();
        let starting = |start: &str| ScheduleSpecPatch {
            blocks: Some(every_day("", &[], start, "07:00").blocks),
            ..Default::default()
        };

        engine.update_schedule(&one(), &starting("22:00"), root_on_the_web()).await.unwrap();
        let back = engine.update_schedule(&one(), &starting("21:00"), root_on_the_web()).await.unwrap();

        assert_eq!(times(&back.status.next), from_to("2030-01-07T21:00:00Z", "2030-01-08T07:00:00Z"));
    }

    // ---- promoting a device out of Untrusted ----

    /// The rate limits area as the HAL gets it: Untrusted throttled to a megabit each way, with these
    /// hardware addresses in it.
    fn throttled(untrusted: &[&str]) -> RateLimits {
        RateLimits {
            groups: vec![GroupRateLimit {
                id: "untrusted".into(),
                devices: untrusted.iter().map(|d| d.to_string()).collect(),
                download_kbps: 1000,
                upload_kbps: 1000,
            }],
        }
    }

    /// The areas the HAL was handed since the calls were last cleared, without the clock's readings.
    fn handed(mock: &MockHal) -> Vec<Call> {
        mock.calls().into_iter().filter(|call| *call != Call::Now).collect()
    }

    #[tokio::test]
    async fn a_device_in_untrusted_is_throttled_and_once_promoted_the_hal_routes_it_in_its_new_group_unthrottled() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:01"])));
        mock.clear_calls();

        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

        // Every access group shares the one network so far, so the networks and DHCP areas stay as
        // they are: only who is in which group changes.
        assert_eq!(
            handed(&mock),
            vec![
                Call::ApplyReachability(activated_area(routed(&["02:00:00:00:00:01"], &[], &[]), &[])),
                Call::ApplyRateLimits(throttled(&[])),
            ]
        );
        assert_eq!(summaries(&engine), ["Activated", "Moved device \"tablet\" to Home"]);
    }

    #[tokio::test]
    async fn the_same_move_takes_a_device_between_any_two_groups_and_back_into_untrusteds_throttle() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        let mac = "02:00:00:00:00:01";

        engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), None).await.unwrap();
        assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[mac], &[]));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));

        engine.update_device(&tablet, &move_to(GroupId::black_hole()), root_on_the_web(), None).await.unwrap();
        assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &[mac])));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));

        engine.update_device(&tablet, &move_to(GroupId::untrusted()), root_on_the_web(), None).await.unwrap();
        assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[], &[mac]));
        assert_eq!(mock.rate_limits(), Some(throttled(&[mac])));
    }

    #[tokio::test]
    async fn a_promotion_survives_a_restart_of_the_core_and_the_hal_that_connects_gets_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let tablet = {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
            engine.observed(lease("02:00:00:00:00:01", "tablet")).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
            let tablet = engine.devices().unwrap()[0].id.clone();
            engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
            tablet
        };

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
        assert_eq!(mock.reachability().unwrap().groups, routed(&["02:00:00:00:00:01"], &[], &[]));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));
    }

    // ---- rollback and the confirm window ----
    //
    // The mock's clock stands at 12:00 on 2030-01-07, so a risky change made then is pending until
    // 12:01:30.

    const TABLET: &str = "02:00:00:00:00:01";

    /// An activated appliance with three revisions: 1, Activate, with the tablet in Untrusted; 2, the
    /// tablet moved to Home; 3, Home renamed "Family". The HAL's clock stands at 12:00 on 2030-01-07.
    async fn with_three_revisions() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
        clock_at(&engine, &mock, "2030-01-07T12:00:00Z").await;
        (engine, mock, tablet)
    }

    #[tokio::test]
    async fn rolling_back_hands_the_hal_that_revisions_state_in_every_area_and_is_a_new_revision_pending_for_90_seconds()
     {
        let (engine, mock, tablet) = with_three_revisions().await;
        mock.clear_calls();

        let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

        assert_eq!(
            handed(&mock),
            vec![
                Call::ApplyAlarm(Alarm { wake_at: Some(Time(utc("2030-01-07T12:01:30Z"))) }),
                Call::ApplyReachability(activated_area(routed(&[], &[], &[TABLET]), &[])),
                Call::ApplyRateLimits(throttled(&[TABLET])),
            ]
        );
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
        let rollback = engine.revisions().unwrap().pop().unwrap();
        assert_eq!(
            (rollback.id, rollback.status.made_at, rollback.status.summary.as_str()),
            (RevisionId(4), utc("2030-01-07T12:00:00Z"), "Rolled back to revision 1")
        );
        assert_eq!(rollback.status.made_by, root_on_the_web());
        assert_eq!(window.id, RevisionId(4), "the window is named by the first revision in it");
        assert_eq!(window.status.revisions, vec![rollback]);
        assert_eq!(window.status.reverts_to, RevisionId(3));
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
        assert_eq!(engine.confirm_window().unwrap(), Some(window));
    }

    #[tokio::test]
    async fn a_confirmed_rollback_stays_past_its_deadline_and_rolling_back_from_it_undoes_it() {
        let (engine, mock, tablet) = with_three_revisions().await;
        let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

        engine.confirm(window.id, root_on_the_web()).await.unwrap();

        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(mock.alarm(), Some(Alarm::default()), "nothing to wake the core for");
        clock_at(&engine, &mock, "2030-01-07T12:05:00Z").await;
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted(), "it stays");
        assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 1");

        // Undo the rollback: roll back to the revision before it.
        let undo = engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();
        engine.confirm(undo.id, root_on_the_web()).await.unwrap();

        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
        assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));
        assert_eq!(summaries(&engine)[3..], ["Rolled back to revision 1", "Rolled back to revision 3"]);
    }

    #[tokio::test]
    async fn with_no_confirm_the_rollback_reverts_when_the_hals_clock_reaches_its_deadline_as_a_revision_of_its_own() {
        let (engine, mock, tablet) = with_three_revisions().await;
        let confirmed = (mock.reachability(), mock.rate_limits());
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        let mut live = engine.subscribe();

        clock_at(&engine, &mock, "2030-01-07T12:01:29Z").await;
        assert!(engine.confirm_window().unwrap().is_some(), "a second before, it is still open");

        clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;

        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!((mock.reachability(), mock.rate_limits()), confirmed, "the HAL has revision 3's state again");
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
        let revert = engine.revisions().unwrap().pop().unwrap();
        let by_itself = RevisionStatus {
            made_at: utc("2030-01-07T12:01:30Z"),
            made_by: None,
            summary: "Reverted revision 4: nobody confirmed it".into(),
            same_as_now: true,
        };
        assert_eq!(revert, Revision { id: RevisionId(5), status: by_itself });
        let notice = RevertNotice {
            status: RevertNoticeStatus {
                summary: "Rolled back to revision 1".into(),
                reverted_at: utc("2030-01-07T12:01:30Z"),
            },
        };
        assert_eq!(engine.revert_notice(), Some(notice.clone()), "every client is to see it");
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        for heard in [
            Changed::Revision(revert),
            Changed::RevertNotice(Some(notice)),
            Changed::ConfirmWindow(None),
            Changed::Device(engine.device(&tablet).unwrap()),
            Changed::Group(engine.group(&GroupId::home()).unwrap()),
        ] {
            assert!(announced.contains(&heard), "{heard:?} wasn't announced: {announced:?}");
        }
    }

    #[tokio::test]
    async fn a_clock_that_jumps_forward_past_the_deadline_reverts_at_once_and_one_that_jumps_back_leaves_no_more_than_90_seconds()
     {
        let (engine, mock, _tablet) = with_three_revisions().await;
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

        // An hour back, as NTP may set a clock that ran fast: the window doesn't get an hour longer.
        clock_at(&engine, &mock, "2030-01-07T11:00:00Z").await;

        let window = engine.confirm_window().unwrap().expect("still open");
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T11:01:30Z"));
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T11:01:30Z"));

        // A day forward: past the deadline at once.
        clock_at(&engine, &mock, "2030-01-08T11:00:00Z").await;

        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
    }

    /// The calls of `mock` that handed it the reachability area.
    fn reachability_handed(mock: &MockHal) -> Vec<Reachability> {
        mock.calls()
            .into_iter()
            .filter_map(|call| match call {
                Call::ApplyReachability(area) => Some(area),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_change_pending_when_the_core_stops_is_reverted_when_it_starts_and_the_hal_is_never_handed_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let tablet = {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            let mock = MockHal::new();
            engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.observed(lease(TABLET, "tablet")).await.unwrap();
            let tablet = engine.devices().unwrap()[0].id.clone();
            engine.activate(root_on_the_web()).await.unwrap();
            engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
            mock.set_time(utc("2030-01-07T12:00:00Z"));
            engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
            tablet
        };

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        // Well within the 90 seconds: it is reverted all the same.
        mock.set_time(utc("2030-01-07T12:00:10Z"));
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(
            reachability_handed(&mock),
            [activated_area(routed(&[TABLET], &[], &[]), &[])],
            "only revision 2's state, the confirmed one"
        );
        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
        let revert = engine.revisions().unwrap().pop().unwrap();
        let by_itself = RevisionStatus {
            made_at: utc("2030-01-07T12:00:10Z"),
            made_by: None,
            summary: "Reverted revision 3: the appliance restarted before it was confirmed".into(),
            same_as_now: true,
        };
        assert_eq!(revert, Revision { id: RevisionId(4), status: by_itself });
    }

    #[tokio::test]
    async fn the_revert_notice_stays_across_restarts_until_it_is_dismissed_and_then_every_client_hears_it_gone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let started = || async {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            engine.erases(factory_reset::Files::beside(&path));
            let mock = MockHal::new();
            mock.set_time(utc("2030-01-07T12:00:10Z"));
            engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
            engine
        };
        {
            let engine = started().await;
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.activate(root_on_the_web()).await.unwrap();
            assert_eq!(engine.revert_notice(), None, "nothing reverted yet");
            engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
            engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        }
        // The core started again before anyone confirmed it: reverted, and noted.
        let engine = started().await;
        let reverted = engine.revert_notice().expect("noted");
        assert_eq!(reverted.status.summary, "Rolled back to revision 1");
        assert_eq!(reverted.status.reverted_at, utc("2030-01-07T12:00:10Z"));
        drop(engine);

        let engine = started().await;
        assert_eq!(engine.revert_notice(), Some(reverted), "it stays until it is dismissed");
        let mut live = engine.subscribe();
        engine.dismiss_revert_notice().unwrap();

        assert_eq!(engine.revert_notice(), None);
        assert_eq!(live.try_recv().ok(), Some(Changed::RevertNotice(None)));
        engine.dismiss_revert_notice().unwrap();
        assert!(live.try_recv().is_err(), "dismissed again, nothing changes");
        drop(engine);
        assert_eq!(started().await.revert_notice(), None, "and it doesn't come back");
    }

    #[tokio::test]
    async fn changes_pending_together_when_the_core_stops_are_reverted_together_when_it_starts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.sqlite");
        let tablet = {
            let engine = Engine::new(SqliteStore::open(&path).unwrap());
            let mock = MockHal::new();
            engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
            engine.save_password(PASSWORD, None, None).await.unwrap();
            engine.observed(lease(TABLET, "tablet")).await.unwrap();
            let tablet = engine.devices().unwrap()[0].id.clone();
            engine.activate(root_on_the_web()).await.unwrap();
            engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
            engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
            engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
            engine.update_group(&GroupId::home(), &rename_group("Family"), root_on_the_web(), None).await.unwrap();
            tablet
        };

        let engine = Engine::new(SqliteStore::open(&path).unwrap());
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!(engine.confirm_window().unwrap(), None);
        let device = engine.device(&tablet).unwrap();
        assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home");
        assert_eq!(
            summaries(&engine)[5..],
            ["Reverted revisions 3 to 5: the appliance restarted before they were confirmed"]
        );
        let reverted = summaries(&engine)[2..5].join(", ");
        assert_eq!(engine.revert_notice().unwrap().status.summary, reverted, "the summary of each, oldest first");
    }

    #[tokio::test]
    async fn when_the_hal_reconnects_it_is_handed_the_running_revision_and_the_window_keeps_its_time() {
        let (engine, mock, _tablet) = with_three_revisions().await;
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        let pending = (mock.reachability(), mock.rate_limits());
        engine.disconnected().await;

        let again = MockHal::new();
        again.set_time(utc("2030-01-07T12:00:40Z"));
        engine.connected(again.clone(), BOX.to_vec()).await.unwrap();

        assert_eq!((again.reachability(), again.rate_limits()), pending, "the pending revision is the running one");
        assert_eq!(again.alarm(), wakes_at("2030-01-07T12:01:30Z"));
        assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 1");
        clock_at(&engine, &again, "2030-01-07T12:01:30Z").await;
        assert_eq!(engine.confirm_window().unwrap(), None, "reverted on time");
        assert_eq!(again.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
    }

    #[tokio::test]
    async fn while_no_hal_is_connected_a_confirm_is_refused_and_a_window_that_ran_out_meanwhile_reverts_when_one_connects()
     {
        let (engine, _mock, _tablet) = with_three_revisions().await;
        let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        engine.disconnected().await;

        let Err(Error::Refused(refused)) = engine.confirm(window.id, root_on_the_web()).await else {
            panic!("confirmed with no HAL")
        };

        assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "no_hal"));
        assert!(engine.confirm_window().unwrap().is_some(), "it keeps running");
        let again = MockHal::new();
        again.set_time(utc("2030-01-07T12:05:00Z"));
        engine.connected(again.clone(), BOX.to_vec()).await.unwrap();
        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
        assert_eq!(reachability_handed(&again), [activated_area(routed(&[TABLET], &[], &[]), &[])]);
    }

    #[tokio::test]
    async fn a_confirm_names_the_window_it_confirms_and_one_that_is_not_open_is_refused() {
        let (engine, _mock, _tablet) = with_three_revisions().await;
        let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();

        let Err(Error::Refused(other)) = engine.confirm(RevisionId(3), root_on_the_web()).await else {
            panic!("confirmed a window that isn't open")
        };
        let Err(Error::Refused(nobody)) = engine.confirm(window.id, None).await else { panic!("confirmed by nobody") };
        engine.confirm(window.id, root_on_the_web()).await.unwrap();
        let Err(Error::Refused(again)) = engine.confirm(window.id, root_on_the_web()).await else {
            panic!("confirmed twice")
        };

        assert_eq!((other.kind, other.code()), (RefusalKind::NotFound, "not_pending"));
        assert_eq!((nobody.kind, nobody.code()), (RefusalKind::NotSignedIn, "not_signed_in"));
        assert_eq!(again.message(), "No change is pending in window 4: it was confirmed or reverted.");
    }

    #[tokio::test]
    async fn a_rollback_to_a_revision_there_is_not_or_to_the_state_it_is_in_is_refused_and_nothing_changes() {
        let (engine, _mock, _tablet) = with_three_revisions().await;

        let Err(Error::Refused(missing)) = engine.roll_back(RevisionId(9), root_on_the_web(), None).await else {
            panic!("rolled back to revision 9")
        };
        let Err(Error::Refused(there)) = engine.roll_back(RevisionId(3), root_on_the_web(), None).await else {
            panic!("rolled back to where it is")
        };

        assert_eq!((missing.kind, missing.code()), (RefusalKind::NotFound, "no_such_revision"));
        assert_eq!((there.kind, there.code()), (RefusalKind::Invalid, "already_there"));
        assert_eq!(there.message(), "Nothing would change: the router is already set up as at revision 3.");
        assert_eq!(summaries(&engine).len(), 3);
        assert_eq!(engine.confirm_window().unwrap(), None);
    }

    #[tokio::test]
    async fn a_change_undone_by_hand_leaves_the_appliance_as_at_the_revision_before_it_which_is_listed_so() {
        let (engine, _mock, tablet) = with_three_revisions().await;
        let same = |engine: &Engine| {
            engine
                .latest_revisions(None)
                .unwrap()
                .into_iter()
                .map(|r| (r.id.0, r.status.same_as_now))
                .collect::<Vec<_>>()
        };
        assert_eq!(same(&engine), [(3, true), (2, false), (1, false)]);

        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();
        engine.update_device(&tablet, &rename("tablet"), root_on_the_web(), None).await.unwrap();

        assert_eq!(same(&engine), [(5, true), (4, false), (3, true), (2, false), (1, false)]);
        let Err(Error::Refused(there)) = engine.roll_back(RevisionId(3), root_on_the_web(), None).await else {
            panic!("rolled back to where it is")
        };
        assert_eq!(there.message(), "Nothing would change: the router is already set up as at revision 3.");
    }

    #[tokio::test]
    async fn after_activate_the_wan_set_by_hand_and_a_groups_management_access_go_through_the_window() {
        let (engine, mock, _tablet) = with_three_revisions().await;

        engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();

        assert_eq!(wan_port(&mock), Some(4), "applied at once");
        let window = engine.confirm_window().unwrap().expect("pending");
        assert_eq!(window.status.revisions[0].status.summary, "Set the WAN to port 4");
        clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
        assert_eq!(wan_port(&mock), None, "reverted: activated with no WAN");

        let off = GroupSpecPatch { management: Some(false), ..Default::default() };
        engine.update_group(&GroupId::home(), &off, root_on_the_web(), None).await.unwrap();

        assert!(!mock.reachability().unwrap().groups[0].management, "applied at once");
        let window = engine.confirm_window().unwrap().expect("pending");
        assert_eq!(
            window.status.revisions[0].status.summary,
            "Turned off management access for access group \"Family\""
        );
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:03:00Z"));
        clock_at(&engine, &mock, "2030-01-07T12:03:00Z").await;
        assert!(mock.reachability().unwrap().groups[0].management, "reverted");
        assert!(engine.group(&GroupId::home()).unwrap().spec.management);
    }

    #[tokio::test]
    async fn a_change_made_while_a_change_is_pending_is_applied_at_once_and_joins_the_window_restarting_its_90_seconds()
    {
        let (engine, mock, tablet) = with_three_revisions().await;
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        let mut live = engine.subscribe();
        mock.set_time(utc("2030-01-07T12:01:00Z"));

        // Not risky by itself, and from another client: it joins all the same.
        let other = Some(Author { account: AccountId::root(), via: Via::Cli });
        let renamed = engine.update_device(&tablet, &rename("Kitchen tablet"), other, None).await.unwrap();

        assert_eq!(renamed.spec.name, "Kitchen tablet", "applied at once");
        let window = engine.confirm_window().unwrap().expect("still open");
        let pending: Vec<_> = window.status.revisions.iter().map(|r| (r.id, r.status.summary.as_str())).collect();
        assert_eq!(
            pending,
            [
                (RevisionId(4), "Rolled back to revision 1"),
                (RevisionId(5), "Renamed device \"tablet\" to \"Kitchen tablet\"")
            ]
        );
        assert_eq!(window.id, RevisionId(4), "the same window");
        assert_eq!(window.status.reverts_to, RevisionId(3));
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:30Z"), "90 seconds from the rename");
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:02:30Z"));
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(announced.contains(&Changed::ConfirmWindow(Some(window))), "{announced:?}");

        clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
        assert!(engine.confirm_window().unwrap().is_some(), "the first deadline is no longer the one");
    }

    #[tokio::test]
    async fn a_rollback_made_while_a_change_is_pending_answers_the_window_it_joined_and_its_confirm_keeps_every_change_in_it()
     {
        let (engine, mock, tablet) = with_three_revisions().await;
        engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();
        mock.set_time(utc("2030-01-07T12:00:30Z"));

        let window = engine.roll_back(RevisionId(2), root_on_the_web(), None).await.unwrap();

        let pending: Vec<_> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
        assert_eq!(pending, ["Set the WAN to port 4", "Rolled back to revision 2"]);
        assert_eq!((window.id, window.status.reverts_to), (RevisionId(4), RevisionId(3)));
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:00Z"));

        engine.confirm(window.id, root_on_the_web()).await.unwrap();

        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(mock.alarm(), Some(Alarm::default()), "nothing to wake the core for");
        clock_at(&engine, &mock, "2030-01-07T12:10:00Z").await;
        assert_eq!(summaries(&engine).last().unwrap(), "Rolled back to revision 2", "nothing reverted");
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Home", "the rollback stays");
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
        assert_eq!(wan_port(&mock), None, "revision 2 had no WAN: the rollback set none");
    }

    #[tokio::test]
    async fn a_schedule_made_and_overridden_while_a_change_is_pending_joins_the_window_and_reverts_with_it() {
        let (engine, mock, _tablet) = with_three_revisions().await;
        let before = mock.internet_off();
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        mock.set_time(utc("2030-01-07T12:00:20Z"));
        engine
            .create_schedule(&every_day("Lunch", &[GroupId::home()], "11:00", "13:00"), root_on_the_web())
            .await
            .unwrap();
        assert_eq!(mock.internet_off(), off(&[("home", "2030-01-07T13:00:00Z")]), "applied at once");
        mock.set_time(utc("2030-01-07T12:00:40Z"));

        engine
            .override_block(&one(), state::OverrideKind::End, utc("2030-01-07T11:00:00Z"), root_on_the_web())
            .await
            .unwrap();

        assert_eq!(mock.internet_off(), off(&[]), "applied at once");
        let window = engine.confirm_window().unwrap().expect("still open");
        let pending: Vec<_> = window.status.revisions.iter().map(|r| r.status.summary.as_str()).collect();
        assert_eq!(
            pending,
            [
                "Rolled back to revision 1",
                "Created schedule \"Lunch\"",
                "Ended schedule \"Lunch\" early, on Mon 7 Jan at 12:00"
            ]
        );
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:02:10Z"));
        assert_eq!(mock.alarm(), wakes_at("2030-01-07T12:02:10Z"));

        clock_at(&engine, &mock, "2030-01-07T12:02:10Z").await;

        assert_eq!(engine.schedules().unwrap(), vec![]);
        assert_eq!(mock.internet_off(), before);
        assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 to 6: nobody confirmed them");
    }

    #[tokio::test]
    async fn a_window_that_gathers_more_changes_than_a_page_of_revisions_holds_them_all_under_its_id() {
        let (engine, mock, tablet) = with_three_revisions().await;
        let first = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        for n in 1..=REVISIONS_PER_PAGE {
            engine.update_device(&tablet, &rename(&format!("tablet {n}")), root_on_the_web(), None).await.unwrap();
        }

        let window = engine.confirm_window().unwrap().expect("still open");

        assert_eq!(window.id, first.id);
        assert_eq!(window.status.revisions.len(), REVISIONS_PER_PAGE + 1);
        assert_eq!(window.status.revisions[0].status.summary, "Rolled back to revision 1");
        clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
        assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 to 104: nobody confirmed them");
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    }

    #[tokio::test]
    async fn a_change_that_comes_after_the_deadline_by_the_hals_clock_is_refused_and_the_window_reverts_first() {
        let (engine, mock, tablet) = with_three_revisions().await;
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        // The deadline passes, and the HAL's reading of it hasn't reached the core yet.
        mock.set_time(utc("2030-01-07T12:01:31Z"));

        let Err(Error::Refused(late)) =
            engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await
        else {
            panic!("a change restarted a window that had run out")
        };

        assert_eq!((late.kind, late.code()), (RefusalKind::Conflict, "reverted"));
        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(summaries(&engine)[3..], ["Rolled back to revision 1", "Reverted revision 4: nobody confirmed it"]);
        let device = engine.device(&tablet).unwrap();
        assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
        assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]), "the HAL has revision 3's state");
        assert_eq!(mock.alarm(), Some(Alarm::default()));
    }

    #[tokio::test]
    async fn with_no_confirm_every_change_in_the_window_reverts_together_as_one_revision() {
        let (engine, mock, tablet) = with_three_revisions().await;
        let confirmed = (mock.reachability(), mock.rate_limits());
        engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        mock.set_time(utc("2030-01-07T12:01:00Z"));
        engine.update_device(&tablet, &rename("Kitchen tablet"), root_on_the_web(), None).await.unwrap();

        clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;

        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!((mock.reachability(), mock.rate_limits()), confirmed, "the HAL has revision 3's state again");
        let device = engine.device(&tablet).unwrap();
        assert_eq!((device.spec.name.as_str(), device.spec.group), ("tablet", GroupId::home()));
        assert_eq!(engine.group(&GroupId::home()).unwrap().spec.name, "Family");
        let revert = engine.revisions().unwrap().pop().unwrap();
        let by_itself = RevisionStatus {
            made_at: utc("2030-01-07T12:02:30Z"),
            made_by: None,
            summary: "Reverted revisions 4 and 5: nobody confirmed them".into(),
            same_as_now: true,
        };
        assert_eq!(revert, Revision { id: RevisionId(6), status: by_itself });
    }

    #[tokio::test]
    async fn a_confirm_that_comes_after_the_deadline_by_the_hals_clock_is_refused_and_the_change_reverts() {
        let (engine, mock, tablet) = with_three_revisions().await;
        let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        // The deadline passes, and the HAL's reading of it hasn't reached the core yet.
        mock.set_time(utc("2030-01-07T12:01:31Z"));

        let Err(Error::Refused(late)) = engine.confirm(window.id, root_on_the_web()).await else {
            panic!("confirmed after the deadline")
        };

        assert_eq!((late.kind, late.code()), (RefusalKind::NotFound, "not_pending"));
        assert_eq!(engine.confirm_window().unwrap(), None);
        assert_eq!(summaries(&engine).last().unwrap(), "Reverted revision 4: nobody confirmed it");
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::home());
        assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
    }

    #[tokio::test]
    async fn rolling_back_across_the_wan_and_a_schedule_hands_the_hal_every_area_as_it_was() {
        let (engine, mock, _tablet) = with_three_revisions().await;
        let before = (mock.networks(), mock.dhcp(), mock.internet_off(), mock.reachability(), mock.rate_limits());
        engine.update_wan(&WanId::first(), &by_hand(4), root_on_the_web()).await.unwrap();
        engine.confirm(RevisionId(4), root_on_the_web()).await.unwrap();
        engine
            .create_schedule(&every_day("Lunch", &[GroupId::home()], "11:00", "13:00"), root_on_the_web())
            .await
            .unwrap();
        engine
            .update_device(&engine.devices().unwrap()[0].id, &move_to(GroupId::visitors()), root_on_the_web(), None)
            .await
            .unwrap();
        assert_ne!(
            (mock.networks(), mock.dhcp(), mock.internet_off()),
            (before.0.clone(), before.1.clone(), before.2.clone())
        );

        let window = engine.roll_back(RevisionId(3), root_on_the_web(), None).await.unwrap();
        engine.confirm(window.id, root_on_the_web()).await.unwrap();

        assert_eq!(
            (mock.networks(), mock.dhcp(), mock.internet_off(), mock.reachability(), mock.rate_limits()),
            before
        );
        assert_eq!(engine.schedules().unwrap(), vec![]);
    }

    // ---- changesets: several operations at once, and their preview ----

    /// A changeset of these operations, written as a client writes them, with no preview behind it.
    fn changeset(operations: serde_json::Value) -> ChangesetSpec {
        serde_json::from_value(serde_json::json!({ "operations": operations })).unwrap()
    }

    #[tokio::test]
    async fn a_changeset_applies_every_operation_at_once_as_one_revision_and_the_hal_gets_them_all() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        let mut live = engine.subscribe();

        let applied = engine
            .apply(
                &changeset(serde_json::json!([
                    { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet", "group": "home" } },
                    { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
                    { "op": "create_schedule", "spec": every_day("Lunch", &[GroupId::home()], "11:00", "13:00") },
                ])),
                root_on_the_web(),
                None,
            )
            .await
            .unwrap();

        let summary = "Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; \
                       Paused access group \"Visitors\"; Created schedule \"Lunch\"";
        assert_eq!(summaries(&engine), ["Activated", summary]);
        let revision = engine.revisions().unwrap().pop().unwrap();
        assert_eq!(applied.status.revision, Some(revision.clone()));
        assert_eq!(applied.status.pending, None, "nothing in it is risky");
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "Kitchen tablet");
        assert!(engine.group(&GroupId::visitors()).unwrap().spec.paused);
        assert_eq!(engine.schedule(&one()).unwrap().spec.name, "Lunch");
        assert_eq!(mock.reachability().unwrap().groups, routed(&[TABLET], &[], &[]));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));
        let heard: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        for item in [
            Changed::Revision(revision),
            Changed::Device(engine.device(&tablet).unwrap()),
            Changed::Group(engine.group(&GroupId::visitors()).unwrap()),
            Changed::Schedule(engine.schedule(&one()).unwrap()),
        ] {
            assert!(heard.contains(&item), "{item:?} wasn't announced: {heard:?}");
        }
    }

    #[tokio::test]
    async fn a_changeset_with_one_operation_that_can_not_be_made_makes_none_of_them_and_says_which() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        mock.clear_calls();

        let some_impossible = changeset(serde_json::json!([
            { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
            { "op": "update_group", "id": "home", "spec": { "paused": true } },
            { "op": "update_device", "id": tablet, "spec": { "group": "garage" } },
        ]));

        let refusal = refused(engine.apply(&some_impossible, root_on_the_web(), None).await);

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_such_group"));
        assert_eq!(refusal.message(), "Operation 3: There is no access group garage.");
        assert_eq!(summaries(&engine), ["Activated"]);
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
        assert!(!engine.group(&GroupId::home()).unwrap().spec.paused);
        assert_eq!(handed(&mock), [], "the HAL was handed nothing");
    }

    #[tokio::test]
    async fn a_changeset_that_changes_nothing_makes_no_revision() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;
        let nothing = changeset(serde_json::json!([
            { "op": "update_device", "id": tablet, "spec": { "group": "untrusted", "paused": false } },
            { "op": "update_group", "id": "home", "spec": { "name": "Home" } },
            { "op": "update_wan", "id": "1", "spec": {} },
        ]));

        let applied = engine.apply(&nothing, root_on_the_web(), None).await.unwrap();

        assert_eq!(applied.status, AppliedStatus { revision: None, pending: None });
        assert_eq!(summaries(&engine), ["Activated"]);
        let preview = engine.preview(&nothing, None).await.unwrap();
        assert_eq!(
            preview.status,
            PreviewStatus { summary: None, diff: vec![], warnings: vec![], risky: false, joins: None }
        );
    }

    #[tokio::test]
    async fn a_preview_answers_what_would_change_and_the_revision_it_was_made_against_and_changes_nothing() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        let device = engine.device(&tablet).unwrap();
        let home = engine.group(&GroupId::home()).unwrap();
        mock.clear_calls();
        let mut live = engine.subscribe();
        let wanted = changeset(serde_json::json!([
            { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet", "group": "home" } },
            { "op": "create_schedule", "spec": every_day("Lunch", &[GroupId::home()], "11:00", "13:00") },
        ]));

        let preview = engine.preview(&wanted, None).await.unwrap();

        assert_eq!(preview.spec, ChangesetSpec { base: Some(RevisionId(1)), ..wanted });
        let status = preview.status;
        assert_eq!(
            status.summary.as_deref(),
            Some("Renamed device \"tablet\" to \"Kitchen tablet\" and moved it to Home; Created schedule \"Lunch\"")
        );
        assert_eq!((status.warnings, status.risky), (vec![], false));
        let [
            Difference::Devices { id: device_id, before: device_before, after: device_after },
            Difference::Groups { id: group_id, before: group_before, after: group_after },
            Difference::Schedules { id: schedule_id, before: None, after: Some(schedule) },
        ] = &status.diff[..]
        else {
            panic!("not the diff: {:?}", status.diff)
        };
        assert_eq!((device_id, device_before), (&tablet, &device));
        let renamed = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false };
        assert_eq!(device_after, &Device { spec: renamed, ..device.clone() });
        // Home is no different as people set it, but the schedule covers it now: its next block.
        assert_eq!((group_id, group_before), (&GroupId::home(), &home));
        assert_eq!(times(&group_after.status.next_block), from_to("2030-01-01T11:00:00Z", "2030-01-01T13:00:00Z"));
        assert_eq!((schedule_id, schedule.spec.name.as_str()), (&one(), "Lunch"));
        assert_eq!(engine.device(&tablet).unwrap(), device, "nothing changed");
        assert_eq!(engine.schedules().unwrap(), vec![]);
        assert_eq!(summaries(&engine), ["Activated"]);
        assert_eq!(handed(&mock), [], "the HAL was handed nothing");
        assert!(live.try_recv().is_err(), "nobody heard of anything");
    }

    /// The changeset of these operations as a preview of them now hands it back, ready to apply.
    async fn previewed(engine: &Engine, operations: serde_json::Value) -> ChangesetSpec {
        engine.preview(&changeset(operations), None).await.unwrap().spec
    }

    fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> Refusal {
        match result {
            Err(Error::Refused(refusal)) => refusal,
            other => panic!("not refused: {other:?}"),
        }
    }

    #[tokio::test]
    async fn applying_a_previewed_changeset_is_refused_once_something_it_touches_changed_and_not_for_anything_else() {
        let (engine, _mock, tablet) = activated_with_a_tablet().await;
        let rename = previewed(
            &engine,
            serde_json::json!([{ "op": "update_device", "id": tablet, "spec": { "name": "Kitchen" } }]),
        )
        .await;
        let pause_home =
            previewed(&engine, serde_json::json!([{ "op": "update_group", "id": "home", "spec": { "paused": true } }]))
                .await;

        // Meanwhile another client moves the tablet: the rename touches it, pausing Home doesn't.
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();

        let stale = refused(engine.apply(&rename, root_on_the_web(), None).await);
        assert_eq!((stale.kind, stale.code()), (RefusalKind::Conflict, "changed_since_preview"));
        assert_eq!(
            stale.message(),
            "Device 1 changed since this changeset was previewed at revision 1: preview it again."
        );
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
        let again = refused(engine.preview(&rename, None).await);
        assert_eq!(again.code(), "changed_since_preview", "a preview of it says so too");
        engine.apply(&pause_home, root_on_the_web(), None).await.unwrap();
        assert!(engine.group(&GroupId::home()).unwrap().spec.paused);
        assert_eq!(
            summaries(&engine),
            ["Activated", "Moved device \"tablet\" to Home", "Paused access group \"Home\""]
        );
    }

    #[tokio::test]
    async fn of_two_previewed_changesets_that_create_a_schedule_the_second_is_refused_once_the_first_is_applied() {
        let (engine, _mock, _tablet) = activated_with_a_tablet().await;
        let create = |name| {
            serde_json::json!([
                { "op": "create_schedule", "spec": every_day(name, &[GroupId::home()], "11:00", "13:00") }
            ])
        };
        let lunch = previewed(&engine, create("Lunch")).await;
        let dinner = previewed(&engine, create("Dinner")).await;

        engine.apply(&lunch, root_on_the_web(), None).await.unwrap();
        let second = refused(engine.apply(&dinner, root_on_the_web(), None).await);

        assert_eq!(
            second.message(),
            "The schedules changed since this changeset was previewed at revision 1: preview it again."
        );
        let gone = ChangesetSpec { base: Some(RevisionId(9)), ..lunch };
        assert_eq!(refused(engine.apply(&gone, root_on_the_web(), None).await).code(), "no_such_revision");
        assert_eq!(summaries(&engine), ["Activated", "Created schedule \"Lunch\""]);
    }

    // The device a request comes from is handed in, as the API does from the request's address.

    /// Whether the HAL was last handed Home with management access.
    fn home_manages(mock: &MockHal) -> bool {
        mock.reachability().unwrap().groups.iter().any(|group| group.id == "home" && group.management)
    }

    #[tokio::test]
    async fn a_changeset_that_cuts_the_callers_own_management_access_is_risky_in_its_preview_and_goes_through_the_window()
     {
        let (engine, mock, tablet) = with_three_revisions().await;
        let off = changeset(serde_json::json!([
            { "op": "update_group", "id": "home", "spec": { "management": false } },
        ]));

        let preview = engine.preview(&off, Some(&tablet)).await.unwrap();

        assert!(preview.status.risky);
        let codes: Vec<_> = preview.status.warnings.iter().map(|w| w.code.as_str()).collect();
        assert_eq!(codes, ["cuts_your_management_access", "management_access"]);
        let from_elsewhere = engine.preview(&off, None).await.unwrap();
        let codes: Vec<_> = from_elsewhere.status.warnings.iter().map(|w| w.code.as_str()).collect();
        assert_eq!(codes, ["management_access"], "risky for Home's devices, but not the caller's own");

        let applied = engine.apply(&preview.spec, root_on_the_web(), Some(&tablet)).await.unwrap();

        assert!(!home_manages(&mock), "applied at once");
        let revision = applied.status.revision.unwrap();
        let window = applied.status.pending.expect("pending in the window");
        assert_eq!((window.id, window.status.revisions.clone()), (revision.id, vec![revision]));
        assert_eq!(window.status.deadline.0.timestamp(), utc("2030-01-07T12:01:30Z"));
        assert_eq!(engine.confirm_window().unwrap(), Some(window));
        clock_at(&engine, &mock, "2030-01-07T12:01:30Z").await;
        assert!(engine.group(&GroupId::home()).unwrap().spec.management, "reverted, nobody confirmed it");
        assert!(home_manages(&mock));
    }

    #[tokio::test]
    async fn the_lockout_rules_refuse_a_single_write_a_changeset_and_its_preview_from_the_device_alike() {
        let (engine, _mock, tablet) = with_three_revisions().await;
        let before = summaries(&engine);
        let pause_home_too = changeset(serde_json::json!([
            { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
            { "op": "update_group", "id": "home", "spec": { "paused": true } },
        ]));

        let codes = [
            refused(
                engine.update_device(&tablet, &move_to(GroupId::visitors()), root_on_the_web(), Some(&tablet)).await,
            ),
            refused(engine.update_group(&GroupId::home(), &pause_group(true), root_on_the_web(), Some(&tablet)).await),
            refused(engine.preview(&pause_home_too, Some(&tablet)).await),
            refused(engine.apply(&pause_home_too, root_on_the_web(), Some(&tablet)).await),
        ]
        .map(|refusal| refusal.code());

        assert_eq!(codes, ["cuts_your_own_access"; 4]);
        assert_eq!(summaries(&engine), before, "nothing changed");
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
    }

    #[tokio::test]
    async fn a_changeset_applied_while_a_change_is_pending_joins_the_window_as_one_revision_and_its_preview_says_so() {
        let (engine, mock, tablet) = with_three_revisions().await;
        let window = engine.roll_back(RevisionId(1), root_on_the_web(), None).await.unwrap();
        mock.set_time(utc("2030-01-07T12:01:00Z"));
        let both = changeset(serde_json::json!([
            { "op": "update_device", "id": tablet, "spec": { "name": "Kitchen tablet" } },
            { "op": "update_group", "id": "visitors", "spec": { "paused": true } },
        ]));

        let preview = engine.preview(&both, None).await.unwrap();

        assert!(!preview.status.risky, "not risky by itself");
        assert_eq!(preview.status.joins, Some(window.clone()), "it would join the window open now");

        let applied = engine.apply(&preview.spec, root_on_the_web(), None).await.unwrap();

        let revision = applied.status.revision.expect("one revision");
        assert_eq!(revision.id, RevisionId(5));
        let joined = applied.status.pending.expect("pending in the window it joined");
        assert_eq!(joined.id, window.id);
        assert_eq!(joined.status.revisions[1..], [revision]);
        assert_eq!(joined.status.deadline.0.timestamp(), utc("2030-01-07T12:02:30Z"), "90 seconds from it");
        assert_eq!(engine.confirm_window().unwrap(), Some(joined));
        clock_at(&engine, &mock, "2030-01-07T12:02:30Z").await;
        assert_eq!(summaries(&engine).last().unwrap(), "Reverted revisions 4 and 5: nobody confirmed them");
        assert_eq!(engine.device(&tablet).unwrap().spec.name, "tablet");
        assert!(!engine.group(&GroupId::visitors()).unwrap().spec.paused);
        let nothing_open = engine.preview(&both, None).await.unwrap();
        assert_eq!(nothing_open.status.joins, None);
    }

    // ---- the scan ----

    /// Readings from a table, by address: what answers at each.
    struct Table(std::collections::BTreeMap<std::net::Ipv4Addr, crate::scan::Reading>);

    #[async_trait::async_trait]
    impl crate::scan::Reader for Table {
        async fn read(&self, address: std::net::Ipv4Addr) -> Option<crate::scan::Reading> {
            // Each read takes a moment, as over the network, so a scan is still running when a test
            // looks.
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            self.0.get(&address).cloned()
        }
    }

    /// What answers at `192.0.2.N`: it bridges (`services` 2) or not, with a Wi-Fi radio or
    /// not, named `name`, with the hardware address `02:00:00:00:00:N`.
    fn answering(n: u8, services: i64, wifi: bool, name: &str) -> (std::net::Ipv4Addr, crate::scan::Reading) {
        use crate::scan::{Interface, Reading};
        let mut interfaces = vec![Interface { kind: Some(6), hardware_address: vec![2, 0, 0, 0, 0, n] }];
        if wifi {
            interfaces.push(Interface { kind: Some(71), hardware_address: vec![2, 0, 0, 0, 1, n] });
        }
        let reading = Reading {
            name: Some(name.into()),
            description: Some(format!("Example {name}")),
            services: Some(services),
            interfaces,
        };
        (std::net::Ipv4Addr::new(192, 0, 2, n), reading)
    }

    /// An engine connected to the mock HAL, whose scan reads `192.0.2.16/28` (14 addresses) from
    /// `answers`.
    async fn scanning(answers: Vec<(std::net::Ipv4Addr, crate::scan::Reading)>) -> (Arc<Engine>, Arc<MockHal>) {
        let scanner = Scanner {
            range: Some("192.0.2.16/28".parse().unwrap()),
            reader: Arc::new(Table(answers.into_iter().collect())),
        };
        let engine = Engine::with_scanner(SqliteStore::open_in_memory().unwrap(), scanner);
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        (engine, mock)
    }

    /// A reading that answers at host `n` of whatever network is read.
    struct AtHost(u8, crate::scan::Reading);

    #[async_trait::async_trait]
    impl crate::scan::Reader for AtHost {
        async fn read(&self, address: std::net::Ipv4Addr) -> Option<crate::scan::Reading> {
            (address.octets()[3] == self.0).then(|| self.1.clone())
        }
    }

    #[tokio::test]
    async fn a_scan_with_no_range_of_its_own_reads_the_lan_subnet_and_follows_it_when_it_moves() {
        let (_, switch) = answering(21, 2, false, "hall-switch");
        let scanner = Scanner { range: None, reader: Arc::new(AtHost(21, switch)) };
        let engine = Engine::with_scanner(SqliteStore::open_in_memory().unwrap(), scanner);
        let mock = MockHal::new();
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        let first = lan(&mock);

        let job = engine.scan(root()).await.unwrap();
        assert_eq!(job.status.progress.total, 254, "every host of the /24");
        ended(&engine, &job.id).await;
        let found_at = || engine.infrastructure().unwrap()[0].status.ip_address.clone();
        let [a, b, c, _] = first.network.octets();
        assert_eq!(found_at(), format!("{a}.{b}.{c}.21"));

        engine.observed(upstream_in(2, first)).await.unwrap();
        let job = engine.scan(root()).await.unwrap();
        ended(&engine, &job.id).await;

        let [a, b, c, _] = lan(&mock).network.octets();
        assert_eq!(found_at(), format!("{a}.{b}.{c}.21"), "found again in the new subnet");
    }

    /// Job `id` once it has ended.
    async fn ended(engine: &Engine, id: &JobId) -> Job {
        for _ in 0..500 {
            let job = engine.job(id).unwrap();
            if job.status.state != JobState::Running {
                return job;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("job {id} never ended")
    }

    fn root() -> Option<Author> {
        Some(Author { account: AccountId::root(), via: Via::Web })
    }

    #[tokio::test]
    async fn a_scan_is_a_job_that_finds_the_switches_and_access_points_and_keeps_them() {
        let (engine, mock) =
            scanning(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
        let started_at: jiff::Timestamp = "2031-06-07T08:09:10Z".parse().unwrap();
        mock.set_time(started_at);

        let job = engine.scan(root()).await.unwrap();

        assert_eq!(job.status.kind, JobKind::Scan);
        assert_eq!(job.status.state, JobState::Running);
        assert_eq!(job.status.progress, Progress { done: 0, total: 14 });
        assert_eq!(job.status.started_by, root());
        assert_eq!(job.status.started_at, started_at);
        let done = ended(&engine, &job.id).await;
        assert_eq!(done.status.state, JobState::Done);
        assert_eq!(done.status.progress, Progress { done: 14, total: 14 });
        let found = engine.infrastructure().unwrap();
        let kinds: Vec<_> = found.iter().map(|i| (i.spec.name.as_str(), i.spec.kind)).collect();
        assert_eq!(kinds.len(), 2);
        assert!(kinds.contains(&("hall-switch", state::InfrastructureKind::Switch)));
        assert!(kinds.contains(&("attic-ap", state::InfrastructureKind::AccessPoint)));
        let mut ids: Vec<_> = found.iter().map(|i| i.id.clone()).collect();
        let mut result = done.status.result.unwrap();
        ids.sort();
        result.infrastructure.sort();
        assert_eq!(result, ScanResult { infrastructure: ids, devices: vec![] });
        assert!(found.iter().all(|i| i.status.first_seen == started_at && !i.status.adoptable));
        assert_eq!(engine.devices().unwrap(), vec![], "a switch or an access point is no device");
    }

    #[tokio::test]
    async fn a_device_with_a_fixed_address_that_the_scan_found_lands_in_untrusted_and_in_the_setup_group_at_the_hal() {
        // A printer: layers 4 and 7, no bridge.
        let (engine, mock) = scanning(vec![answering(29, 72, false, "printer")]).await;

        let job = engine.scan(root()).await.unwrap();
        let done = ended(&engine, &job.id).await;

        let devices = engine.devices().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].spec, DeviceSpec { name: "printer".into(), group: GroupId::untrusted(), paused: false });
        assert_eq!(devices[0].status.ip_address.as_deref(), Some("192.0.2.29"));
        assert_eq!(devices[0].status.hardware_addresses, vec!["02:00:00:00:00:1d".to_string()]);
        assert_eq!(done.status.result.unwrap().devices, vec![devices[0].id.clone()]);
        assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:1d"])));
        assert_eq!(engine.infrastructure().unwrap(), vec![]);
    }

    #[tokio::test]
    async fn a_device_that_asked_for_an_address_is_found_by_the_scan_as_it_is() {
        let (engine, _mock) = scanning(vec![answering(29, 72, false, "printer")]).await;
        engine.observed(lease("02:00:00:00:00:1d", "office-printer")).await.unwrap();
        let before = engine.devices().unwrap();

        let job = engine.scan(root()).await.unwrap();
        let done = ended(&engine, &job.id).await;

        assert_eq!(engine.devices().unwrap(), before);
        assert_eq!(done.status.result.unwrap().devices, vec![before[0].id.clone()]);
    }

    #[tokio::test]
    async fn a_scan_started_while_one_runs_is_that_one() {
        let (engine, _mock) = scanning(vec![]).await;

        let first = engine.scan(root()).await.unwrap();
        let second = engine.scan(None).await.unwrap();

        assert_eq!(second.id, first.id);
        let first = ended(&engine, &first.id).await;
        let third = engine.scan(None).await.unwrap();
        assert_ne!(third.id, first.id, "once it has ended, a scan is a new job");
        assert_eq!(engine.jobs().len(), 2);
    }

    #[tokio::test]
    async fn clients_hear_the_job_as_it_starts_goes_on_and_ends_and_each_find_as_it_is_found() {
        let (engine, _mock) = scanning(vec![answering(21, 2, false, "hall-switch")]).await;
        let mut live = engine.subscribe();

        let job = engine.scan(root()).await.unwrap();
        ended(&engine, &job.id).await;

        let mut heard = Vec::new();
        while let Ok(changed) = live.try_recv() {
            heard.push(changed);
        }
        let jobs: Vec<_> =
            heard.iter().filter_map(|c| if let Changed::Job(j) = c { Some(j.clone()) } else { None }).collect();
        assert_eq!(jobs.first().unwrap().status.progress.done, 0);
        assert_eq!(jobs.last().unwrap().status.state, JobState::Done);
        assert!(jobs.len() > 2, "and as it went: {}", jobs.len());
        assert!(heard.iter().any(|c| matches!(c, Changed::Infrastructure(i) if i.spec.name == "hall-switch")));
    }

    #[tokio::test]
    async fn a_scan_is_refused_before_any_hal_has_told_the_time() {
        let engine = Engine::new(SqliteStore::open_in_memory().unwrap());

        let Err(Error::Refused(refusal)) = engine.scan(root()).await else { panic!("refused") };

        assert_eq!(refusal.code(), "no_hal");
    }

    // ---- switches and access points: hand setup, the check, trust and the Black hole ----

    /// An engine whose scan found the switch `hall-switch` at `192.0.2.21` (`02:00:00:00:00:15`),
    /// which answers its check, and the switch itself as clients see it.
    async fn with_a_switch() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
        let (engine, mock) = scanning(vec![answering(21, 2, false, "hall-switch")]).await;
        let job = engine.scan(root()).await.unwrap();
        ended(&engine, &job.id).await;
        let switch = engine.infrastructure().unwrap().pop().unwrap();
        (engine, mock, switch)
    }

    fn infrastructure_patch(
        name: Option<&str>,
        group: Option<GroupId>,
        trusted: Option<bool>,
    ) -> InfrastructureSpecPatch {
        InfrastructureSpecPatch { name: name.map(Into::into), group, trusted }
    }

    #[tokio::test]
    async fn a_switch_the_scan_found_is_in_untrusted_and_in_the_setup_group_at_the_hal_until_activate() {
        let (engine, mock, switch) = with_a_switch().await;

        assert_eq!(switch.spec.group, GroupId::untrusted());
        assert!(!switch.spec.trusted);
        assert_eq!(switch.status.check, crate::resources::Check::Unchecked);
        assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:15"])));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));

        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root()).await.unwrap();

        assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &["02:00:00:00:00:15"]), &[])));
        assert_eq!(mock.rate_limits(), Some(throttled(&["02:00:00:00:00:15"])));
    }

    #[tokio::test]
    async fn a_switch_is_reachable_while_the_hal_sees_its_hardware_address_and_each_change_is_announced() {
        let (engine, mock, switch) = with_a_switch().await;
        assert!(!switch.status.online, "a scan alone says nothing about it now");
        mock.clear_calls();
        let mut live = engine.subscribe();

        engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();
        let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("the switch was announced") };
        assert!(item.status.online);
        assert_eq!(engine.infrastructure().unwrap(), [item]);

        engine.observed(presence("02:00:00:00:00:15", false)).await.unwrap();
        let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("the switch was announced") };
        assert!(!item.status.online);
        assert!(live.try_recv().is_err(), "and nothing else");
        assert_eq!(mock.calls(), vec![], "nothing the HAL is handed depends on it");
    }

    #[tokio::test]
    async fn a_switch_the_hal_saw_before_the_scan_found_it_is_reachable_once_found() {
        let (engine, _mock) = scanning(vec![answering(21, 2, false, "hall-switch")]).await;
        engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();

        let job = engine.scan(root()).await.unwrap();
        ended(&engine, &job.id).await;

        assert!(engine.infrastructure().unwrap()[0].status.online);
    }

    #[tokio::test]
    async fn when_the_hal_goes_away_a_switch_is_unreachable_until_a_hal_sees_it_again() {
        let (engine, _mock, _switch) = with_a_switch().await;
        engine.observed(presence("02:00:00:00:00:15", true)).await.unwrap();
        let mut live = engine.subscribe();

        engine.disconnected().await;
        let announced: Vec<_> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        let items: Vec<_> =
            announced.iter().filter_map(|c| if let Changed::Infrastructure(i) = c { Some(i) } else { None }).collect();
        assert_eq!(items.len(), 1, "the switch was announced: {announced:?}");
        assert!(!items[0].status.online, "nobody sees it now");

        engine.connected(MockHal::new(), BOX.to_vec()).await.unwrap();
        assert!(!engine.infrastructure().unwrap()[0].status.online, "what the last HAL saw is forgotten");
    }

    #[tokio::test]
    async fn trust_is_refused_until_the_check_has_passed_and_then_makes_it_reported() {
        let (engine, _mock, switch) = with_a_switch().await;
        let trust = infrastructure_patch(None, None, Some(true));

        let Err(Error::Refused(refusal)) = engine.update_infrastructure(&switch.id, &trust, None).await else {
            panic!("refused")
        };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "not_checked"));
        assert!(!engine.infrastructure_item(&switch.id).unwrap().spec.trusted);

        let mut live = engine.subscribe();
        let checked = engine.check(&switch.id).await.unwrap();

        assert_eq!(checked.status.check, crate::resources::Check::Passed);
        assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(checked.clone()), "clients hear it");
        let trusted = engine.update_infrastructure(&switch.id, &trust, None).await.unwrap();
        assert!(trusted.spec.trusted);
        assert_eq!(engine.infrastructure_item(&switch.id).unwrap(), trusted);
        assert_eq!(live.try_recv().unwrap(), Changed::Infrastructure(trusted));
    }

    #[tokio::test]
    async fn a_check_fails_when_nothing_answers_at_its_address_or_something_else_does() {
        let (engine, _mock, switch) = with_a_switch().await;
        let at = "2030-01-01T00:00:00Z".parse().unwrap();
        let elsewhere = |mac: &str, ip: [u8; 4]| crate::scan::Found {
            ip_address: ip.into(),
            hardware_address: mac.into(),
            kind: Some(state::InfrastructureKind::AccessPoint),
            name: None,
            model: None,
        };
        // An access point that no longer answers at 192.0.2.30, and one whose address the switch took.
        let gone = engine.store().record_infrastructure(
            &elsewhere("02:00:00:00:00:30", [192, 0, 2, 30]),
            state::InfrastructureKind::AccessPoint,
            at,
        );
        let moved = engine.store().record_infrastructure(
            &elsewhere("02:00:00:00:00:31", [192, 0, 2, 21]),
            state::InfrastructureKind::AccessPoint,
            at,
        );

        for item in [gone.unwrap(), moved.unwrap()] {
            let checked = engine.check(&item.id).await.unwrap();
            assert_eq!(checked.status.check, crate::resources::Check::Failed, "{}", item.hardware_address);
            let trust = infrastructure_patch(None, None, Some(true));
            let refused = engine.update_infrastructure(&item.id, &trust, None).await;
            assert!(matches!(refused, Err(Error::Refused(r)) if r.code() == "not_checked"));
        }
        assert_eq!(engine.check(&switch.id).await.unwrap().status.check, crate::resources::Check::Passed);
        let Err(Error::Refused(refusal)) = engine.check(&InfrastructureId("9".into())).await else { panic!() };
        assert_eq!(refusal.code(), "no_such_infrastructure");
    }

    #[tokio::test]
    async fn a_switch_is_named_in_place_and_sent_to_the_black_hole_which_black_holes_it_at_the_hal_from_activate() {
        let (engine, mock, switch) = with_a_switch().await;

        let named = infrastructure_patch(Some("Hall switch"), None, None);
        assert_eq!(engine.update_infrastructure(&switch.id, &named, None).await.unwrap().spec.name, "Hall switch");
        let holed = infrastructure_patch(None, Some(GroupId::black_hole()), None);
        let holed = engine.update_infrastructure(&switch.id, &holed, None).await.unwrap();

        assert_eq!(holed.spec.group, GroupId::black_hole());
        assert_eq!(
            mock.reachability(),
            Some(in_setup(&["02:00:00:00:00:15"])),
            "nobody is black-holed before Activate"
        );
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root()).await.unwrap();
        assert_eq!(mock.reachability(), Some(activated_area(routed(&[], &[], &[]), &["02:00:00:00:00:15"])));
        assert_eq!(mock.rate_limits(), Some(throttled(&[])));

        let out = infrastructure_patch(None, Some(GroupId::untrusted()), None);
        engine.update_infrastructure(&switch.id, &out, root()).await.unwrap();
        assert_eq!(mock.reachability().unwrap().groups, routed(&[], &[], &["02:00:00:00:00:15"]));
        assert_eq!(engine.infrastructure_item(&switch.id).unwrap().spec.name, "Hall switch");
    }

    #[tokio::test]
    async fn after_activate_a_change_to_a_switch_is_a_revision_and_a_rollback_brings_back_what_it_was() {
        let (engine, _mock, switch) = with_a_switch().await;
        engine.save_password(PASSWORD, None, None).await.unwrap();
        engine.activate(root()).await.unwrap();
        engine.check(&switch.id).await.unwrap();

        let both = infrastructure_patch(Some("Hall switch"), None, Some(true));
        engine.update_infrastructure(&switch.id, &both, root()).await.unwrap();

        assert_eq!(
            summaries(&engine).last().unwrap(),
            "Renamed switch \"hall-switch\" to \"Hall switch\" and trusted it"
        );
        let mut live = engine.subscribe();
        engine.roll_back(RevisionId(1), root(), None).await.unwrap();
        let item = engine.infrastructure_item(&switch.id).unwrap();
        assert_eq!((item.spec.name.as_str(), item.spec.trusted), ("hall-switch", false));
        let mut heard = Vec::new();
        while let Ok(changed) = live.try_recv() {
            heard.push(changed);
        }
        assert!(heard.contains(&Changed::Infrastructure(item)), "clients hear it as it is again");
    }

    #[tokio::test]
    async fn an_access_point_that_asked_for_an_address_is_no_device_once_the_scan_finds_it_as_one() {
        let (engine, mock) = scanning(vec![answering(22, 78, true, "attic-ap")]).await;
        engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
        assert_eq!(engine.devices().unwrap().len(), 1);
        let mut live = engine.subscribe();

        let job = engine.scan(root()).await.unwrap();
        ended(&engine, &job.id).await;

        assert_eq!(engine.devices().unwrap(), vec![]);
        assert_eq!(engine.infrastructure().unwrap().len(), 1);
        let mut heard = Vec::new();
        while let Ok(changed) = live.try_recv() {
            heard.push(changed);
        }
        assert!(heard.contains(&Changed::Devices(vec![])), "clients drop it from the devices");
        // At the HAL it is placed once, as infrastructure: in the setup group, until Activate.
        assert_eq!(mock.reachability(), Some(in_setup(&["02:00:00:00:00:16"])));
        // Its next lease is no device's either: it is where the access point is now.
        let mut live = engine.subscribe();
        engine.observed(lease("02:00:00:00:00:16", "attic-ap")).await.unwrap();
        let Ok(Changed::Infrastructure(item)) = live.try_recv() else { panic!("clients hear the access point") };
        assert_eq!(item.status.ip_address, "192.0.2.10");
        assert_eq!(engine.devices().unwrap(), vec![]);
    }

    // ---- the household's Wi-Fi ----

    /// An engine whose scan found the switch `hall-switch` (`02:00:00:00:00:15`) and the access point
    /// `attic-ap` (`02:00:00:00:00:16`), both checked and neither trusted, with the admin password
    /// saved, and the access point as clients see it.
    async fn with_an_access_point() -> (Arc<Engine>, Arc<MockHal>, Infrastructure) {
        let (engine, mock) =
            scanning(vec![answering(21, 2, false, "hall-switch"), answering(22, 78, true, "attic-ap")]).await;
        let job = engine.scan(root()).await.unwrap();
        ended(&engine, &job.id).await;
        engine.save_password(PASSWORD, None, None).await.unwrap();
        for item in engine.infrastructure().unwrap() {
            engine.check(&item.id).await.unwrap();
        }
        let access_point = engine.infrastructure().unwrap().into_iter().find(|i| i.spec.name == "attic-ap").unwrap();
        (engine, mock, access_point)
    }

    fn wifi_patch(name: Option<&str>, password: Option<&str>) -> WifiSpecPatch {
        WifiSpecPatch { name: name.map(Into::into), password: password.map(Into::into) }
    }

    #[tokio::test]
    async fn with_no_trusted_access_point_there_is_no_wifi_and_the_wizard_has_no_wifi_step() {
        let (engine, _mock, _) = with_an_access_point().await;
        let switch = engine.infrastructure().unwrap().into_iter().find(|i| i.spec.name == "hall-switch").unwrap();

        engine.update_infrastructure(&switch.id, &infrastructure_patch(None, None, Some(true)), None).await.unwrap();

        assert_eq!(engine.wifi().unwrap(), None, "a switch serves no Wi-Fi");
        assert!(!engine.setup().unwrap().status.steps.contains(&Step::Wifi));
        let Err(Error::Refused(refusal)) = engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await else {
            panic!("refused")
        };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::NotFound, "no_wifi"));
        let Err(Error::Refused(refusal)) = engine.update_setup(&SetupSpecPatch { step: Some(Step::Wifi) }) else {
            panic!("refused")
        };
        assert_eq!(refusal.code(), "no_wifi");
    }

    #[tokio::test]
    async fn trusting_the_first_access_point_brings_in_the_wifi_with_a_suggestion_and_the_wizard_its_step() {
        let (engine, _mock, access_point) = with_an_access_point().await;
        let mut live = engine.subscribe();

        let trusted =
            engine.update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None).await;

        let wifi = engine.wifi().unwrap().expect("the Wi-Fi is in");
        assert_eq!(wifi.status.access_points, std::slice::from_ref(&access_point.id));
        let suggested = &wifi.spec;
        assert_eq!(
            wifi_patch(Some(&suggested.name), Some(&suggested.password)).apply_to(suggested),
            Ok(suggested.clone())
        );
        let setup = engine.setup().unwrap();
        assert_eq!(
            setup.status.steps,
            [Step::Welcome, Step::Check, Step::Password, Step::Scan, Step::Wifi, Step::Devices, Step::Ready]
        );
        let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert_eq!(
            heard,
            [Changed::Infrastructure(trusted.unwrap()), Changed::Wifi(Some(wifi.clone())), Changed::Setup(setup)],
            "clients hear the access point, the Wi-Fi and the wizard's new step"
        );
        // Saved once: every read shows the same suggestion (a restart too: the API tests).
        assert_eq!(engine.wifi().unwrap(), Some(wifi));
    }

    #[tokio::test]
    async fn once_the_wifi_is_in_it_stays_with_its_step_and_its_suggestion_through_the_black_hole_and_back() {
        let (engine, _mock, access_point) = with_an_access_point().await;
        let trust = infrastructure_patch(None, None, Some(true));
        engine.update_infrastructure(&access_point.id, &trust, None).await.unwrap();
        let spec = engine.wifi().unwrap().unwrap().spec;
        let mut live = engine.subscribe();

        let holed = infrastructure_patch(None, Some(GroupId::black_hole()), None);
        engine.update_infrastructure(&access_point.id, &holed, None).await.unwrap();

        let wifi = engine.wifi().unwrap().unwrap();
        assert_eq!((&wifi.spec, wifi.status.access_points.len()), (&spec, 0), "it serves nobody now, and stays");
        assert!(engine.setup().unwrap().status.steps.contains(&Step::Wifi));
        let heard: Vec<Changed> = std::iter::from_fn(|| live.try_recv().ok()).collect();
        assert!(heard.contains(&Changed::Wifi(Some(wifi))), "clients hear which access points serve it");
        assert!(!heard.iter().any(|changed| matches!(changed, Changed::Setup(_))), "the steps stay as they were");

        engine
            .update_infrastructure(
                &access_point.id,
                &infrastructure_patch(None, Some(GroupId::untrusted()), None),
                None,
            )
            .await
            .unwrap();
        assert_eq!(engine.wifi().unwrap().unwrap().spec, spec, "the suggestion is made once");
    }

    #[tokio::test]
    async fn the_wifi_is_renamed_and_given_a_new_password_and_clients_hear_it() {
        let (engine, mock, access_point) = with_an_access_point().await;
        engine
            .update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None)
            .await
            .unwrap();
        let calls = mock.calls().len();
        let mut live = engine.subscribe();

        let changed =
            engine.update_wifi(&wifi_patch(Some(" Attic Loft "), Some("my own words here")), None).await.unwrap();

        assert_eq!(changed.spec, state::WifiSpec { name: "Attic Loft".into(), password: "my own words here".into() });
        assert_eq!(engine.wifi().unwrap(), Some(changed.clone()));
        assert_eq!(live.try_recv().unwrap(), Changed::Wifi(Some(changed.clone())));
        assert_eq!(mock.calls().len(), calls, "the router can't change an access point set up by hand");
        let same = engine.update_wifi(&wifi_patch(Some("Attic Loft"), None), None).await.unwrap();
        assert_eq!(same, changed);
        assert!(live.try_recv().is_err(), "a change that changes nothing is not announced");
        let Err(Error::Refused(refusal)) = engine.update_wifi(&wifi_patch(None, Some("short")), None).await else {
            panic!("refused")
        };
        assert_eq!(refusal.code(), "invalid_wifi_password");
        assert_eq!(engine.wifi().unwrap(), Some(changed));
    }

    #[tokio::test]
    async fn after_activate_a_change_to_the_wifi_is_a_revision_that_never_says_the_password() {
        let (engine, _mock, access_point) = with_an_access_point().await;
        engine
            .update_infrastructure(&access_point.id, &infrastructure_patch(None, None, Some(true)), None)
            .await
            .unwrap();
        engine.activate(root()).await.unwrap();

        engine.update_wifi(&wifi_patch(Some("Attic Loft"), Some("secret words here")), root()).await.unwrap();
        engine.update_wifi(&wifi_patch(None, Some("other secret words")), root()).await.unwrap();

        assert_eq!(
            summaries(&engine),
            ["Activated", "Renamed the Wi-Fi to \"Attic Loft\" and changed its password", "Changed the Wi-Fi password"]
        );
        let preview = engine
            .preview(&changeset(serde_json::json!([{ "op": "update_wifi", "spec": { "name": "Cellar" } }])), None)
            .await
            .unwrap();
        let [Difference::Wifi { before: Some(before), after: Some(after) }] = preview.status.diff.as_slice() else {
            panic!("{:?}", preview.status.diff)
        };
        assert_eq!((before.spec.name.as_str(), after.spec.name.as_str()), ("Attic Loft", "Cellar"));
        assert_eq!(preview.status.summary.as_deref(), Some("Renamed the Wi-Fi to \"Cellar\""));
        assert!(!preview.status.risky);
    }

    // ---- the recovery: one device alone with the box soon after boot ----

    const ALONE: &str = "02:00:00:00:00:01";

    fn secs(s: i64) -> jiff::SignedDuration {
        jiff::SignedDuration::from_secs(s)
    }

    /// The HAL reports it heard these addresses, each on port 2.
    fn heard(addresses: &[&str]) -> Observation {
        Observation::heard(wrenway_hal::Heard {
            addresses: addresses
                .iter()
                .map(|a| wrenway_hal::HeardAddress { hardware_address: a.to_string(), port: 2 })
                .collect(),
        })
    }

    /// The HAL's clock reads `at`, `since_boot` after the box booted, and wakes the core with it, as
    /// at its alarm.
    async fn woken(engine: &Engine, mock: &MockHal, at: &str, since_boot: jiff::SignedDuration) {
        let at: jiff::Timestamp = at.parse().unwrap();
        mock.set_time(at);
        mock.set_since_boot(since_boot);
        engine.observed(Observation::clock(ClockReading::new(at, since_boot))).await.unwrap();
    }

    /// An activated appliance with the tablet in Untrusted, whose box booted 30 seconds ago at
    /// noon, and whose HAL has heard only the tablet so far.
    async fn tablet_alone() -> (Arc<Engine>, Arc<MockHal>, DeviceId) {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
        engine.observed(heard(&[ALONE])).await.unwrap();
        (engine, mock, tablet)
    }

    fn recovery_group(mock: &MockHal) -> Option<AccessGroup> {
        mock.reachability().unwrap().groups.into_iter().find(|g| g.id == "recovery")
    }

    #[tokio::test]
    async fn a_device_heard_alone_for_a_minute_after_boot_reaches_the_management_and_nothing_more() {
        let (engine, mock, _tablet) = tablet_alone().await;
        assert_eq!(recovery_group(&mock), None, "not before a minute of listening");
        assert_eq!(
            mock.alarm().unwrap().wake_at,
            Some(Time("2030-01-07T12:01:00Z".parse().unwrap())),
            "the core is woken once the minute is up"
        );

        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

        let reach = mock.reachability().unwrap();
        assert_eq!(
            recovery_group(&mock),
            Some(AccessGroup {
                id: "recovery".into(),
                devices: vec![ALONE.into()],
                reaches: vec![],
                internet: false,
                management: true,
                captive: false,
            })
        );
        let untrusted = reach.groups.iter().find(|g| g.id == "untrusted").unwrap();
        assert!(untrusted.devices.is_empty(), "it left Untrusted for as long as the recovery lasts");
        assert_eq!(
            mock.alarm().unwrap().wake_at,
            Some(Time("2030-01-07T12:09:30Z".parse().unwrap())),
            "and again once the ten minutes since boot are up"
        );
    }

    #[tokio::test]
    async fn ten_minutes_after_boot_the_device_is_back_in_its_own_group() {
        let (engine, mock, _tablet) = tablet_alone().await;
        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

        woken(&engine, &mock, "2030-01-07T12:09:30Z", secs(600)).await;

        assert_eq!(recovery_group(&mock), None);
        let reach = mock.reachability().unwrap();
        assert_eq!(reach.groups.iter().find(|g| g.id == "untrusted").unwrap().devices, vec![ALONE.to_string()]);
    }

    #[tokio::test]
    async fn a_second_device_heard_closes_the_recovery_until_the_box_boots_again() {
        let (engine, mock, _tablet) = tablet_alone().await;
        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;
        assert!(recovery_group(&mock).is_some());

        engine.observed(heard(&[ALONE, "02:00:00:00:00:02"])).await.unwrap();

        assert_eq!(recovery_group(&mock), None);
        assert_eq!(mock.alarm().unwrap().wake_at, None);
    }

    #[tokio::test]
    async fn a_lease_upstream_closes_it_too() {
        let (engine, mock, _tablet) = tablet_alone().await;
        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

        engine.observed(upstream(1, 0, None, false)).await.unwrap();

        assert_eq!(recovery_group(&mock), None);
    }

    #[tokio::test]
    async fn a_device_whose_group_reaches_the_management_stays_where_it_is() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        engine.update_device(&tablet, &move_to(GroupId::home()), root_on_the_web(), None).await.unwrap();
        woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
        engine.observed(heard(&[ALONE])).await.unwrap();

        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

        assert_eq!(recovery_group(&mock), None);
        assert!(engine.recovery_open(Some(&tablet)).await.unwrap(), "the recovery is open to it all the same");
    }

    #[tokio::test]
    async fn before_activate_nobody_is_moved_since_the_setup_group_reaches_the_management_already() {
        let (engine, mock) = engine_with_password().await;
        engine.observed(lease(ALONE, "tablet")).await.unwrap();
        let tablet = engine.devices().unwrap()[0].id.clone();
        woken(&engine, &mock, "2030-01-07T12:00:00Z", secs(30)).await;
        engine.observed(heard(&[ALONE])).await.unwrap();

        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

        assert_eq!(recovery_group(&mock), None);
        assert!(engine.recovery_open(Some(&tablet)).await.unwrap(), "but the recovery is open to it");
    }

    #[tokio::test]
    async fn the_recovery_is_open_only_to_the_device_heard_alone_and_only_by_the_hals_clock_now() {
        let (engine, mock, tablet) = tablet_alone().await;
        engine.observed(lease("02:00:00:00:00:02", "laptop")).await.unwrap();
        let laptop = engine.devices().unwrap()[1].id.clone();
        assert!(!engine.recovery_open(Some(&tablet)).await.unwrap(), "not before a minute of listening");

        // No alarm needed: the HAL's clock is read afresh.
        mock.set_since_boot(secs(90));

        assert!(engine.recovery_open(Some(&tablet)).await.unwrap());
        assert!(!engine.recovery_open(Some(&laptop)).await.unwrap(), "a device the HAL never heard");
        assert!(!engine.recovery_open(None).await.unwrap(), "a request from no device the core can tell");
        mock.set_since_boot(secs(600));
        assert!(!engine.recovery_open(Some(&tablet)).await.unwrap(), "ten minutes up");
    }

    #[tokio::test]
    async fn a_hal_that_never_said_what_it_heard_opens_no_recovery() {
        let (engine, mock, tablet) = activated_with_a_tablet().await;
        mock.set_since_boot(secs(90));

        assert!(!engine.recovery_open(Some(&tablet)).await.unwrap());
    }

    #[tokio::test]
    async fn a_hal_that_connects_again_must_listen_its_minute_again() {
        let (engine, mock, tablet) = tablet_alone().await;
        mock.set_since_boot(secs(90));
        assert!(engine.recovery_open(Some(&tablet)).await.unwrap());

        engine.disconnected().await;
        engine.connected(mock.clone(), BOX.to_vec()).await.unwrap();
        engine.observed(heard(&[ALONE])).await.unwrap();

        assert!(!engine.recovery_open(Some(&tablet)).await.unwrap());
        mock.set_since_boot(secs(150));
        assert!(engine.recovery_open(Some(&tablet)).await.unwrap());
    }

    #[tokio::test]
    async fn signing_in_on_the_device_alone_moves_it_into_home_resumed_as_a_revision_and_keeps_everything_else() {
        let (engine, mock, tablet) = tablet_alone().await;
        engine
            .update_device(
                &tablet,
                &DeviceSpecPatch { paused: Some(true), ..Default::default() },
                root_on_the_web(),
                None,
            )
            .await
            .unwrap();
        woken(&engine, &mock, "2030-01-07T12:01:00Z", secs(90)).await;

        engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet)).await.unwrap();

        let device = engine.device(&tablet).unwrap();
        assert_eq!((device.spec.group, device.spec.paused), (GroupId::home(), false));
        assert_eq!(
            summaries(&engine).last().map(String::as_str),
            Some("Moved device \"tablet\" to Home and resumed it, signing in on it alone with the router")
        );
        let revision = engine.revisions().unwrap().pop().unwrap();
        assert_eq!(revision.status.made_by, Some(Author { account: AccountId::root(), via: Via::Web }));
        let reach = mock.reachability().unwrap();
        assert_eq!(recovery_group(&mock), None, "it reaches the management from Home now, with the internet");
        assert_eq!(reach.groups.iter().find(|g| g.id == "home").unwrap().devices, vec![ALONE.to_string()]);
        assert!(reach.paused.is_empty());
    }

    #[tokio::test]
    async fn signing_in_on_a_device_that_is_not_alone_moves_nothing() {
        let (engine, mock, tablet) = tablet_alone().await;
        engine.observed(heard(&[ALONE, "02:00:00:00:00:02"])).await.unwrap();
        mock.set_since_boot(secs(90));
        let revisions = summaries(&engine).len();

        engine.sign_in(&AccountId::root(), PASSWORD, Some(&tablet)).await.unwrap();

        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
        assert_eq!(summaries(&engine).len(), revisions);
    }

    #[tokio::test]
    async fn a_wrong_password_on_the_device_alone_moves_nothing() {
        let (engine, mock, tablet) = tablet_alone().await;
        mock.set_since_boot(secs(90));

        let refused = engine.sign_in(&AccountId::root(), "not-the-password", Some(&tablet)).await;

        assert!(matches!(refused, Err(Error::Refused(_))));
        assert_eq!(engine.device(&tablet).unwrap().spec.group, GroupId::untrusted());
    }

    #[tokio::test]
    async fn the_factory_reset_without_the_password_is_refused_unless_the_device_asking_is_alone() {
        let (engine, mock, tablet) = tablet_alone().await;

        let Err(Error::Refused(refusal)) = engine.factory_reset_alone(Some(&tablet)).await else {
            panic!("not before a minute of listening")
        };
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "not_alone"));
        assert!(matches!(engine.factory_reset_alone(None).await, Err(Error::Refused(_))));
        let asked = tokio::time::timeout(std::time::Duration::from_millis(50), engine.factory_reset_asked()).await;
        assert!(asked.is_err(), "nothing was asked");

        mock.set_since_boot(secs(90));
        engine.factory_reset_alone(Some(&tablet)).await.unwrap();

        let asked = tokio::time::timeout(std::time::Duration::from_secs(1), engine.factory_reset_asked()).await;
        assert!(asked.is_ok(), "the factory reset is under way");
    }
}
