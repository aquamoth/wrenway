//! The mock HAL: a stand-in for the HAL inside the core's unit tests. It answers each call and
//! records it, so a test can check what the core handed the HAL.
//!
//! A test drives it: [`MockHal::set_time`] sets its clock quietly, [`MockHal::set_since_boot`] how
//! long ago its box booted (an hour, until a test says),
//! [`MockHal::jump_to`] moves its clock and says so, as a HAL does when its clock jumps or reaches
//! the alarm, [`MockHal::report`] puts an observation (a drift, say) on its stream (the latest
//! `heard` reported is what [`Hal::heard_now`] answers),
//! [`MockHal::set_contract_version`] makes it a HAL of another contract version,
//! [`MockHal::set_ports`] gives its box other ports, [`MockHal::set_traffic`] has one of them carry
//! traffic, which its byte counters ([`Hal::port_counters`]) rise by, [`MockHal::set_device_counters`] says what each device's byte counts are, [`MockHal::carry`] what one carried to and from a server, [`MockHal::set_radio`] a radio of its own, [`MockHal::set_refusing_wifi`] makes that radio refuse the household's Wi-Fi, [`MockHal::set_refusing_name_filters`] makes it refuse the name filters, [`MockHal::set_live`] makes it run live, [`MockHal::set_card`] says its card couldn't take its layout, [`MockHal::set_plugins`] whether it runs plugins, [`MockHal::set_disks`] gives it disks to list then,
//! [`MockHal::pull_media`] pulls the install media, which ends an install (it streams every phase
//! at once, then waits for that),
//! [`MockHal::set_firmware`] says what the box runs and what its sticks hold, which an upgrade and
//! going back are checked against as a HAL checks them; an upgrade streams 10 and 40 percent at once,
//! then waits for [`MockHal::finish_upgrade`], which streams 100 and ends it, as the box restarts,
//! [`MockHal::set_internet_speed`] and [`MockHal::set_node_speed`] say what a speed test measures, and
//! [`MockHal::let_speed_tests_finish`] whether one gets to its end,
//! [`MockHal::end_observations`] ends every observation stream open now, as a HAL does when an
//! observer fell behind,
//! [`MockHal::set_factory`] puts devices at a factory address, which [`Hal::probe_factory`] then
//! finds, and [`MockHal::set_relay`] says where the relay to one of them is (a socket named after it,
//! unless a test says),
//! [`MockHal::set_failing`] makes it fail every area it is handed and every system call (factory
//! reset, power off, reboot, going back; an install fails after it started erasing, an upgrade at 10
//! percent), and
//! [`MockHal::set_panicking`] makes it panic on each, as a HAL with a bug.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use futures_util::{StreamExt, stream::BoxStream};
use tokio::sync::broadcast;

use crate::{
    Alarm, CONTRACT_VERSION, CardProblem, ClockReading, DeviceCounters, Dhcp, Disk, FactoryAnswer, Firmware, Hal,
    HalError, Handshake, Heard, InstallPhase, InternetOff, NameFilters, Networks, Observation, OtherState, Plugins,
    PortCounters, Radius, RateLimits, Reachability, Relay, ServerCounters, SpeedPhase, SpeedProgress, UpgradeFile,
    UpgradeProgress,
};

/// The box the mock HAL says it is, unless a test sets another (`set_box_id`).
pub const MOCK_BOX: &str = "0123456789abcdef0123456789abcdef";

/// The box's model, as the mock HAL names it, unless a test sets another (`set_model`).
pub const MOCK_MODEL: &str = "Example Box";

/// One call the core made, as the mock recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Handshake,
    Now,
    Observe,
    HeardNow,
    ApplyNetworks(Networks),
    /// The Wi-Fi handed to the box's own radio: the household's name (none for the setup Wi-Fi), and
    /// the country it was handed with, whether the screen shows it, and whether the radio serves it.
    ApplyWifi(Option<String>, Option<String>, bool, bool),
    ApplyReachability(Reachability),
    ApplyRateLimits(RateLimits),
    ApplyDhcp(Dhcp),
    BouncePort(u32),
    DropFromWifi(String),
    PortCounters,
    DeviceCounters,
    ServerCounters,
    ApplyInternetOff(InternetOff),
    ApplyNameFilters(NameFilters),
    ApplyRadius(Radius),
    ApplyPlugins(Plugins),
    SavePluginData {
        id: String,
        file: String,
    },
    RestorePluginData {
        id: String,
        file: String,
    },
    RadiusDisconnect {
        client: String,
        hardware_address: String,
    },
    ProbeFactory(String),
    Relay {
        hardware_address: String,
        address: String,
        port: u16,
    },
    ApplyAlarm(Alarm),
    FactoryReset,
    PowerOff,
    Reboot,
    Disks,
    Install {
        disk: String,
        carry: String,
    },
    Firmware,
    Upgrade {
        file: String,
    },
    GoBack,
    CancelUpgrade,
    InternetSpeed,
    NodeSpeed {
        address: String,
        port: u16,
        upload: bool,
    },
}

#[derive(Debug)]
pub struct MockHal {
    inner: Mutex<Inner>,
    live: broadcast::Sender<Observation>,
    /// Whether the install media were pulled, which ends an install: the box restarts.
    media_out: tokio::sync::watch::Sender<bool>,
    /// How the last upgrade ended: written whole (`Some(true)`), and the box restarts, or cancelled
    /// (`Some(false)`); `None` while one writes. None has run yet: as written.
    upgrade_written: tokio::sync::watch::Sender<Option<bool>>,
    /// How far a speed test may go ([`MockHal::let_speed_tests_finish`]).
    speed_goes: tokio::sync::watch::Sender<bool>,
    /// How many speed tests run now: those whose stream nobody dropped.
    speed_running: Arc<std::sync::atomic::AtomicUsize>,
    /// Bumped to end every observation stream open then.
    ended: tokio::sync::watch::Sender<u64>,
}

/// One port's byte counters: what they were `since`, and the bits per second each rises by;
/// received first, then sent.
#[derive(Debug, Clone, Copy)]
struct Counting {
    since: tokio::time::Instant,
    at: [u64; 2],
    bps: [u64; 2],
}

impl Counting {
    fn now(&self) -> [u64; 2] {
        let nanos = self.since.elapsed().as_nanos();
        let grown = |at: u64, bps: u64| at + u64::try_from(u128::from(bps) * nanos / 8_000_000_000).unwrap_or(0);
        [grown(self.at[0], self.bps[0]), grown(self.at[1], self.bps[1])]
    }
}

/// Who keeps the plugins' data for the mock ([`MockHal::keeps_plugin_data`]).
pub trait PluginData: Send + Sync {
    fn save(&self, id: &str, file: &std::path::Path) -> Result<(), String>;
    fn restore(&self, id: &str, file: &std::path::Path) -> Result<(), String>;
}

impl std::fmt::Debug for dyn PluginData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PluginData")
    }
}

#[derive(Debug)]
struct Inner {
    contract_version: u32,
    /// The ports of the box, as the handshake names them.
    ports: Vec<u32>,
    /// What each port's byte counters were when its traffic was last set, and the traffic it carries
    /// since ([`MockHal::set_traffic`]); a port not in it counts nothing.
    counters: BTreeMap<u32, Counting>,
    /// What each device's byte counts are ([`MockHal::set_device_counters`]).
    device_counters: Vec<DeviceCounters>,
    /// What each device carried to and from each server since that was last asked ([`MockHal::carry`]).
    server_counters: Vec<ServerCounters>,
    /// Whether the box has a radio of its own that can be an access point, and whether that radio can
    /// serve the setup Wi-Fi's two networks at once, as the handshake says.
    radio: (bool, bool),
    /// Whether the box has a Wi-Fi card that can't serve a Wi-Fi, as the handshake says.
    radio_unusable: bool,
    /// What the radio says when it refuses the household's Wi-Fi, while it does
    /// ([`MockHal::set_refusing_wifi`]).
    refusing_wifi: Option<String>,
    /// Which box it is, as the handshake names it.
    box_id: String,
    model: String,
    /// Whether the handshake says the box runs live.
    live: bool,
    /// Why the card the box runs from couldn't take its layout, as the handshake says.
    card: Option<CardProblem>,
    /// Whether the handshake says the box runs plugins.
    plugins: bool,
    plugin_data: Option<Arc<dyn PluginData>>,
    disks: Vec<Disk>,
    /// What the box runs and what its sticks hold ([`MockHal::set_firmware`]).
    firmware: Firmware,
    /// What a speed test of the internet measures ([`MockHal::set_internet_speed`]): each done phase.
    internet_speed: Result<[SpeedProgress; 3], String>,
    /// What a node's measures, down and up, by its address ([`MockHal::set_node_speed`]).
    node_speeds: BTreeMap<String, Result<(u64, u64), String>>,
    now: jiff::Timestamp,
    /// How long ago the box booted, as its clock readings say.
    since_boot: jiff::SignedDuration,
    /// Which boot it is, likewise.
    boot: String,
    calls: Vec<Call>,
    /// What the HAL says when it refuses the name filters, while it does.
    refusing_name_filters: Option<String>,
    /// Whether every `apply_*` call fails.
    failing: bool,
    /// Whether every `apply_*` call panics.
    panicking: bool,
    /// Everything reported so far: a new observer gets these first, as from a real HAL.
    reported: Vec<Observation>,
    /// The devices at each factory address ([`MockHal::set_factory`]), which a probe finds.
    factory: BTreeMap<String, Vec<FactoryAnswer>>,
    /// The latest probe of each factory address: what it found, which a relay goes by.
    probed: BTreeMap<String, Vec<FactoryAnswer>>,
    /// Where each relay is, by hardware address, address and port, where a test said
    /// ([`MockHal::set_relay`]).
    relays: BTreeMap<(String, String, u16), Relay>,
}

/// What each phase of an internet speed test measured.
fn speeds(delay_us: u32, down: u64, up: u64) -> [SpeedProgress; 3] {
    let measured = SpeedProgress::measured;
    [SpeedProgress::delay(delay_us), measured(SpeedPhase::Download, down), measured(SpeedPhase::Upload, up)]
}

impl MockHal {
    /// A mock of the current contract version, on a box with four ports (1 to 4, as the hardware
    /// simulator's), whose clock stands at 2030-01-01T00:00:00Z until a test moves it.
    pub fn new() -> Arc<Self> {
        Arc::new(MockHal {
            inner: Mutex::new(Inner {
                contract_version: CONTRACT_VERSION,
                ports: vec![1, 2, 3, 4],
                counters: BTreeMap::new(),
                device_counters: vec![],
                server_counters: vec![],
                radio: (false, false),
                radio_unusable: false,
                refusing_wifi: None,
                box_id: MOCK_BOX.into(),
                model: MOCK_MODEL.into(),
                live: false,
                card: None,
                plugins: true,
                plugin_data: None,
                disks: Vec::new(),
                firmware: Firmware::default(),
                internet_speed: Ok(speeds(9_000, 250_000_000, 100_000_000)),
                node_speeds: BTreeMap::new(),
                now: "2030-01-01T00:00:00Z".parse().expect("a valid timestamp"),
                since_boot: jiff::SignedDuration::from_hours(1),
                boot: "the first".into(),
                calls: Vec::new(),
                refusing_name_filters: None,
                failing: false,
                panicking: false,
                reported: Vec::new(),
                factory: BTreeMap::new(),
                probed: BTreeMap::new(),
                relays: BTreeMap::new(),
            }),
            live: broadcast::channel(64).0,
            media_out: tokio::sync::watch::channel(false).0,
            upgrade_written: tokio::sync::watch::channel(Some(true)).0,
            speed_goes: tokio::sync::watch::channel(true).0,
            speed_running: Arc::default(),
            ended: tokio::sync::watch::channel(0).0,
        })
    }

    pub fn set_contract_version(&self, version: u32) {
        self.lock().contract_version = version;
    }

    /// Which box it is, as the handshake names it from now on: another box.
    pub fn set_box_id(&self, box_id: &str) {
        self.lock().box_id = box_id.into();
    }

    /// The box's model, as the handshake names it from now on.
    pub fn set_model(&self, model: &str) {
        self.lock().model = model.into();
    }

    /// The ports of the box, as the handshake names them from now on.
    pub fn set_ports(&self, ports: Vec<u32>) {
        self.lock().ports = ports;
    }

    /// The box's own radio, as the handshake says from now on: whether it has one that can be an access
    /// point (`radio`), and whether that one can serve the setup Wi-Fi's two networks at once
    /// (`setup_radio`). One that can is a capable radio: it has fast handover and a channel survey. A
    /// Raspberry Pi's is `(true, false)`: one network at a time, with neither.
    pub fn set_radio(&self, radio: bool, setup_radio: bool) {
        self.lock().radio = (radio, setup_radio);
    }

    /// Whether the box has a Wi-Fi card that can't serve a Wi-Fi, as the handshake says from now on.
    pub fn set_radio_unusable(&self, unusable: bool) {
        self.lock().radio_unusable = unusable;
    }

    /// Makes the radio refuse the household's Wi-Fi from now on, saying `refused`, or take it again
    /// (`None`). The setup Wi-Fi it still takes.
    pub fn set_refusing_wifi(&self, refused: Option<&str>) {
        self.lock().refusing_wifi = refused.map(Into::into);
    }

    /// Whether the box runs live, as the handshake says from now on: from install media, its state
    /// in memory.
    pub fn set_live(&self, live: bool) {
        self.lock().live = live;
    }

    /// What the plugins keep is `keeper`'s to save and to put back. Until then they keep nothing.
    pub fn keeps_plugin_data(&self, keeper: Arc<dyn PluginData>) {
        self.lock().plugin_data = Some(keeper);
    }

    /// Whether the box runs plugins, as the handshake says from now on: it does unless told.
    pub fn set_plugins(&self, plugins: bool) {
        self.lock().plugins = plugins;
    }

    /// Why the card the box runs from couldn't take its `/var` and its second slot, as the
    /// handshake says from now on.
    pub fn set_card(&self, card: Option<CardProblem>) {
        self.lock().card = card;
    }

    /// The disks it lists while it runs live.
    pub fn set_disks(&self, disks: Vec<Disk>) {
        self.lock().disks = disks;
    }

    /// The install media are pulled: an install waiting for it ends, as the box restarts.
    pub fn pull_media(&self) {
        self.media_out.send_replace(true);
    }

    /// What each device sent to and received from the internet, as [`Hal::device_counters`] tells it.
    pub fn set_device_counters(&self, counters: Vec<DeviceCounters>) {
        self.lock().device_counters = counters;
    }

    /// A device carried this to and from a server, as the next [`Hal::server_counters`] tells it, once.
    pub fn carry(&self, carried: ServerCounters) {
        self.lock().server_counters.push(carried);
    }

    /// What the box runs and what the USB sticks plugged in hold, as [`Hal::firmware`] answers it
    /// from now on.
    /// Port `port` receives `in_bps` and sends `out_bps` bits per second from now on: its byte
    /// counters rise by as much, from where they are.
    pub fn set_traffic(&self, port: u32, in_bps: u64, out_bps: u64) {
        let mut inner = self.lock();
        let at = inner.counters.get(&port).map_or([0, 0], Counting::now);
        inner.counters.insert(port, Counting { since: tokio::time::Instant::now(), at, bps: [in_bps, out_bps] });
    }

    pub fn set_firmware(&self, firmware: Firmware) {
        self.lock().firmware = firmware;
    }

    /// The upgrade running writes its last part: it streams 100 percent and ends, as the box restarts
    /// into the new version.
    pub fn finish_upgrade(&self) {
        self.upgrade_written.send_replace(Some(true));
    }

    /// What a speed test of the internet measures from now on: the delay in microseconds, and the
    /// download and the upload in bits a second; or why it fails after its delay.
    pub fn set_internet_speed(&self, speed: Result<(u32, u64, u64), &str>) {
        self.lock().internet_speed = speed.map(|(delay, down, up)| speeds(delay, down, up)).map_err(Into::into);
    }

    /// What a speed test of the node at `address` measures from now on, down and up, in bits a second;
    /// or why it fails. One never told answers nothing.
    pub fn set_node_speed(&self, address: &str, speed: Result<(u64, u64), &str>) {
        self.lock().node_speeds.insert(address.into(), speed.map_err(Into::into));
    }

    /// Whether a speed test goes on to its end, as it does unless told: one that doesn't streams its
    /// first download and then waits, until it is told otherwise or its stream is dropped.
    pub fn let_speed_tests_finish(&self, finish: bool) {
        self.speed_goes.send_replace(finish);
    }

    /// How many speed tests run now: those whose stream nobody dropped.
    pub fn speed_tests_running(&self) -> usize {
        self.speed_running.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Streams `first`, and then `then` once speed tests may finish, counted while it runs. While it
    /// waits it says `waiting` again and again, as a HAL does, so a socket whose core hung up is noticed.
    fn speed_test(
        &self,
        first: Option<SpeedProgress>,
        waiting: SpeedProgress,
        then: Vec<Result<SpeedProgress, HalError>>,
    ) -> BoxStream<'static, Result<SpeedProgress, HalError>> {
        struct Running(Arc<std::sync::atomic::AtomicUsize>);
        impl Drop for Running {
            fn drop(&mut self) {
                self.0.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        self.speed_running.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let running = Running(self.speed_running.clone());
        let goes = self.speed_goes.subscribe();
        let waits = futures_util::stream::unfold((running, goes, false), move |(running, mut goes, said)| async move {
            if said {
                let wait = tokio::time::timeout(std::time::Duration::from_millis(50), goes.wait_for(|go| *go));
                if wait.await.is_ok() {
                    return None;
                }
            }
            Some((Ok(waiting), (running, goes, true)))
        });
        let first = futures_util::stream::iter(first.map(Ok));
        first.chain(waits).chain(futures_util::stream::iter(then)).boxed()
    }

    pub fn set_time(&self, now: jiff::Timestamp) {
        self.lock().now = now;
    }

    /// How long ago the box booted, as every clock reading from now on says. It is set quietly, as
    /// [`MockHal::set_time`] sets the time: [`MockHal::jump_to`] says so.
    pub fn set_since_boot(&self, since_boot: jiff::SignedDuration) {
        self.lock().since_boot = since_boot;
    }

    /// Which boot it is, as every clock reading from now on says, set as quietly.
    pub fn set_boot(&self, boot: &str) {
        self.lock().boot = boot.into();
    }

    /// The clock moves to `now` and the mock says so on the observation stream, as a HAL does when
    /// its clock jumps or reaches the alarm the core set. Only the observers open now hear it: a
    /// reading is about its moment, so a later observer doesn't.
    pub fn jump_to(&self, now: jiff::Timestamp) {
        let mut inner = self.lock();
        inner.now = now;
        let reading = ClockReading::new(now, inner.since_boot).in_boot(&inner.boot);
        let _ = self.live.send(Observation::clock(reading));
    }

    /// The devices at the factory address `address` from now on, which the next probe of it finds.
    pub fn set_factory(&self, address: &str, answers: Vec<FactoryAnswer>) {
        self.lock().factory.insert(address.into(), answers);
    }

    /// `answer` answers for `address` from now on too, beside those that did: one more device there.
    pub fn add_factory(&self, address: &str, answer: FactoryAnswer) {
        let mut inner = self.lock();
        let answers = inner.factory.entry(address.into()).or_default();
        answers.retain(|a| a.hardware_address != answer.hardware_address);
        answers.push(answer);
    }

    /// The device at `hardware_address` no longer answers for `address`; the others there still do.
    pub fn remove_factory(&self, address: &str, hardware_address: &str) {
        if let Some(answers) = self.lock().factory.get_mut(address) {
            answers.retain(|a| !a.hardware_address.eq_ignore_ascii_case(hardware_address));
        }
    }

    /// Where the relay to `address:port` at `hardware_address` is from now on: the address of a
    /// test's own listener, say. Until a test says, it is a socket named after them.
    pub fn set_relay(&self, hardware_address: &str, address: &str, port: u16, relay: Relay) {
        self.lock().relays.insert((hardware_address.to_ascii_lowercase(), address.into(), port), relay);
    }

    /// Makes it refuse the name filters from now on, saying `refused`, or take them again (`None`).
    pub fn set_refusing_name_filters(&self, refused: Option<&str>) {
        self.lock().refusing_name_filters = refused.map(Into::into);
    }

    /// Makes every `apply_*` call fail, as on a HAL whose OS tools said no.
    pub fn set_failing(&self, failing: bool) {
        self.lock().failing = failing;
    }

    /// Makes every `apply_*` call panic, as on a HAL with a bug.
    pub fn set_panicking(&self, panicking: bool) {
        self.lock().panicking = panicking;
    }

    /// Puts an observation on the stream of every current observer, and of every later one, unless
    /// it is about its moment only (a drift, say), which only the current observers hear.
    pub fn report(&self, observation: Observation) {
        let mut inner = self.lock();
        if !observation.is_momentary() {
            // A later observer hears a lease as one held: it wasn't granted just then, nor asked for.
            let mut kept = observation.clone();
            if let Some(lease) = kept.lease.as_mut() {
                lease.granted = None;
                lease.asked_again = false;
            }
            inner.reported.push(kept);
        }
        // Sent under the lock, so that a new observer sees each observation exactly once.
        let _ = self.live.send(observation);
    }

    /// Ends every observation stream open now, as a HAL does when an observer fell behind: the core
    /// observes again. Later streams run on.
    pub fn end_observations(&self) {
        self.ended.send_modify(|n| *n += 1);
    }

    /// How many observation streams are open right now.
    pub fn observers(&self) -> usize {
        self.live.receiver_count()
    }

    /// Every call recorded so far, oldest first.
    pub fn calls(&self) -> Vec<Call> {
        self.lock().calls.clone()
    }

    /// Forgets the calls recorded so far.
    pub fn clear_calls(&self) {
        self.lock().calls.clear();
    }

    /// The last networks area the core handed over, if any.
    pub fn networks(&self) -> Option<Networks> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyNetworks(n) => Some(n.clone()),
            _ => None,
        })
    }

    /// The Wi-Fi the core last handed the box's own radio, if any, by its name: the household's, or
    /// none for the setup Wi-Fi.
    pub fn wifi(&self) -> Option<Option<String>> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyWifi(name, ..) => Some(name.clone()),
            _ => None,
        })
    }

    /// The country the core last handed the box's own radio with its Wi-Fi, if it handed any Wi-Fi:
    /// none for the setup Wi-Fi, and for the household's before the owner answered it.
    pub fn wifi_country(&self) -> Option<Option<String>> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyWifi(_, country, ..) => Some(country.clone()),
            _ => None,
        })
    }

    /// Whether the box's screen shows the Wi-Fi the core last handed the box's own radio, if it
    /// handed any.
    pub fn wifi_on_screen(&self) -> Option<bool> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyWifi(_, _, on_screen, _) => Some(*on_screen),
            _ => None,
        })
    }

    /// Whether the box's own radio is to serve the Wi-Fi the core last handed it, if it handed any.
    pub fn wifi_on_router(&self) -> Option<bool> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyWifi(.., on_router) => Some(*on_router),
            _ => None,
        })
    }

    /// The last reachability area the core handed over, if any.
    pub fn reachability(&self) -> Option<Reachability> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyReachability(r) => Some(r.clone()),
            _ => None,
        })
    }

    /// The last rate limits area the core handed over, if any.
    pub fn rate_limits(&self) -> Option<RateLimits> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyRateLimits(r) => Some(r.clone()),
            _ => None,
        })
    }

    /// The last DHCP area the core handed over, if any.
    pub fn dhcp(&self) -> Option<Dhcp> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyDhcp(d) => Some(d.clone()),
            _ => None,
        })
    }

    /// The last internet off area the core handed over, if any.
    pub fn internet_off(&self) -> Option<InternetOff> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyInternetOff(i) => Some(i.clone()),
            _ => None,
        })
    }

    /// The last name filters area the core handed over, if any.
    pub fn name_filters(&self) -> Option<NameFilters> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyNameFilters(n) => Some(n.clone()),
            _ => None,
        })
    }

    /// The last RADIUS area the core handed over, if any.
    pub fn radius(&self) -> Option<Radius> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyRadius(r) => Some(r.clone()),
            _ => None,
        })
    }

    /// The last plugins area the core handed over, if any.
    pub fn plugins(&self) -> Option<Plugins> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyPlugins(p) => Some(p.clone()),
            _ => None,
        })
    }

    /// The last alarm the core set, if any.
    pub fn alarm(&self) -> Option<Alarm> {
        self.lock().calls.iter().rev().find_map(|c| match c {
            Call::ApplyAlarm(a) => Some(a.clone()),
            _ => None,
        })
    }

    /// Records an `apply_*` call or a system call, which fails (or panics) when the mock was told to.
    fn applied(&self, call: Call) -> Result<(), HalError> {
        let mut inner = self.lock();
        inner.calls.push(call);
        if inner.panicking {
            drop(inner);
            panic!("the mock HAL was told to panic");
        }
        if inner.failing {
            return Err(HalError::Failed("the mock HAL was told to fail".into()));
        }
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().expect("the mock HAL's lock")
    }
}

#[async_trait]
impl Hal for MockHal {
    async fn handshake(&self) -> Result<Handshake, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Handshake);
        Ok(Handshake {
            radio: inner.radio.0,
            radio_unusable: inner.radio_unusable,
            setup_radio: inner.radio.1,
            fast_handover: inner.radio.0 && inner.radio.1,
            channel_survey: inner.radio.0 && inner.radio.1,
            contract_version: inner.contract_version,
            product: "mock HAL".into(),
            ports: inner.ports.clone(),
            box_id: inner.box_id.clone(),
            model: inner.model.clone(),
            live: inner.live,
            card: inner.card,
            plugins: inner.plugins,
        })
    }

    async fn now(&self) -> Result<ClockReading, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Now);
        Ok(ClockReading::new(inner.now, inner.since_boot).in_boot(&inner.boot))
    }

    async fn observe(&self) -> Result<BoxStream<'static, Observation>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Observe);
        let known = futures_util::stream::iter(inner.reported.clone());
        let live = crate::live_until_behind(self.live.subscribe());
        let mut ended = self.ended.subscribe();
        let ending = async move {
            let _ = ended.changed().await;
        };
        Ok(known.chain(live).take_until(ending).boxed())
    }

    /// What the latest `heard` reported says, nobody before one ([`MockHal::report`]).
    async fn heard_now(&self) -> Result<Heard, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::HeardNow);
        let mut heard = inner.reported.iter().rev().find_map(|o| o.heard.clone()).unwrap_or_default();
        heard.phones = inner.reported.iter().rev().find_map(|o| o.mobile.clone()).unwrap_or_default().connections;
        if !heard.phones.is_empty() {
            let upstream = inner.reported.iter().filter_map(|o| o.upstream.clone()).map(|u| (u.port, u));
            heard.upstream = upstream.collect::<std::collections::BTreeMap<_, _>>().into_values().collect();
        }
        Ok(heard)
    }

    async fn apply_wifi(
        &self,
        name: Option<String>,
        _password: Option<String>,
        country: Option<String>,
        on_screen: bool,
        on_router: bool,
    ) -> Result<(), HalError> {
        let refused = name.as_ref().filter(|_| on_router).and_then(|_| self.lock().refusing_wifi.clone());
        self.applied(Call::ApplyWifi(name, country, on_screen, on_router))?;
        refused.map_or(Ok(()), |refused| Err(HalError::Failed(refused)))
    }

    async fn apply_networks(&self, desired: Networks) -> Result<(), HalError> {
        self.applied(Call::ApplyNetworks(desired))
    }

    async fn apply_reachability(&self, desired: Reachability) -> Result<(), HalError> {
        self.applied(Call::ApplyReachability(desired))
    }

    async fn apply_rate_limits(&self, desired: RateLimits) -> Result<(), HalError> {
        self.applied(Call::ApplyRateLimits(desired))
    }

    async fn apply_dhcp(&self, desired: Dhcp) -> Result<(), HalError> {
        self.applied(Call::ApplyDhcp(desired))
    }

    async fn bounce_port(&self, port: u32) -> Result<(), HalError> {
        self.applied(Call::BouncePort(port))
    }

    async fn drop_from_wifi(&self, hardware_address: String) -> Result<(), HalError> {
        self.applied(Call::DropFromWifi(hardware_address))
    }

    /// Every port's, from 0, rising as [`MockHal::set_traffic`] says.
    async fn port_counters(&self) -> Result<Vec<PortCounters>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::PortCounters);
        let counted = |port: u32| {
            let [received_bytes, sent_bytes] = inner.counters.get(&port).map_or([0, 0], Counting::now);
            PortCounters { port, received_bytes, sent_bytes }
        };
        Ok(inner.ports.iter().map(|port| counted(*port)).collect())
    }

    /// What a test set ([`MockHal::set_device_counters`]).
    async fn device_counters(&self) -> Result<Vec<DeviceCounters>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::DeviceCounters);
        Ok(inner.device_counters.clone())
    }

    /// What tests had carried since it was last asked ([`MockHal::carry`]).
    async fn server_counters(&self) -> Result<Vec<ServerCounters>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::ServerCounters);
        Ok(std::mem::take(&mut inner.server_counters))
    }

    async fn apply_internet_off(&self, desired: InternetOff) -> Result<(), HalError> {
        self.applied(Call::ApplyInternetOff(desired))
    }

    async fn apply_name_filters(&self, desired: NameFilters) -> Result<(), HalError> {
        self.applied(Call::ApplyNameFilters(desired))?;
        let refused = self.lock().refusing_name_filters.clone();
        refused.map_or(Ok(()), |refused| Err(HalError::Failed(refused)))
    }

    async fn apply_radius(&self, desired: Radius) -> Result<(), HalError> {
        self.applied(Call::ApplyRadius(desired))
    }

    async fn apply_plugins(&self, desired: Plugins) -> Result<(), HalError> {
        self.applied(Call::ApplyPlugins(desired))
    }

    async fn save_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        self.applied(Call::SavePluginData { id: id.into(), file: file.into() })?;
        let keeper = self.lock().plugin_data.clone();
        keeper.map_or(Ok(()), |keeper| keeper.save(id, file.as_ref())).map_err(HalError::Failed)
    }

    async fn restore_plugin_data(&self, id: &str, file: &str) -> Result<(), HalError> {
        self.applied(Call::RestorePluginData { id: id.into(), file: file.into() })?;
        let keeper = self.lock().plugin_data.clone();
        keeper.map_or(Ok(()), |keeper| keeper.restore(id, file.as_ref())).map_err(HalError::Failed)
    }

    async fn radius_disconnect(&self, client: String, hardware_address: String) -> Result<(), HalError> {
        self.applied(Call::RadiusDisconnect { client, hardware_address })
    }

    /// What [`MockHal::set_factory`] put at `address`, none before it; it fails when the mock was
    /// told to, as a system call does.
    async fn probe_factory(&self, address: String) -> Result<Vec<FactoryAnswer>, HalError> {
        self.applied(Call::ProbeFactory(address.clone()))?;
        let mut inner = self.lock();
        let answers = inner.factory.get(&address).cloned().unwrap_or_default();
        inner.probed.insert(address, answers.clone());
        Ok(answers)
    }

    /// The relay [`MockHal::set_relay`] set, or a socket named after it; refused unless
    /// `hardware_address` answered for `address` in its latest probe, as from any HAL.
    async fn relay(&self, hardware_address: String, address: String, port: u16) -> Result<Relay, HalError> {
        let hardware_address = hardware_address.to_ascii_lowercase();
        self.applied(Call::Relay { hardware_address: hardware_address.clone(), address: address.clone(), port })?;
        let inner = self.lock();
        let answered =
            inner.probed.get(&address).is_some_and(|a| a.iter().any(|a| a.hardware_address == hardware_address));
        if !answered {
            return Err(HalError::Failed(format!(
                "{hardware_address} didn't answer for {address} in the latest probe"
            )));
        }
        let key = (hardware_address, address, port);
        let named = || Relay { socket: Some(format!("relay-{}-{port}.sock", key.0.replace(':', ""))), address: None };
        Ok(inner.relays.get(&key).cloned().unwrap_or_else(named))
    }

    async fn apply_alarm(&self, desired: Alarm) -> Result<(), HalError> {
        self.applied(Call::ApplyAlarm(desired))
    }

    async fn factory_reset(&self) -> Result<(), HalError> {
        self.applied(Call::FactoryReset)
    }

    async fn power_off(&self) -> Result<(), HalError> {
        self.applied(Call::PowerOff)
    }

    async fn reboot(&self) -> Result<(), HalError> {
        self.applied(Call::Reboot)
    }

    async fn disks(&self) -> Result<Vec<Disk>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Disks);
        Ok(if inner.live { inner.disks.clone() } else { vec![] })
    }

    async fn install(
        &self,
        disk: &str,
        carry: &str,
    ) -> Result<BoxStream<'static, Result<InstallPhase, HalError>>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Install { disk: disk.into(), carry: carry.into() });
        if !inner.live {
            return Err(HalError::Failed("not_live: the box doesn't run live".into()));
        }
        if !inner.disks.iter().any(|d| d.id == disk && d.can_take_an_install()) {
            return Err(HalError::Failed(format!("no_such_disk: no disk {disk} can take an install")));
        }
        if inner.failing {
            let failed = Err(HalError::Failed("the mock HAL was told to fail the install".into()));
            return Ok(futures_util::stream::iter([Ok(InstallPhase::Erasing), failed]).boxed());
        }
        let phases = [InstallPhase::Erasing, InstallPhase::Copying, InstallPhase::Finishing, InstallPhase::RemoveMedia];
        let mut media_out = self.media_out.subscribe();
        // Once the media are out, the box restarts: the stream ends.
        let restarts = futures_util::stream::once(async move {
            let _ = media_out.wait_for(|out| *out).await;
        })
        .filter_map(|()| async { None });
        Ok(futures_util::stream::iter(phases.map(Ok)).chain(restarts).boxed())
    }

    async fn firmware(&self) -> Result<Firmware, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Firmware);
        Ok(inner.firmware.clone())
    }

    /// Refused as a HAL refuses it: on a box that isn't upgradeable, while a trial runs, and for a
    /// file no stick holds or the box doesn't take. A file the core fetched, by its path, is taken as
    /// it is.
    async fn upgrade(&self, file: &str) -> Result<BoxStream<'static, Result<UpgradeProgress, HalError>>, HalError> {
        let mut inner = self.lock();
        inner.calls.push(Call::Upgrade { file: file.into() });
        let firmware = &inner.firmware;
        if !firmware.upgradeable {
            return Err(HalError::Failed("not_upgradeable: this box takes no upgrades".into()));
        }
        if firmware.trial {
            return Err(HalError::Failed("trial: the running version is on trial".into()));
        }
        match firmware.files.iter().find(|f| f.id == file) {
            Some(UpgradeFile { name, refused: Some(refused), .. }) => {
                return Err(HalError::Failed(format!("refused: the box doesn't take {name} ({refused:?})")));
            }
            Some(_) => {}
            None if std::path::Path::new(file).is_file() => {}
            None => return Err(HalError::Failed(format!("no_such_file: no stick holds the upgrade file {file}"))),
        }
        let percent = |percent| Ok(UpgradeProgress { percent });
        if inner.failing {
            let failed = Err(HalError::Failed("the mock HAL was told to fail the upgrade".into()));
            return Ok(futures_util::stream::iter([percent(10), failed]).boxed());
        }
        // Each upgrade waits for its own end.
        self.upgrade_written.send_replace(None);
        let mut written = self.upgrade_written.subscribe();
        // Once it is written whole, the box restarts into it: the stream ends. Cancelled, it fails.
        let restarts = futures_util::stream::once(async move {
            match written.wait_for(|end| end.is_some()).await.map(|end| *end) {
                Ok(Some(false)) => Err(HalError::Failed("the upgrade failed: cancelled".into())),
                _ => percent(100),
            }
        });
        Ok(futures_util::stream::iter([percent(10), percent(40)]).chain(restarts).boxed())
    }

    /// Refused with no previous version, but on a trial, where going back is a restart.
    async fn go_back(&self) -> Result<(), HalError> {
        let previous = {
            let inner = self.lock();
            let firmware = &inner.firmware;
            firmware.trial || firmware.other.as_ref().is_some_and(|o| o.state == OtherState::Previous)
        };
        self.applied(Call::GoBack)?;
        if !previous {
            return Err(HalError::Failed("no_previous: there is no previous version".into()));
        }
        Ok(())
    }

    /// Ends the upgrade being written with an error; refused while none is.
    async fn cancel_upgrade(&self) -> Result<(), HalError> {
        self.applied(Call::CancelUpgrade)?;
        let mut cancelled = false;
        self.upgrade_written.send_if_modified(|end| {
            cancelled = end.is_none();
            if cancelled {
                *end = Some(false);
            }
            cancelled
        });
        match cancelled {
            true => Ok(()),
            false => Err(HalError::Failed("not_writing: no upgrade is being written".into())),
        }
    }

    /// Streams what a test told it to ([`MockHal::set_internet_speed`]).
    async fn internet_speed(&self) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let measured = {
            let mut inner = self.lock();
            inner.calls.push(Call::InternetSpeed);
            inner.internet_speed.clone()
        };
        let download = SpeedProgress::running(SpeedPhase::Download, 200_000_000);
        Ok(match measured {
            Ok([delay, down, up]) => self.speed_test(Some(delay), download, vec![Ok(down), Ok(up)]),
            Err(why) => self.speed_test(None, download, vec![Err(HalError::Failed(why))]),
        })
    }

    /// Streams what a test told it to ([`MockHal::set_node_speed`]).
    async fn node_speed(
        &self,
        address: &str,
        port: u16,
        upload: bool,
    ) -> Result<BoxStream<'static, Result<SpeedProgress, HalError>>, HalError> {
        let measured = {
            let mut inner = self.lock();
            inner.calls.push(Call::NodeSpeed { address: address.into(), port, upload });
            inner.node_speeds.get(address).cloned().unwrap_or_else(|| Err("no_answer: nothing answers there".into()))
        };
        let phase = if upload { SpeedPhase::Upload } else { SpeedPhase::Download };
        let end = match measured {
            Ok((down, up)) => Ok(SpeedProgress::measured(phase, if upload { up } else { down })),
            Err(why) => Err(HalError::Failed(why)),
        };
        Ok(self.speed_test(None, SpeedProgress::running(phase, 100_000_000), vec![end]))
    }
}

impl MockHal {
    /// Serves this mock on a real socket, for tests of the socket itself: the core's side calls it
    /// as it would call a HAL program. The server runs on a thread of its own (a zlink server stays
    /// on the thread that runs it) and stops when the returned guard is stopped or dropped. A TCP
    /// endpoint on port 0 takes a free port, which [`Served::endpoint`] tells.
    pub fn serve(self: &Arc<Self>, endpoint: crate::varlink::Endpoint) -> std::io::Result<Served> {
        self.serve_from(Socket::Bind(endpoint))
    }

    /// Serves this mock on a listening Unix socket made elsewhere, as systemd hands a HAL program
    /// its socket ([`crate::varlink::Listener::handed_over`]).
    #[cfg(unix)]
    pub fn serve_handed_over(self: &Arc<Self>, listener: std::os::unix::net::UnixListener) -> std::io::Result<Served> {
        self.serve_from(Socket::HandedOver(listener))
    }

    fn serve_from(self: &Arc<Self>, socket: Socket) -> std::io::Result<Served> {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let hal: Arc<dyn Hal> = self.clone();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
            runtime.block_on(async move {
                let listener = match socket {
                    Socket::Bind(endpoint) => endpoint.bind().await,
                    #[cfg(unix)]
                    Socket::HandedOver(listener) => crate::varlink::Listener::handed_over(listener),
                };
                let server = match listener {
                    Ok(listener) => crate::varlink::HalServer::listen(hal, listener),
                    Err(e) => return ready_tx.send(Err(e)).unwrap_or(()),
                };
                let _ = ready_tx.send(Ok(server.endpoint().clone()));
                let _ = server
                    .run_until(async {
                        let _ = stopped.await;
                    })
                    .await;
            });
        });
        let endpoint = ready_rx.recv().map_err(std::io::Error::other)??;
        Ok(Served { endpoint, stop: Some(stop), thread: Some(thread) })
    }
}

/// Where [`MockHal::serve_from`] serves: an endpoint it binds, or a socket handed over.
enum Socket {
    Bind(crate::varlink::Endpoint),
    #[cfg(unix)]
    HandedOver(std::os::unix::net::UnixListener),
}

/// A mock served on a socket, from [`MockHal::serve`].
#[derive(Debug)]
pub struct Served {
    endpoint: crate::varlink::Endpoint,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Served {
    /// Where it is served.
    pub fn endpoint(&self) -> &crate::varlink::Endpoint {
        &self.endpoint
    }

    /// Stops the server, as when a HAL program goes away: its observation streams end.
    pub fn stop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Presence;

    fn presence(online: bool) -> Observation {
        Observation::presence(if online {
            Presence::online("02:00:00:00:00:01", None)
        } else {
            Presence::offline("02:00:00:00:00:01")
        })
    }

    #[tokio::test]
    async fn an_observer_that_falls_behind_sees_its_stream_end_so_it_observes_again() {
        let mock = MockHal::new();
        let mut stream = mock.observe().await.unwrap();

        // More than the mock keeps for a slow observer, with nobody reading.
        for n in 0..100 {
            mock.report(presence(n % 2 == 0));
        }

        assert_eq!(stream.next().await, None);
    }
}
