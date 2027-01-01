//! The change engine: the one place where the state changes and observations land. After each
//! change it derives the HAL's desired state, hands the HAL every area that changed, and tells
//! every live subscriber what changed.
//!
//! History starts at Activate ([`Engine::activate`]), which saves revision 1. The wizard's saves
//! before it are not revisions; from Activate on, every change people make is one, the way
//! [`Engine::make`] says.
//!
//! **The confirm window.** A risky change (the rules decide which: a rollback, the WAN, a group's
//! management access, a switch or an access point moved into the Black hole) is applied at once and stays pending for [`CONFIRM_WITHIN`], by the HAL's
//! clock. The client that made it confirms it ([`Engine::confirm`]) once it reaches the appliance
//! under the new state; otherwise it reverts, and the revert is a revision of its own. Every change
//! made while the window is open joins it, risky or not, and restarts the 90 seconds: the changes
//! in it are confirmed or reverted together, all or none. The window is a row of its own in the
//! store, so it survives a HAL reconnect, and one still open when the core starts is reverted
//! before the HAL is handed anything. Its deadline joins the alarm (below): the core keeps no timer
//! of its own for it either.
//!
//! **Its parts**, each an `impl Engine` of its own: `write` (the one way every change people make
//! is written, which every other part goes through), `resources` (the single writes and reads, one
//! resource at a time), `changesets`, `window` (rollback, the confirm window and the revert
//! notice), `setup` (first boot and Activate), `accounts` (sessions and passwords), `system`
//! (restart, the factory reset, the recovery, install, and the configuration file), `jobs` (the
//! install's), `firmware` (upgrades), `releases` (the versions online, and the router updating itself
//! at night), `plugins`, `name_filters` (what plugins have some access groups refused),
//! `device_firmware` (the adopted devices' newer firmware), `speed` (the speed tests),
//! `measuring` (a phone measures the Wi-Fi for the heatmaps),
//! `door` (the open door, by which a new device goes straight into an access group),
//! `heard` (what is heard shows up by itself, and is asked what it is over SNMP),
//! `readings` (reading the switches and access points over SNMP), `counting` (what everything sent and
//! received) and `hal` (the HAL
//! connecting, going away, and what it observes). This file keeps the engine's fields and locks,
//! and what every part shares: the store, the clock, handing the HAL its areas, and telling
//! clients.
//!
//! **What is heard shows up by itself** ([`Engine::observed`]): a hardware address the HAL reports
//! online is a device, and is asked over SNMP what it is. What answers is observed, not set: the
//! switches and access points, and the devices with a fixed address, go in the store as
//! observations, like a lease.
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
//! - `readings` (a plain lock) guards the latest reading over SNMP of each switch and access
//!   point, live state kept in memory (see [`Readings`]), held only to read or change it, never with
//!   another;
//! - `located` (a plain lock) guards what the bursts located (#221), held only to read or change
//!   it, never with another; `bursting` (an async read-write lock) is held to write for each burst
//!   whose counters are watched, so two never cross, and to read by each read of an item a page
//!   watches (#340), which skips while a burst runs;
//! - `revert_notice` (a plain lock) guards the revert notice, held only to read or change it, its file
//!   beside the store included, never with another;
//! - `tally` (a plain lock) guards what everything sent and received ([`Tally`]), its file beside the
//!   store included, held only for quick, blocking calls, never with another;
//! - `releases` holds two plain locks (what is known of the releases, and what stops the download
//!   running), held only to read or change them, never with another;
//! - `plugins` holds two plain locks (what is known of the plugins, and what clients last heard of them),
//!   held only to read or change them, never with another but `store`, which is taken first;
//! - `name_filtering` holds a plain lock on the name filters made last, held while they are made again
//!   from the lists on the disk, never with another;
//! - `speed` (a plain lock) guards the speed tests, held only to read or change them, never with another;
//! - `measuring` (a plain lock) guards the phones that measure the Wi-Fi, held only to read or change
//!   them, never with another;
//! - `doors` (a plain lock) guards the open door, held only to read or change it, never with another.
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
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard},
};

use futures_util::{StreamExt, stream::BoxStream};

use jiff::Zoned;
use tokio::sync::broadcast;
use wrenway_hal::{Alarm, Drift, Hal, HalError, InstallPhase as HalPhase, Observation, RadiusRequest};

mod accounts;
mod adopting;
mod changesets;
mod counting;
mod device_firmware;
mod door;
mod factory;
mod firmware;
mod floor_plans;
mod following;
mod hal;
mod heard;
mod icons;
mod jobs;
mod locating;
mod log;
mod measuring;
mod name_filters;
mod plugins;
mod readings;
mod releases;
mod resources;
mod setup;
mod sites;
mod speed;
mod system;
#[cfg(test)]
mod tests;
mod watching;
mod wifi;
mod window;
mod write;

pub use accounts::HANDOFF_LASTS;
pub use counting::{COUNT_EVERY, COUNT_WATCHED_EVERY};
pub use device_firmware::Timing as DeviceFirmwareTiming;
pub use floor_plans::floor_plan_too_large;
pub use icons::{UNNAMED_KEPT_FOR, too_large};
pub use readings::{READ_EVERY, SETTLE};
pub use sites::COUNT_SITES_EVERY;
pub(crate) use system::no_room_for_a_file;
pub use system::{Brought, Restored};
pub use watching::{WATCH_EVERY, WATCH_LASTS};
pub use wifi::WIFI_EVERY;
pub(crate) use window::not_pending;
// What the parts share with each other: each part takes everything here with `use super::*`.
use crate::adoption::ShutOut;
use {accounts::*, firmware::the_root, jobs::*, window::*, write::*};

use crate::{
    adoption::{self, Adoptions},
    changeset::{
        self, Made, Operation, find_wan, no_device, no_group, no_infrastructure, no_reserved_address, no_schedule,
        no_wifi,
    },
    community,
    configuration::{self, Origin},
    credentials,
    derive::{self, Desired},
    disks, factory_reset, group_addressing,
    kept_password::{self, Answer, KeptPassword},
    lan_pick, mobile,
    moves::{self, Bounce},
    observations::{Checks, Online, Ports, Readings, SeenDevice, SeenInfrastructure},
    radius, random,
    recovery::{self, Hearing},
    refusal::Refusal,
    resources::{
        Account, Anomaly, AnomalySpecPatch, AppliedChangeset, AppliedStatus, Author, BuiltInRadio, ChangesetSpec,
        ConfirmWindow, Device, Firmware, FirmwareStatus, Group, Infrastructure, InstallDisk, InstallPhase, Job, JobId,
        JobKind, JobState, JobStatus, Link, OpenDoor, PortsReading, Preview, PreviewStatus, Progress,
        REVISIONS_PER_PAGE, ReservedAddress, RevertNotice, RevertNoticeStatus, Revision, RevisionId, RevisionStatus,
        Schedule, Setup, SpeedTest, System, TrafficReading, Via, Wan, WanId, Wifi,
    },
    revert_notice,
    rules::{self, Verdict},
    snapshot::{self, Snapshot},
    snmp::{self, Found, SnmpReader},
    state::{
        self, AccountId, DeviceId, DeviceSpecPatch, GroupId, GroupSpecPatch, InfrastructureId, InfrastructureSpecPatch,
        OverrideKind, ReservedAddressSpecPatch, Role, ScheduleId, ScheduleSpec, ScheduleSpecPatch, SetupSpecPatch,
        WanSpecPatch, WifiSpecPatch,
    },
    store::{SqliteStore, Store, StoreError, WindowAfter},
    usage::Tally,
    wan_pick,
    wiring::Wiring,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refusal),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Hal(#[from] HalError),
    #[error("{0}")]
    FloorPlans(String),
}

/// Something that changed, as live subscribers hear it: the resource as it is now.
#[derive(Debug, Clone, PartialEq)]
pub enum Changed {
    Device(Device),
    /// Every device, as they are now: after one is gone, so that clients drop it (it answered as a
    /// switch or an access point, which is no device).
    Devices(Vec<Device>),
    Group(Group),
    /// Every access group, as they are now, in the order they are offered: after one was created or
    /// deleted, so that clients list it in its place, or drop it.
    Groups(Vec<Group>),
    Wan(Wan),
    /// A new revision: every change people make from Activate on is one (see [`Engine::make`]).
    Revision(Revision),
    Schedule(Schedule),
    /// Every schedule, as they are now: after one is deleted, so that clients drop it.
    Schedules(Vec<Schedule>),
    /// Every reserved address, as they are now: whenever any came, went or changed.
    ReservedAddresses(Vec<ReservedAddress>),
    /// The confirm window as it is now: open, or `None` once it is confirmed or reverted.
    ConfirmWindow(Option<ConfirmWindow>),
    /// Setup as it is now: the wizard moved, the password was saved, setup was taken over, or the
    /// appliance was activated.
    Setup(Setup),
    /// An item of infrastructure as it is now: a switch or an access point was found, people
    /// changed it, the appliance checked it, or the appliance heard something new on its ports.
    Infrastructure(Infrastructure),
    /// Every item of infrastructure, as they are now: after one is gone (an inferred switch), so that
    /// clients drop it.
    Infrastructures(Vec<Infrastructure>),
    /// Every link, as they are now: whenever any came, went or changed.
    Links(Vec<Link>),
    /// Every anomaly, as they are now: whenever any came, went or changed (accepted, say).
    Anomalies(Vec<Anomaly>),
    /// A job as it is now: it started, went on, or ended.
    Job(Job),
    /// The household's Wi-Fi as it is now: people changed it, the first trusted access point brought
    /// it in, an access point that serves it came or went, or `None` once a rollback took it away.
    Wifi(Option<Wifi>),
    /// The revert notice as it is now: a confirm window reverted since nobody confirmed it in time, or
    /// `None` once someone dismissed it.
    RevertNotice(Option<RevertNotice>),
    /// What everything sent and received since the reading before.
    Traffic(TrafficReading),
    /// What the ports of one item of infrastructure carried since the reading before.
    PortTraffic(PortsReading),
    /// A plugin as it is now: it was installed, went on, or says something else of itself.
    Plugin(crate::resources::Plugin),
    /// Every plugin, as they are now: after one is gone, so that clients drop it.
    Plugins(Vec<crate::resources::Plugin>),
    /// Whether the router has the list of the plugins on offer: it was asked for, came, or couldn't be had.
    PluginOffers(crate::plugins::Offers),
    /// The floor plans as they are now, and where items are placed.
    FloorPlans(crate::resources::FloorPlans),
    /// Every speed test, as they are now: whenever any changed, as while one runs.
    SpeedTests(Vec<SpeedTest>),
    /// The open door as it is now: it was opened, or let a device in, or `None` once it is closed.
    OpenDoor(Option<OpenDoor>),
}

pub use crate::resources::{ACTIVATE_WITHIN, CONFIRM_WITHIN};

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
    /// When each device that holds an address from another subnet than the one it is served from
    /// was handed over there, or last renewed its old address since (#200, [`derive::HandedOver`]),
    /// which says by when it is due to have followed. In memory only, as why it moved is: noted at
    /// each hand-over ([`hand_over`]) and at each lease ([`Engine::note_lease`]).
    handed_over: Mutex<derive::HandedOver>,
    /// The last reading of the HAL's clock, in the appliance's time zone; `None` until a HAL has
    /// connected since the core started, since then nobody can tell the time. It is read when a HAL
    /// connects, when a schedule changes, and whenever the HAL sends a reading (its alarm, a jump).
    /// It is kept while the HAL is away, as the best there is, and read afresh when one connects.
    clock: Mutex<Option<Reading>>,
    live: broadcast::Sender<Changed>,
    /// How many password hashes may be worked out at once (see [`HASHES_AT_ONCE`]).
    hashing: tokio::sync::Semaphore,
    /// How the core reads an address over SNMP; `None` for a core that reads none.
    snmp: Option<SnmpReader>,
    /// The address each hardware address was last asked what it is at, since the core started (see
    /// [`Engine::to_ask`]).
    asked: Mutex<std::collections::HashMap<String, std::net::Ipv4Addr>>,
    /// How many asks run now: tests wait for them.
    asking: tokio::sync::watch::Sender<usize>,
    /// The engine itself, so a task it starts holds it.
    me: std::sync::Weak<Engine>,
    /// The jobs since the core started: kept in memory only, since what a job did is kept where it
    /// belongs (see [`MOST_JOBS`]).
    jobs: Mutex<Jobs>,
    /// How the latest check of each switch and access point went, since the core started: live state,
    /// in memory only (see [`Checks`]).
    checks: Mutex<Checks>,
    /// The latest reading over SNMP of each switch and access point found, since the core started:
    /// live state, in memory only (see [`Readings`]).
    readings: Mutex<Readings>,
    /// Which community each switch and access point last answered its reading with, or that it
    /// answered none, since the core started, so that a change is logged once ([`Engine::read_infrastructure`], #194).
    answered: Mutex<std::collections::BTreeMap<InfrastructureId, Option<crate::snmp::Community>>>,
    /// Told when the switches and access points may have changed, so they are read again at
    /// once ([`Engine::keep_reading`]).
    read_soon: tokio::sync::Notify,
    wifi_changed: tokio::sync::Notify,
    /// Told when the plan for the adopted switches may have changed, so each is set to it at once
    /// ([`Engine::keep_switches`], #259).
    ports_changed: tokio::sync::Notify,
    /// Held for each round of setting adopted switches to the plan, a check's too: one at a time.
    following: tokio::sync::Mutex<()>,
    /// Held for each round of setting the shared Wi-Fi on the access points ([`Engine::keep_wifi`]).
    setting_wifi: tokio::sync::Mutex<()>,
    /// The newer firmware of adopted devices (#416).
    device_firmware: device_firmware::DeviceFirmware,
    /// Told when someone was heard where a switch or an access point may have just learned them, so
    /// they are read again once a burst of such news has settled ([`Engine::keep_reading`], #182).
    read_shortly: tokio::sync::Notify,
    /// The switches and access points heard restarting that are read until they answer
    /// ([`Engine::read_if_restarted`], #211).
    restarting: Mutex<std::collections::BTreeSet<InfrastructureId>>,
    /// The core's files that a factory reset erases, once the core named them ([`Engine::erases`]);
    /// a core that names none, as in a test, only stops to finish one.
    files: std::sync::OnceLock<factory_reset::Files>,
    /// Whether a factory reset was asked for: the core then stops serving and finishes it
    /// ([`Engine::factory_reset_asked`]).
    factory_reset: tokio::sync::watch::Sender<bool>,
    /// Whether a restore was asked for, or an install is done: the core then stops serving, and starts
    /// again on what was restored or carried ([`Engine::restore_asked`]).
    restore: tokio::sync::watch::Sender<bool>,
    /// How many files are encrypted or opened at once: one (see [`Engine::with_scrypt`]).
    scrypt: tokio::sync::Semaphore,
    /// Held while a configuration file is made ([`Engine::configuration`]).
    backing_up: tokio::sync::Mutex<()>,
    /// How many uploaded images are decoded at once: one (see [`Engine::upload_icon`]).
    decoding: tokio::sync::Semaphore,
    /// The box the connected HAL named in its handshake, which a configuration file records.
    on_box: Mutex<Option<Origin>>,
    /// Whether the box runs live, from the install stick, its state in memory: as the HAL said at its
    /// last handshake. False until a HAL has connected. The box decides it once, at boot.
    runs_live: std::sync::atomic::AtomicBool,
    /// Why the card the box runs from couldn't take its layout at this boot, as the HAL said at its
    /// last handshake. None until a HAL has connected, and on a box that runs from no card.
    card: Mutex<Option<crate::resources::CardProblem>>,
    /// Whether the box runs plugins, as the HAL said at its last handshake. True until a HAL has
    /// connected.
    runs_plugins: std::sync::atomic::AtomicBool,
    /// The box's own radio, as the HAL told at its last handshake: what it can do. None until a HAL
    /// has connected, and on a box without one. It serves the setup Wi-Fi until Activate, so Activate
    /// opens the confirm window on a box with one.
    built_in: Mutex<Option<BuiltInRadio>>,
    /// Whether the box has a Wi-Fi card but none that serves a Wi-Fi, as the HAL told at its last handshake.
    wifi_unusable: std::sync::atomic::AtomicBool,
    /// What the box's own radio refused, while it doesn't take the household's Wi-Fi (#273): the
    /// HAL's words, from the last time it was handed it. An anomaly on the appliance.
    wifi_refused: Mutex<Option<String>>,
    /// Whether an install runs: one at a time.
    installing: std::sync::atomic::AtomicBool,
    /// Whether an upgrade runs, or is starting: one at a time.
    upgrading: std::sync::atomic::AtomicBool,
    /// Whether the upgrade running was cancelled: its job then ends `cancelled`, not failed.
    upgrade_cancelled: std::sync::atomic::AtomicBool,
    /// The project's releases of Wrenway (`releases`).
    releases: releases::Releases,
    /// The latest revert nobody dismissed yet, as kept next to the store ([`crate::revert_notice`]),
    /// read from there once the core names its files.
    revert_notice: Mutex<Option<RevertNotice>>,
    /// The sign-in each device may hand to a page of its own at the router's address in its new
    /// subnet, in memory only, at most one per device (#195, [`Engine::hand_off`]).
    handoffs: Mutex<BTreeMap<DeviceId, accounts::Handoff>>,
    /// What the engine read and did for adoption since it started (#205): live state, in memory only
    /// (see [`Adoptions`]).
    adoptions: Mutex<Adoptions>,
    /// The registered adoption drivers, once the core named them ([`Engine::adopts_with`]); an
    /// engine with none adopts nothing.
    drivers: std::sync::OnceLock<Arc<adoption::Registry>>,
    /// Told when a hardware address nobody knew was heard, so the factory addresses are probed again
    /// shortly ([`Engine::keep_reading`], #213).
    probe_soon: tokio::sync::Notify,
    /// Where the HAL's socket is, once the core named it ([`Engine::reaches_hal_at`]): a relay beside
    /// it is reached from there (#213).
    hal_endpoint: std::sync::OnceLock<wrenway_hal::varlink::Endpoint>,
    /// Held for every burst of traffic whose counters are watched (#221): an OpenWrt's uplink's, and
    /// each burst that locates an address. One at a time, so no burst is taken for another. The reads
    /// of items a page watches (#340) hold it to read: none runs during a burst, and none keeps another
    /// from running.
    bursting: tokio::sync::RwLock<()>,
    /// What the bursts located, kept until something says it may have changed (#221): live state, in
    /// memory only (see [`crate::locating::Located`]), held only to read or change it, never with
    /// another.
    located: Mutex<crate::locating::Located>,
    /// What sends a burst's datagrams, once something other than the core's own was named
    /// ([`Engine::sends_bursts_with`]): a test's.
    traffic: std::sync::OnceLock<Arc<dyn crate::locating::Traffic>>,
    /// Where the admin password is kept readable, once the core said to (development only:
    /// [`Engine::keeps_admin_password`]); an engine told nothing keeps only its hash.
    kept: std::sync::OnceLock<kept_password::KeptPassword>,
    /// Held for each read of one switch or access point, by its id, so that two reads of it never
    /// overlap (#340): a watched read skips one held, a scheduled read waits for it.
    reading_one: Mutex<BTreeMap<InfrastructureId, Arc<tokio::sync::Mutex<()>>>>,
    /// When a page last said it watches each switch or access point (#340, [`Engine::watch_item`]), by its
    /// id: it is read every few seconds while that was within [`WATCH_LASTS`].
    watched: Mutex<BTreeMap<InfrastructureId, tokio::time::Instant>>,
    /// Told when a page starts watching one, so it is read at once ([`Engine::keep_watching`]).
    watch_soon: tokio::sync::Notify,
    /// What everything sent and received (#386, #387): kept in memory until the core says where
    /// ([`Engine::keeps_usage_in`]).
    tally: Mutex<Tally>,
    /// When a page last said it shows a live chart ([`Engine::watch_traffic`]).
    traffic_watched: Mutex<Option<tokio::time::Instant>>,
    /// Told when a page starts watching the traffic, so it is read at once ([`Engine::keep_counting`]).
    count_soon: tokio::sync::Notify,
    /// Which device has each hardware address, as last worked out, and which change it goes by
    /// ([`Engine::whose_addresses`]).
    addresses: Mutex<Option<(usize, Arc<counting::Addresses>)>>,
    /// How many times clients were told of a change to the devices or the access groups.
    devices_changed: std::sync::atomic::AtomicUsize,
    /// The plugins (`plugins`).
    plugins: plugins::Plugins,
    /// The names some access groups are refused ([`Engine::name_filters`]).
    name_filtering: name_filters::NameFiltering,
    /// The floor plans (#419): kept in memory until the core says where
    /// ([`Engine::keeps_floor_plans_in`]).
    floor_plans: Mutex<crate::floor_plans::Kept>,
    /// Which sites the devices used (#390): kept in memory until the core says where
    /// ([`Engine::keeps_sites_in`]).
    sites: Mutex<crate::sites::Kept>,
    /// The speed tests (`speed`).
    speed: Mutex<speed::Speed>,
    /// The phones that measure the Wi-Fi (`measuring`), by hardware address: in memory only.
    measuring: Mutex<BTreeMap<String, measuring::Asked>>,
    /// The open door (`door`): in memory only, so a core that starts has none open.
    doors: Mutex<door::Doors>,
    /// Optional scrypt work factor override for exported configuration files (0 = production default).
    configuration_work_factor: std::sync::atomic::AtomicU8,
}

/// A reading of the HAL's clock, as the engine keeps it: the time, in the appliance's time zone, and
/// how long ago the box booted then.
#[derive(Debug, Clone)]
struct Reading {
    now: Zoned,
    since_boot: jiff::SignedDuration,
}

/// How long after the box's own radio refused the household's Wi-Fi a hand-over hands it again.
const WIFI_AGAIN_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins(5);

/// The engine's side of the link to the HAL.
struct HalConnection {
    /// The HAL, while one is connected.
    hal: Option<Arc<dyn Hal>>,
    /// What the HAL was last handed, so that only the areas that changed are handed again. Empty
    /// after a (re)connect, so a new connection gets every area.
    handed: Option<Desired>,
    /// When the box's own radio last refused the household's Wi-Fi, by the HAL's clock, while it does: it
    /// is handed it again [`WIFI_AGAIN_AFTER`] that, not at every hand-over, which waits for it.
    wifi_refused_at: Option<jiff::Timestamp>,
    /// Whether a HAL has connected since the core started. The first that does gets a confirm window
    /// left open when the core stopped reverted before it is handed anything (see
    /// [`Engine::connected`]).
    connected_since_start: bool,
    /// Where each device was served from at the last hand-over, and whether the appliance was
    /// activated then: the next compares with it to log each device served from another subnet, and
    /// why (#196), and to note when it was handed over (#200). `None` before the first hand-over
    /// since the core started.
    placed: Option<(BTreeMap<DeviceId, log::Placed>, bool)>,
    /// Why each device is served from another subnet than its address is in, as the hand-over that
    /// changed it logged: the line of its new address repeats it, once it has one. In memory only.
    why_moved: BTreeMap<DeviceId, String>,
    /// Where the HAL that went away last heard each hardware address, which the next one connects
    /// with ([`Ports::heard_before`]). In memory only.
    heard_before: Vec<wrenway_hal::HeardAddress>,
    /// The box's own hardware address on the LAN, as the HAL that went away told it
    /// ([`Ports::box_address`]). In memory only.
    box_address: Option<String>,
    /// The phones the home's internet goes over that were taken off its Wi-Fi for it (#507), by hardware
    /// address: once each, until the internet goes over something else.
    off_wifi: BTreeSet<String>,
}

impl Engine {
    /// An engine on `store` that reads no address over SNMP: for tests that need none.
    pub fn new(store: impl Store + 'static) -> Arc<Self> {
        Self::build(store, None)
    }

    /// An engine on `store` that reads addresses over SNMP with `snmp`.
    pub fn with_snmp(store: impl Store + 'static, snmp: SnmpReader) -> Arc<Self> {
        Self::build(store, Some(snmp))
    }

    fn build(store: impl Store + 'static, snmp: Option<SnmpReader>) -> Arc<Self> {
        let mut store = store;
        icons::remove_unnamed_icons(&mut store);
        // What placed each adopted item offline when the core stopped places it still (#259).
        let held = store.held_links().unwrap_or_else(|e| {
            tracing::warn!("the links held to adopted switches and access points couldn't be read: {e}");
            BTreeMap::new()
        });
        let mut speed = speed::Speed::default();
        speed.tests.results = store.speed_results().unwrap_or_else(|e| {
            tracing::warn!("the results of the speed tests couldn't be read: {e}");
            BTreeMap::new()
        });
        Arc::new_cyclic(|me| Engine {
            me: me.clone(),
            asked: Mutex::new(std::collections::HashMap::new()),
            asking: tokio::sync::watch::channel(0).0,
            store: Mutex::new(Box::new(store)),
            connection: tokio::sync::Mutex::new(HalConnection {
                hal: None,
                handed: None,
                wifi_refused_at: None,
                connected_since_start: false,
                placed: None,
                why_moved: BTreeMap::new(),
                heard_before: Vec::new(),
                box_address: None,
                off_wifi: BTreeSet::new(),
            }),
            ports: Mutex::new(None),
            online: Mutex::new(Online::new()),
            handed_over: Mutex::new(derive::HandedOver::new()),
            clock: Mutex::new(None),
            live: broadcast::channel(256).0,
            hashing: tokio::sync::Semaphore::new(HASHES_AT_ONCE),
            snmp,
            jobs: Mutex::new(Jobs::default()),
            checks: Mutex::new(Checks::new()),
            readings: Mutex::new(Readings { held, ..Readings::new() }),
            answered: Mutex::new(std::collections::BTreeMap::new()),
            read_soon: tokio::sync::Notify::new(),
            wifi_changed: tokio::sync::Notify::new(),
            ports_changed: tokio::sync::Notify::new(),
            following: tokio::sync::Mutex::new(()),
            setting_wifi: tokio::sync::Mutex::new(()),
            device_firmware: device_firmware::DeviceFirmware::default(),
            read_shortly: tokio::sync::Notify::new(),
            restarting: Mutex::new(std::collections::BTreeSet::new()),
            files: std::sync::OnceLock::new(),
            factory_reset: tokio::sync::watch::channel(false).0,
            restore: tokio::sync::watch::channel(false).0,
            scrypt: tokio::sync::Semaphore::new(1),
            backing_up: tokio::sync::Mutex::default(),
            decoding: tokio::sync::Semaphore::new(1),
            on_box: Mutex::new(None),
            runs_live: std::sync::atomic::AtomicBool::new(false),
            card: Mutex::new(None),
            runs_plugins: std::sync::atomic::AtomicBool::new(true),
            built_in: Mutex::new(None),
            wifi_unusable: std::sync::atomic::AtomicBool::new(false),
            wifi_refused: Mutex::new(None),
            installing: std::sync::atomic::AtomicBool::new(false),
            upgrading: std::sync::atomic::AtomicBool::new(false),
            upgrade_cancelled: std::sync::atomic::AtomicBool::new(false),
            releases: releases::Releases::default(),
            revert_notice: Mutex::new(None),
            handoffs: Mutex::new(BTreeMap::new()),
            adoptions: Mutex::new(Adoptions::default()),
            drivers: std::sync::OnceLock::new(),
            probe_soon: tokio::sync::Notify::new(),
            hal_endpoint: std::sync::OnceLock::new(),
            bursting: tokio::sync::RwLock::new(()),
            located: Mutex::new(crate::locating::Located::default()),
            traffic: std::sync::OnceLock::new(),
            kept: std::sync::OnceLock::new(),
            reading_one: Mutex::new(BTreeMap::new()),
            watched: Mutex::new(BTreeMap::new()),
            watch_soon: tokio::sync::Notify::new(),
            tally: Mutex::new(Tally::in_memory()),
            traffic_watched: Mutex::new(None),
            count_soon: tokio::sync::Notify::new(),
            addresses: Mutex::new(None),
            devices_changed: std::sync::atomic::AtomicUsize::new(0),
            plugins: plugins::Plugins::default(),
            name_filtering: name_filters::NameFiltering::default(),
            floor_plans: Mutex::default(),
            sites: Mutex::default(),
            speed: Mutex::new(speed),
            measuring: Mutex::default(),
            doors: Mutex::default(),
            configuration_work_factor: std::sync::atomic::AtomicU8::new(0),
        })
    }

    /// Overrides the scrypt work factor used when exporting configuration files (tests use a
    /// lower work factor so configuration exports take milliseconds).
    pub fn set_configuration_work_factor(&self, work_factor: u8) {
        self.configuration_work_factor.store(work_factor, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the box runs live, from the install stick, as the HAL said at its last handshake.
    pub fn runs_live(&self) -> bool {
        self.runs_live.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// What the HAL said at its handshake of the box's own radio: what it can do, or `None` on a box
    /// without one.
    pub fn handshake_has_radio(&self, radio: Option<BuiltInRadio>) {
        *self.built_in.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = radio;
    }

    /// What the HAL said at its handshake: whether the box has a Wi-Fi card but none that serves a Wi-Fi.
    pub fn handshake_says_wifi_unusable(&self, unusable: bool) {
        self.wifi_unusable.store(unusable, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether the box has a Wi-Fi card but none that serves a Wi-Fi.
    fn wifi_unusable(&self) -> bool {
        self.wifi_unusable.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The box's own radio, as the HAL told at its last handshake.
    fn built_in(&self) -> Option<BuiltInRadio> {
        *self.built_in.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether the box has a radio of its own, which serves the setup Wi-Fi until Activate and the
    /// household's from then on.
    fn onboard(&self) -> bool {
        self.built_in().is_some()
    }

    /// What the box's own radio refused, while it doesn't take the household's Wi-Fi.
    fn wifi_refused(&self) -> Option<String> {
        self.wifi_refused.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Keeps how the box's own radio took the Wi-Fi it was just handed: what it refused, the HAL's
    /// words, or nothing once it took it. Clients hear the anomalies when that changed.
    fn wifi_applied(&self, applied: Result<(), &HalError>) {
        let refused = match applied {
            Ok(()) => None,
            Err(HalError::Failed(refused)) => Some(refused.clone()),
            // The HAL went away: nobody knows how the radio is.
            Err(HalError::Unreachable(_)) => return,
        };
        {
            let mut kept = self.wifi_refused.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if *kept == refused {
                return;
            }
            *kept = refused.clone();
        }
        match &refused {
            Some(refused) => tracing::warn!("the box's own radio refused the household's Wi-Fi: {refused}"),
            None => tracing::info!("the box's own radio took its Wi-Fi"),
        }
        match self.anomalies() {
            Ok(anomalies) => self.announce(Changed::Anomalies(anomalies)),
            Err(e) => tracing::warn!("clients don't hear the anomalies: {e}"),
        }
    }

    /// What the HAL said at its handshake: whether the box runs live.
    pub fn handshake_says_live(&self, live: bool) {
        self.runs_live.store(live, std::sync::atomic::Ordering::Relaxed);
    }

    /// What the HAL said at its handshake: why the card the box runs from couldn't take its layout.
    pub fn handshake_says_card(&self, card: Option<wrenway_hal::CardProblem>) {
        *self.card.lock().expect("never poisoned") = card.map(Into::into);
    }

    /// Why the card the box runs from couldn't take its layout, as the HAL said at its last
    /// handshake.
    pub fn card_problem(&self) -> Option<crate::resources::CardProblem> {
        *self.card.lock().expect("never poisoned")
    }

    /// What the HAL said at its handshake: whether the box runs plugins.
    pub fn handshake_says_plugins(&self, plugins: bool) {
        self.runs_plugins.store(plugins, std::sync::atomic::Ordering::Relaxed);
    }

    /// Why this router takes no plugins at all, as the HAL said at its last handshake; `None` on one
    /// that does.
    pub fn no_plugins(&self) -> Option<crate::plugins::NoPlugins> {
        use crate::plugins::NoPlugins;
        if self.runs_live() {
            return Some(NoPlugins::Live);
        }
        (!self.runs_plugins.load(std::sync::atomic::Ordering::Relaxed)).then_some(NoPlugins::SmallBox)
    }

    /// Names the core's files that a factory reset erases. Only the first naming counts.
    pub fn erases(&self, files: factory_reset::Files) {
        let notice = revert_notice::read(&files);
        // What was being made or unpacked when the core last stopped.
        let _ = std::fs::remove_dir_all(files.dir().join(crate::backup::DIR));
        if self.files.set(files).is_ok() {
            *self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = notice;
        }
    }

    /// Development only: from now on the admin password is kept readable in `kept` too, each time it
    /// is saved, changed or reset, and the channel may fetch or reset it ([`Engine::kept_password`],
    /// ADR 0008). Only the first naming counts.
    pub fn keeps_admin_password(&self, kept: KeptPassword) {
        let _ = self.kept.set(kept);
    }

    /// Every change from now on. Subscribe before reading the current state, so nothing falls in
    /// between.
    pub fn subscribe(&self) -> broadcast::Receiver<Changed> {
        self.live.subscribe()
    }

    /// What the HAL is handed now: every area's desired state, and where each device is, which says
    /// what follows a move. The link to each switch or access point in the Black hole, and to each
    /// adopted one, is kept first ([`Engine::hold_links`]), so the wiring keeps it from then on, while
    /// it is in the Black hole or offline; and each switch or access
    /// point the wiring now reaches over Wi-Fi is kept as such before that ([`Engine::note_over_wifi`]),
    /// so it waits for the owner's trust in what the HAL is handed.
    fn handing(&self) -> Result<Handing<'_>, Error> {
        self.note_over_wifi()?;
        self.hold_links()?;
        self.announce_all(self.settle_line()?);
        // Copied before the store is locked: the readings' lock is never held with another, nor is
        // when each device was handed over, nor the door's.
        let readings = self.readings().clone();
        let handed = self.handed_over().clone();
        let door = self.door();
        let store = self.store();
        let ports = self.ports().clone();
        let window = store.window()?;
        let (state, devices, infrastructure) = (store.state()?, store.seen_devices()?, store.seen_infrastructure()?);
        let mut desired = derive::desired(
            &state,
            &devices,
            &infrastructure,
            &ports.clone().unwrap_or_default(),
            &readings,
            self.now().as_ref(),
            self.since_boot(),
            window.as_ref(),
            &handed,
            door.as_ref(),
        );
        let kept = store.kept_plugins()?;
        // Making them may read a list from the disk.
        drop(store);
        desired.onboard = self.onboard();
        desired.name_filters = self.name_filters(&state, &kept);
        let wiring = derive::wiring(&state, &devices, &infrastructure, ports.as_ref(), &readings, self.catalog());
        let radius = derive::doing_radius(&state, &infrastructure);
        let placed = (log::placed(&state, &devices), state.activated);
        let holding = log::holding(&state, &devices);
        // What follows a move goes by each machine's places, so each with every address of it (#287).
        let devices = derive::known_devices(&state, &devices).into_owned();
        Ok(Handing { desired, devices, wiring, radius, placed, holding, handed_over: &self.handed_over, engine: self })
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
        if matches!(changed, Changed::Device(_) | Changed::Devices(_) | Changed::Group(_) | Changed::Groups(_)) {
            self.devices_changed.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        // A plugin that was removed is erased once no window is open.
        if matches!(changed, Changed::ConfirmWindow(_)) {
            self.plugins_changed();
        }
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

    fn handed_over(&self) -> MutexGuard<'_, derive::HandedOver> {
        lock(&self.handed_over)
    }

    fn ports(&self) -> MutexGuard<'_, Option<Ports>> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.ports.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn checks(&self) -> MutexGuard<'_, Checks> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.checks.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn readings(&self) -> MutexGuard<'_, Readings> {
        // Every change to it is one whole assignment, so a poisoned lock is still safe to use.
        self.readings.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What a switch or an access point shows besides the state, as it is now: how the latest check
    /// of each went, and who is on the network. Copied one after the other, since the two locks are
    /// never held together.
    fn checks_and_online(&self) -> (Checks, Online) {
        let checks = self.checks().clone();
        (checks, self.online().clone())
    }

    /// How the network is cabled in `state`, with these devices and switches and access points, by
    /// what the HAL reports now. It takes the ports' lock: never call it holding `online` or
    /// `checks`.
    fn wiring_in(&self, state: &state::State, seen: &[SeenDevice], infrastructure: &[SeenInfrastructure]) -> Wiring {
        let ports = self.ports().clone();
        let readings = self.readings().clone();
        derive::wiring(state, seen, infrastructure, ports.as_ref(), &readings, self.catalog())
    }

    /// Everything clients see of what the appliance observes, in `state`, as it is now.
    fn shown_in(&self, state: &state::State) -> Result<Shown, Error> {
        let (seen, infrastructure) = {
            let store = self.store();
            (store.seen_devices()?, store.seen_infrastructure()?)
        };
        let ports = self.ports().clone();
        let (checks, online) = self.checks_and_online();
        let readings = self.readings().clone();
        let handed = self.handed_over().clone();
        let now = self.now();
        let adoptions = self.adoptions().clone();
        let refused = self.wifi_refused();
        let speed = self.speed().tests.clone();
        Ok(Shown::of(
            state,
            &seen,
            &infrastructure,
            ports.as_ref(),
            &checks,
            &online,
            &readings,
            &handed,
            now.as_ref(),
            &adoptions,
            self.catalog(),
            refused.as_deref(),
            &speed,
        ))
    }

    /// Everything clients see of what the appliance observes, as it is now.
    fn shown(&self) -> Result<Shown, Error> {
        let state = self.store().state()?;
        self.shown_in(&state)
    }
}

/// What clients see of what the appliance observes, worked out at once: every device, item of
/// infrastructure, link, anomaly and speed test. Comparing two tells clients what an observation, or a change, did to
/// them ([`Shown::changes`]).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    devices: Vec<Device>,
    infrastructure: Vec<Infrastructure>,
    links: Vec<Link>,
    anomalies: Vec<Anomaly>,
    speed_tests: Vec<SpeedTest>,
    reserved_addresses: Vec<ReservedAddress>,
}

impl Shown {
    #[allow(clippy::too_many_arguments)]
    fn of(
        state: &state::State,
        seen: &[SeenDevice],
        infrastructure: &[SeenInfrastructure],
        ports: Option<&Ports>,
        checks: &Checks,
        online: &Online,
        readings: &Readings,
        handed: &derive::HandedOver,
        now: Option<&Zoned>,
        adoptions: &Adoptions,
        catalog: &adoption::Catalog,
        wifi_refused: Option<&str>,
        speed: &derive::SpeedTests,
    ) -> Shown {
        let wiring = derive::wiring(state, seen, infrastructure, ports, readings, catalog);
        // A switch heard on a box port by its LLDP or its tagged frames is on the network, though it
        // answers at no address (#207). One at an address is reachable only while the HAL sees it
        // answer there: a unit that no longer does is offline, whatever it still sends (#284).
        let mut reachable = online.clone();
        if let Some(ports) = ports {
            let at_an_address: BTreeSet<&str> =
                infrastructure.iter().filter(|i| i.ip_address.is_some()).map(|i| i.hardware_address.as_str()).collect();
            reachable.extend(ports.heard_on_ports().into_iter().filter(|a| !at_an_address.contains(a.as_str())));
            // The factory relay sees the reply in its own network namespace.
            // It proves reachability even without a neighbour on the LAN.
            reachable.extend(adoptions.at_factory.keys().cloned());
        }
        let mut items =
            derive::infrastructure(state, infrastructure, checks, &reachable, &wiring, ports.is_some(), catalog);
        let tagged: std::collections::BTreeSet<String> = ports
            .map(|p| p.dropped.iter().map(|d| d.hardware_address.to_ascii_lowercase()).collect())
            .unwrap_or_default();
        let plan = derive::plan(state, infrastructure, &wiring, catalog, &adoptions.failed_switches(), wifi_refused);
        adoption::annotate(&mut items, state, adoptions, &tagged, &wiring, &plan, catalog);
        let firmware = |(id, reading): (&InfrastructureId, &crate::readings::ItemReading)| {
            Some((id.clone(), reading.firmware.clone()?))
        };
        let firmware = readings.items.iter().filter_map(firmware).collect();
        crate::device_firmware::annotate(&mut items, state, adoptions, catalog, &firmware);
        // The plan, the adoption and the firmware go by the wiring; what clients see of who is where also has
        // the switches gone silent where they were.
        let drawn = derive::drawn_wiring(state, seen, infrastructure, ports, readings, catalog);
        derive::redraw(&mut items, state, infrastructure, &reachable, &drawn);
        let mut devices = derive::devices(state, seen, online, &drawn, handed, now);
        // Another DHCP server on the LAN (#318), or on a VLAN the appliance uses (#319), before
        // Activate carries the warning itself.
        let on_vlans = derive::servers_on_vlans(state, ports).into_iter().map(|s| s.hardware_address);
        let on_the_lan = derive::servers_on_the_lan(state, ports);
        let servers: BTreeSet<String> = on_the_lan.into_iter().filter_map(|(_, a)| a).chain(on_vlans).collect();
        let serves = |address: &String| servers.contains(&address.to_ascii_lowercase());
        for item in &mut items {
            item.status.dhcp_server = item.status.hardware_address.as_ref().is_some_and(serves);
            if item.status.dhcp_server
                && !state.infrastructure.contains_key(&item.id)
                && let Some(unit) = infrastructure.iter().find(|unit| unit.id == item.id && unit.name.is_none())
            {
                item.spec.name = adoption::default_name_with("Router", &unit.hardware_address);
            }
        }
        // A device still at an address another DHCP server gave it, once the box serves its own
        // range again (#321).
        let old = derive::old_ip_subnets(state, ports);
        let on_an_old_ip = |device: &Device| {
            let address = device.status.ip_address.as_deref().and_then(|a| a.parse::<std::net::Ipv4Addr>().ok());
            device.status.online && address.is_some_and(|a| old.iter().any(|subnet| subnet.contains(a)))
        };
        for device in &mut devices {
            device.status.dhcp_server = device.status.hardware_addresses.iter().any(serves);
            device.status.old_ip = on_an_old_ip(device);
        }
        let speed_tests = derive::speed_tests(state, ports, &items, &wiring, catalog, speed);
        let (links, anomalies) = (derive::links(&drawn), derive::anomalies(&plan));
        let reserved_addresses = derive::reserved_addresses(state, seen);
        Shown { devices, infrastructure: items, links, anomalies, speed_tests, reserved_addresses }
    }

    /// What clients must hear for what changed from `self` to `now`: each device and item of
    /// infrastructure that isn't as it was, or all of them when one is gone, so that clients drop
    /// it; and every link when any isn't as it was, as every anomaly, every speed test and every reserved address.
    fn changes(&self, now: Shown) -> Vec<Changed> {
        log::wiring(self, &now);
        log::overdue(self, &now);
        let mut changed = Vec::new();
        if self.devices.iter().any(|d| !now.devices.iter().any(|n| n.id == d.id)) {
            changed.push(Changed::Devices(now.devices));
        } else {
            changed.extend(now.devices.into_iter().filter(|d| !self.devices.contains(d)).map(Changed::Device));
        }
        if self.infrastructure.iter().any(|i| !now.infrastructure.iter().any(|n| n.id == i.id)) {
            changed.push(Changed::Infrastructures(now.infrastructure));
        } else {
            changed.extend(
                now.infrastructure
                    .into_iter()
                    .filter(|i| !self.infrastructure.contains(i))
                    .map(Changed::Infrastructure),
            );
        }
        if self.links != now.links {
            changed.push(Changed::Links(now.links));
        }
        if self.anomalies != now.anomalies {
            changed.push(Changed::Anomalies(now.anomalies));
        }
        if self.speed_tests != now.speed_tests {
            changed.push(Changed::SpeedTests(now.speed_tests));
        }
        if self.reserved_addresses != now.reserved_addresses {
            changed.push(Changed::ReservedAddresses(now.reserved_addresses));
        }
        changed
    }
}

/// `state`, an earlier one or a file's, as it is put in place of `current` by a rollback, a revert or a
/// restore: with what the appliance keeps of `current` whatever `state` says, and what `state` is too
/// old to have. The household's Wi-Fi is kept so too: once it is in it stays, and an activated
/// appliance with none would have no Wi-Fi to serve (#486).
fn kept_from(state: state::State, current: &state::State) -> state::State {
    let state = group_addressing::kept_from(state, current);
    let state = radius::kept_from(state, current);
    let state = community::kept_from(state, current);
    let mut state = adoption::kept_from(state, current);
    state.wifi = state.wifi.or_else(|| current.wifi.clone());
    state
}

/// Refuses what can't be done while no HAL is connected. `what` ends the message, after "so": "it
/// can't be activated".
fn no_hal(what: &str) -> Refusal {
    Refusal::invalid(
        "no_hal",
        format!("The appliance can't reach its hardware right now, so {what}. Try again in a moment."),
    )
}

/// What the HAL is handed: every area's desired state, and the devices, the wiring and the switches
/// and access points that do RADIUS, which say what follows a device's move ([`moves::bounces`]).
struct Handing<'a> {
    desired: Desired,
    devices: Vec<SeenDevice>,
    wiring: Wiring,
    radius: moves::DoingRadius,
    /// Where each device is served from, as the log names it, and whether the appliance is activated.
    placed: (BTreeMap<DeviceId, log::Placed>, bool),
    /// Each device that holds an address from another subnet than the one it is served from.
    holding: BTreeMap<DeviceId, log::Holding>,
    /// When each such device was handed over, which the hand-over notes ([`note_handed_over`]).
    handed_over: &'a Mutex<derive::HandedOver>,
    /// The engine, which keeps how the box's own radio took its Wi-Fi ([`Engine::wifi_applied`]).
    engine: &'a Engine,
}

/// Hands the HAL each area whose desired state differs from what it was last handed. Networks go
/// first of the areas, since the others are about the networks they name.
///
/// A device moved to another group subnet (to another group, or with its group to a new subnet) gets
/// what [`moves::bounces`] picks, after every area, so the device finds its new group's rules, VLAN
/// and subnet in place when it asks again: alone on one of the box's ports, that port's link drops
/// for a moment; on a reported switch or access point that does RADIUS, it gets a RADIUS Disconnect
/// there. A bounce the HAL refuses is only logged: the device follows at its next renewal all the
/// same.
///
/// The alarm goes before them all. Should an area fail, the HAL still wakes the core when the alarm
/// goes off, and since nothing counts as handed after a failure, every area is handed again then.
/// (The HAL's reading arrives on the observation stream, which the engine follows one observation
/// at a time under the connection lock, so an alarm that goes off at once is handled after this.)
async fn hand_over(conn: &mut HalConnection, handing: Handing<'_>) -> Result<(), HalError> {
    let Handing { desired, devices, wiring, radius: doing_radius, placed, holding, handed_over, engine } = handing;
    let Some(hal) = conn.hal.clone() else {
        return Ok(());
    };
    let was = conn.handed.take();
    let was = was.as_ref();
    // Every area by name, so that an area added to `Desired` doesn't compile until it is handed over.
    let Desired {
        onboard,
        wifi,
        setup_wifi,
        wifi_on_screen,
        wifi_on_router,
        alarm,
        networks,
        name_filters,
        reachability,
        rate_limits,
        internet_off,
        radius,
        dhcp,
    } = &desired;
    if was.map(|was| &was.alarm) != Some(alarm) {
        hal.apply_alarm(alarm.clone()).await?;
    }
    if was.map(|was| &was.networks) != Some(networks) {
        hal.apply_networks(networks.clone()).await?;
    }
    // Before the reachability, which opens the box to its devices: none is ever answered without them.
    if was.map(|was| &was.name_filters) != Some(name_filters) || engine.name_filters_due() {
        engine.name_filters_taken(name_filters, hal.apply_name_filters(name_filters.filters.clone()).await)?;
    }
    if was.map(|was| &was.reachability) != Some(reachability) {
        hal.apply_reachability(reachability.clone()).await?;
    }
    if was.map(|was| &was.rate_limits) != Some(rate_limits) {
        hal.apply_rate_limits(rate_limits.clone()).await?;
    }
    if was.map(|was| &was.internet_off) != Some(internet_off) {
        hal.apply_internet_off(internet_off.clone()).await?;
    }
    // Before the DHCP area, so a device that moved finds its new VLAN answered when it asks again.
    if was.map(|was| &was.radius) != Some(radius) {
        hal.apply_radius(radius.clone()).await?;
    }
    if was.map(|was| &was.dhcp) != Some(dhcp) {
        hal.apply_dhcp(dhcp.clone()).await?;
    }
    let now = engine.now().map(|now| now.timestamp());
    let again = conn.wifi_refused_at.zip(now).is_some_and(|(at, now)| now.duration_since(at).abs() >= WIFI_AGAIN_AFTER);
    let changed = again
        || was.is_none_or(|old| {
            old.onboard != *onboard
                || old.wifi != *wifi
                || old.setup_wifi != *setup_wifi
                || old.wifi_on_screen != *wifi_on_screen
                || old.wifi_on_router != *wifi_on_router
        });
    // The box's screen shows the household's Wi-Fi whatever serves it (#359): on a box with no radio
    // of its own, the HAL is handed it for the screen alone, and when it goes, to take it off.
    let for_the_screen = wifi.is_some() || was.is_some_and(|old| old.wifi.is_some());
    // To the HAL no name is the setup Wi-Fi, so an activated appliance never hands it that (#486).
    let named = wifi.is_some() || *setup_wifi;
    if changed && named && (*onboard || for_the_screen) {
        // The household's Wi-Fi with the country the owner said the box is in; the setup Wi-Fi with none.
        // Either with whether the box's screen shows it, and whether the radio serves it.
        let (name, password, country) = match wifi {
            Some(w) => (Some(w.name.clone()), Some(w.password.clone()), w.country.clone()),
            None => (None, None, None),
        };
        let applied = hal.apply_wifi(name, password, country, *wifi_on_screen, *wifi_on_router).await;
        if *onboard {
            engine.wifi_applied(applied.as_ref().map(|_| ()));
        }
        // What the radio refuses is an anomaly, and holds up a change to the Wi-Fi alone
        // ([`Engine::ready_for_probe`]): every other area is handed all the same. With no radio to serve it,
        // the HAL refuses the Wi-Fi itself: no fault, the screen shows it.
        conn.wifi_refused_at = match applied {
            Err(HalError::Unreachable(e)) => return Err(HalError::Unreachable(e)),
            Err(HalError::Failed(_)) if *onboard => now,
            _ => None,
        };
    }
    // Logged only compared with a hand-over to this HAL: a first one is where everyone is served from.
    if let (Some(_), Some(before)) = (was, &conn.placed) {
        let whys = log::served((&before.0, before.1), (&placed.0, placed.1));
        conn.why_moved.extend(whys);
    }
    // Handed over now, though: whatever the HAL had, a device served from another subnet than at the
    // last hand-over is served from it from now on.
    let moved = conn.placed.as_ref().map(|(before, _)| log::moved(before, &placed.0));
    note_handed_over(hal.as_ref(), handed_over, &holding, moved.as_ref()).await;
    conn.placed = Some(placed);
    fn serving(desired: &Desired) -> moves::Serving<'_> {
        moves::Serving { networks: &desired.networks, dhcp: &desired.dhcp }
    }
    let moved = was
        .map(|was| moves::bounces(serving(was), serving(&desired), &devices, &wiring, &doing_radius))
        .unwrap_or_default();
    let sharing = &desired.reachability.sharing;
    conn.off_wifi.retain(|address| sharing.contains(address));
    let mut shares = Vec::new();
    for address in sharing.iter().filter(|address| !conn.off_wifi.contains(*address)).cloned().collect::<Vec<_>>() {
        // Where it is may be heard later than that it shares.
        let bounces = moves::off_wifi(&address, &devices, &wiring, &doing_radius);
        if !bounces.is_empty() {
            conn.off_wifi.insert(address);
        }
        shares.extend(bounces);
    }
    let moved = moved.into_iter().map(|bounce| (bounce, "moved to another group subnet"));
    let shares = shares.into_iter().map(|bounce| (bounce, "gives the home its internet"));
    for (bounce, why) in moved.chain(shares) {
        match bounce {
            Bounce::Port(port) => {
                tracing::info!("a device alone on port {port} {why}: bouncing the port");
                if let Err(e) = hal.bounce_port(port).await {
                    tracing::warn!("the HAL didn't bounce port {port}; the device follows at its next renewal: {e}");
                }
            }
            Bounce::Radius { client, hardware_address } => {
                tracing::info!(
                    "{hardware_address} on the switch or access point at {client} {why}: a RADIUS Disconnect"
                );
                if let Err(e) = hal.radius_disconnect(client.clone(), hardware_address.clone()).await {
                    tracing::warn!(
                        "the HAL didn't send {client} a RADIUS Disconnect for {hardware_address}; it follows at its next renewal: {e}"
                    );
                }
            }
            Bounce::Wifi { hardware_address } => {
                tracing::info!("{hardware_address} on the box's own Wi-Fi {why}: taking it off the Wi-Fi");
                if let Err(e) = hal.drop_from_wifi(hardware_address.clone()).await {
                    tracing::warn!(
                        "the HAL didn't take {hardware_address} off the box's Wi-Fi; it follows at its next renewal: {e}"
                    );
                }
            }
        }
    }
    conn.handed = Some(desired);
    Ok(())
}

/// Notes when each device in `holding` (it holds an address from another subnet than the one it is
/// served from) was handed over there (#200): now, by the HAL's clock, for each this hand-over
/// serves from another subnet than the last one did, or that is new since (`moved`, `None` before
/// the first hand-over since the core started), and for each not noted yet. Of one not noted yet the
/// core can't tell when it was handed over (it started since, or the HAL connected again while it
/// was moved), so it counts from now, which can only warn late, never falsely, and says so. One that
/// holds no such address any more is forgotten. A clock that can't be read notes none, with a
/// warning: until it is noted, a device is never overdue.
async fn note_handed_over(
    hal: &dyn Hal,
    handed_over: &Mutex<derive::HandedOver>,
    holding: &BTreeMap<DeviceId, log::Holding>,
    moved: Option<&BTreeSet<DeviceId>>,
) {
    let (moved, unknown): (Vec<&DeviceId>, Vec<&DeviceId>) = {
        let mut handed = lock(handed_over);
        handed.retain(|id, _| holding.contains_key(id));
        let moved: Vec<&DeviceId> = holding.keys().filter(|id| moved.is_some_and(|m| m.contains(*id))).collect();
        let unknown = holding.keys().filter(|id| !moved.contains(id) && !handed.contains_key(*id)).collect();
        (moved, unknown)
    };
    if moved.is_empty() && unknown.is_empty() {
        return;
    }
    let now = match hal.now().await {
        Ok(reading) => reading.now.0,
        Err(e) => {
            tracing::warn!("the HAL's clock couldn't be read, so when devices were handed over isn't noted: {e}");
            return;
        }
    };
    log::cant_tell(&unknown.iter().filter_map(|id| holding.get(*id)).collect::<Vec<_>>());
    let mut handed = lock(handed_over);
    for id in moved.into_iter().chain(unknown) {
        handed.insert(id.clone(), now);
    }
}

/// `mutex`, locked: every change to what it guards is one whole call, so a poisoned lock is still safe
/// to use.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Hands the HAL the areas a saved change made differ. The change is saved, which is what the
/// client asked for, so a HAL that can't take it now only gets a warning: it gets every area again
/// when it reconnects.
async fn hand_over_saved(conn: &mut HalConnection, handing: Handing<'_>) {
    if let Err(e) = hand_over(conn, handing).await {
        tracing::warn!("the HAL didn't take the change yet: {e}");
    }
}
