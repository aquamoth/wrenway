//! A running core for API tests.
//!
//! A [`TestCore`] is a core with the mock HAL, and a [`Client`] that calls it as one browser
//! would. On a fresh appliance (`TestCore::start`) there is no admin password yet, so the API needs
//! no session. `TestCore::signed_in` saves the password first, so its client holds the session
//! that saving it gave, as the browser that saved it does. `core.anonymous()` is another browser,
//! with no session.
//!
//! Every browser calls from `127.0.0.1`, which no device has, so the core can't tell which device it
//! is using. `core.device_browser(…)` is a device that got a lease at another address of the
//! computer's loopback, and a browser on it: its requests come from that address, so the core tells
//! that it is that device, by the source address, as on a real appliance.
//!
//! It reads over SNMP on a port of its own; `core.answering(…)` puts something at an address of the
//! computer's loopback (`127.0.5.x`) that answers as a switch, an access point or a printer does,
//! and `core.heard_answering()` has the HAL hear each online there, so the core asks it what it is.

use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use reqwest::{Method, header::COOKIE};
use serde_json::{Value, json};
use tokio::net::{TcpSocket, TcpStream};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest},
};
use wrenway_core::{
    api,
    engine::{COUNT_EVERY, DeviceFirmwareTiming, Engine, READ_EVERY},
    factory_reset::Files,
    hal_link,
    plugins::{Source, Timing},
    releases, snapshot,
    snmp::SnmpReader,
    store::{SqliteStore, Store},
    web::certificate::Certificate,
};
use wrenway_fakes::plugins::{Host, Published};
use wrenway_hal::{
    Lease, MOBILE_FROM, MobileConnection, MobileConnections, Observation, Presence, Time, Upstream, UpstreamLease,
    mock::MockHal,
};
use wrenway_snmp::Agent;
pub use wrenway_snmp::{Kind, Neighbour, Port};

/// The Infrastructure network's VLAN, as the appliance picks it while no group has it.
pub const INFRASTRUCTURE_VLAN: u16 = 99;

/// How often the Wi-Fi loop runs here, in place of every 15 s (`WIFI_EVERY`): a failure shows only
/// on its next try (#297).
pub const WIFI_AGAIN: Duration = Duration::from_secs(1);

/// How often an item a page watches is read here, in place of every 3 s (`WATCH_EVERY`, #340).
pub const WATCH_AGAIN: Duration = Duration::from_millis(1500);

/// How long a page's word that it watches an item lasts here, in place of 15 s (`WATCH_LASTS`).
pub const WATCH_FOR: Duration = Duration::from_secs(4);

/// How often the traffic counters are read here while a page watches the traffic, in place of every
/// second (`COUNT_WATCHED_EVERY`, #386).
pub const COUNT_AGAIN: Duration = Duration::from_millis(20);

/// The password the signed-in helpers save.
pub const PASSWORD: &str = "otter-maple-canyon-ember-417";

/// The session cookie's name, as the core sets it.
pub const SESSION_COOKIE: &str = "__Host-wrenway-session";

pub struct TestCore {
    pub mock: Arc<MockHal>,
    /// This core's own browser. `core.get(…)` and the like call the API through it.
    pub client: Client,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// What answers SNMP for it (`answering`), until it stops or `stop_answering`.
    agents: Vec<tokio::task::JoinHandle<()>>,
    /// The agent answering at each address, which the owner sets up by hand (`set_up_by_hand`).
    served: Vec<(String, Agent)>,
    /// What each of them is: its address, kind, hardware address and name.
    answering: Vec<(String, Kind, String, String)>,
    /// The port it reads SNMP on: its own, held on `127.0.0.1` for as long as the core runs, so that
    /// tests running at once, each answering on `127.0.5.x`, never meet.
    snmp_port: std::net::UdpSocket,
    /// The port the core's adoption driver reaches an OpenWrt's ubus on, once `openwrt` set one.
    openwrt_https: u16,
    /// The port the core's adoption driver reaches a Zyxel NWA's SSH on, once `serve_zyxel_nwa` set
    /// one before `openwrt`.
    nwa_ssh: u16,
    /// Where each burst's datagrams go (#221): the fake OpenWrt each device is behind, and its port.
    bursts: Arc<Bursts>,
    /// Where the HAL reports a GS108T once it has its lease: on the LAN untagged (`None`), or on
    /// the VLAN [`TestCore::gs108t_reported_on`] names (#358).
    gs108t_reported_on: Arc<std::sync::Mutex<Option<u16>>>,
    engine: Arc<Engine>,
}

/// How fast everything for plugins goes here, in place of `Timing::REAL`.
pub const PLUGINS_SOON: Timing = Timing {
    ask_every: Duration::from_millis(100),
    ask_eagerly: Duration::from_millis(25),
    trial: Duration::from_millis(400),
    starts_within: Duration::from_millis(800),
    stalled: Duration::from_millis(500),
    again: (Duration::from_millis(100), Duration::from_secs(1)),
    index_every: Duration::from_secs(3600),
};

/// How fast the router follows the releases here, in place of `Timing::REAL`.
pub const RELEASES_SOON: releases::Timing = releases::Timing {
    stalled: Duration::from_millis(500),
    fresh: Duration::ZERO,
    look_every: Duration::from_millis(20),
    again: (Duration::from_millis(50), Duration::from_millis(200)),
};

/// How fast upgrading adopted devices goes in tests ([`TestCore::upgrades_devices`]): their fakes restart in
/// 300 ms.
pub const DEVICES_SOON: DeviceFirmwareTiming = DeviceFirmwareTiming {
    fresh: Duration::ZERO,
    poll: Duration::from_millis(25),
    back_within: Duration::from_secs(3),
    settled: Duration::from_millis(100),
    password_again: Duration::from_millis(25),
    check_within: Duration::from_secs(2),
};

thread_local! {
    /// The clock of the test on this thread, for as long as its runtime runs: whether its time is virtual.
    static VIRTUAL: std::cell::RefCell<std::sync::Weak<AtomicBool>> = const { std::cell::RefCell::new(std::sync::Weak::new()) };
}

/// From a test's first core on its time is virtual: once nothing is left to do, the clock moves on to
/// whatever is waited for next, instead of the test sitting the wait out. Everything of a test runs on its
/// own one thread, the core, the fakes and the browser alike, so nothing left to do means that all of them
/// wait. What runs elsewhere needs [`in_real_time`].
///
/// The kernel hands a packet from one to the other in real time, though, and tokio looks for it only once
/// before it moves the clock. So the clock moves by a millisecond at a time, and each takes some real time
/// too: a second's timeout still leaves an answer some 60 real milliseconds to come.
fn in_virtual_time() {
    if VIRTUAL.with_borrow(std::sync::Weak::upgrade).is_some() {
        return;
    }
    let is_virtual = Arc::new(AtomicBool::new(true));
    VIRTUAL.set(Arc::downgrade(&is_virtual));
    tokio::time::pause();
    tokio::spawn(async move {
        while is_virtual.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(1)).await;
            std::thread::sleep(Duration::from_micros(5));
        }
        // The test goes on in real time, and so does its next core.
        std::future::pending::<()>().await;
    });
}

/// From here on the test's time is real: for what other threads than its own do, and for what reads the
/// computer's own clock.
pub fn in_real_time() {
    if VIRTUAL.with_borrow(std::sync::Weak::upgrade).is_some_and(|it| it.swap(false, Ordering::Relaxed)) {
        tokio::time::resume();
    }
}

/// A box's plugins, and where a core gets them from (`wrenway-fakes`). They outlive a core: another that
/// [`TestCore::takes_plugins`] finds them as the last one left them.
pub struct PluginBox {
    pub published: Published,
    pub host: Arc<Host>,
    /// Where the fetched files go, for a core to empty.
    pub cache: std::path::PathBuf,
    /// The mock HAL that reports them now.
    hal: Arc<std::sync::Mutex<Option<Arc<MockHal>>>>,
    _folder: tempfile::TempDir,
}

impl PluginBox {
    pub fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let published = Published::in_folder(&folder.path().join("published")).unwrap();
        let hal = Arc::new(std::sync::Mutex::new(None::<Arc<MockHal>>));
        let host = Host::new(folder.path().join("box"), published.trust(), {
            let hal = hal.clone();
            move |states| {
                if let Some(hal) = hal.lock().unwrap().as_ref() {
                    hal.report(Observation::plugins(states));
                }
            }
        });
        let cache = folder.path().join("cache");
        PluginBox { published, host: Arc::new(host), cache, hal, _folder: folder }
    }
}

/// A box's host, which keeps the plugins' data for its mock HAL.
struct KeptBy(Arc<Host>);

impl wrenway_hal::mock::PluginData for KeptBy {
    fn save(&self, id: &str, file: &Path) -> Result<(), String> {
        self.0.save_data(id, file)
    }

    fn restore(&self, id: &str, file: &Path) -> Result<(), String> {
        self.0.restore_data(id, file)
    }
}

/// Where a burst's datagrams toward each device's address go, among the fake OpenWrt switches
/// (#221): to the switch it is behind, out of that port, through every switch that one is plugged
/// into.
#[derive(Default)]
pub struct Bursts(std::sync::Mutex<Vec<(std::net::Ipv4Addr, wrenway_fakes::openwrt::OpenWrt, u32)>>);

#[async_trait::async_trait]
impl wrenway_core::locating::Traffic for Bursts {
    async fn send(&self, address: std::net::Ipv4Addr, _hardware_address: &str) {
        let behind = self.0.lock().unwrap().iter().find(|(at, ..)| *at == address).map(|(_, s, p)| (s.clone(), *p));
        if let Some((switch, port)) = behind {
            switch.traffic_toward(port, wrenway_core::locating::POKES);
        }
    }
}

/// Where a core whose lists of names are kept in `folder` fetches them from: a folder beside it, in place of
/// the web.
pub fn lists_beside(folder: &Path) -> std::path::PathBuf {
    folder.with_file_name("lists-on-the-web")
}

impl TestCore {
    /// A fresh appliance: a core connected to a fresh mock HAL, with an in-memory store, serving
    /// on a free port.
    pub async fn start() -> Self {
        Self::with_store(SqliteStore::open_in_memory().unwrap(), None, wrenway_hal::mock::MOCK_BOX, false).await
    }

    /// A fresh appliance on another box than the mock's own, with four ports and no radio: `the_box`
    /// makes the mock HAL that box before the core connects, so its handshake tells of it
    /// (`|hal| hal.set_ports(vec![1])`, a box with one port).
    pub async fn on_box(the_box: impl FnOnce(&MockHal)) -> Self {
        Self::with_box(SqliteStore::open_in_memory().unwrap(), None, the_box).await
    }

    /// A fresh appliance that runs live, from the install stick: its mock HAL says so.
    pub async fn running_live() -> Self {
        Self::with_store(SqliteStore::open_in_memory().unwrap(), None, wrenway_hal::mock::MOCK_BOX, true).await
    }

    /// A core whose store is the file at `db`, with its certificate next to it, as the program keeps
    /// them, and whose factory reset and restore begin there. Start another on the same file to restart
    /// it: it puts a restored configuration in place first, as the program does.
    pub async fn start_on(db: &Path) -> Self {
        Self::start_on_box(db, wrenway_hal::mock::MOCK_BOX).await
    }

    /// [`TestCore::start_on`], on the box whose HAL names it `box_id`: another box than every other
    /// test core's.
    pub async fn start_on_box(db: &Path, box_id: &str) -> Self {
        Self::on_file(db, box_id, false).await
    }

    /// [`TestCore::start_on`], on a box that runs live, from the install stick, so it may be installed:
    /// the snapshot it carries is written next to `db`.
    pub async fn running_live_on(db: &Path) -> Self {
        Self::on_file(db, wrenway_hal::mock::MOCK_BOX, true).await
    }

    async fn on_file(db: &Path, box_id: &str, live: bool) -> Self {
        Self::start_on_with(db, |hal| {
            hal.set_box_id(box_id);
            hal.set_live(live);
        })
        .await
    }

    /// [`TestCore::start_on`], on the box `the_box` makes the mock HAL, as [`TestCore::on_box`].
    pub async fn start_on_with(db: &Path, the_box: impl FnOnce(&MockHal)) -> Self {
        let files = Files::beside(db);
        snapshot::put_in_place(&files).unwrap();
        Certificate::load_or_create(db.parent().unwrap()).unwrap();
        let store = SqliteStore::open(db).unwrap();
        snapshot::put_held_in_place(&files, store.window().unwrap().is_some()).unwrap();
        Self::with_box(store, Some(files), the_box).await
    }

    /// A fresh appliance whose admin password is saved ([`PASSWORD`]), with its client signed in
    /// by the session that saving it gave.
    pub async fn signed_in() -> Self {
        let mut core = Self::start().await;
        let (status, _) = core.client.save_password(PASSWORD).await;
        assert_eq!(status, 201, "saving the password");
        core
    }

    /// A fresh appliance that is activated: its admin password is saved, its client signed in by
    /// that, and Activate has run, so first boot is over and history has revision 1. This is how a
    /// test starts from an appliance in daily use.
    pub async fn activated() -> Self {
        let core = Self::signed_in().await;
        let (status, revision) = core.post("/api/v1/setup/activate", json!({})).await;
        assert_eq!(status, 201, "activating: {revision}");
        core
    }

    async fn with_store(store: SqliteStore, files: Option<Files>, box_id: &str, live: bool) -> Self {
        Self::with_box(store, files, |hal| {
            hal.set_box_id(box_id);
            hal.set_live(live);
        })
        .await
    }

    async fn with_box(store: SqliteStore, files: Option<Files>, the_box: impl FnOnce(&MockHal)) -> Self {
        in_virtual_time();
        let snmp_port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let snmp = SnmpReader::snmp(snmp_port.local_addr().unwrap().port());
        let engine = Engine::with_snmp(store, snmp);
        engine.set_configuration_work_factor(10);
        if let Some(files) = files {
            engine.keeps_usage_in(&files.usage());
            engine.keeps_sites_in(&files.sites());
            engine.keeps_floor_plans_in(&files.floor_plans());
            engine.name_lists_in(&files.name_lists(), Some(&lists_beside(&files.name_lists()))).unwrap();
            engine.erases(files);
        }
        let mock = MockHal::new();
        the_box(&mock);
        let link = tokio::spawn({
            let (engine, mock) = (engine.clone(), mock.clone());
            async move {
                let refused = hal_link::run(engine, mock, Duration::from_millis(10)).await;
                panic!("the mock HAL was refused: {refused}");
            }
        });
        // It reads its switches and access points as the program does.
        let reading = tokio::spawn(engine.clone().keep_reading(READ_EVERY));
        // And reads those a page watches as the program does, more often, its watches lasting less (#340).
        let watching = tokio::spawn(engine.clone().keep_watching(WATCH_AGAIN, WATCH_FOR));
        // And counts the traffic as the program does, more often while a page watches (#386).
        let counting = tokio::spawn(engine.clone().keep_counting(COUNT_EVERY, COUNT_AGAIN, WATCH_FOR));
        // And sets the shared Wi-Fi on its access points as the program does, more often (#297).
        let wifi = tokio::spawn(engine.clone().keep_wifi(WIFI_AGAIN));
        // And sets its adopted switches to the plan as the program does.
        let switches = tokio::spawn(engine.clone().keep_switches());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = api::router(engine.clone());
        let server = tokio::spawn(async move {
            // Else the kernel holds a small message back until the one before is acknowledged, 40 real ms.
            let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| tcp.set_nodelay(true).unwrap());
            axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap()
        });
        // reqwest is built with TLS for the web tests, and has to be told which cryptography to use.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = Client { base, http: reqwest::Client::new(), session: None, from: None };
        let core = TestCore {
            mock,
            client,
            tasks: vec![link, reading, watching, counting, wifi, switches, server],
            agents: vec![],
            served: vec![],
            answering: vec![],
            snmp_port,
            openwrt_https: 0,
            nwa_ssh: 0,
            gs108t_reported_on: Default::default(),
            bursts: Arc::new(Bursts::default()),
            engine,
        };
        eventually("the core to hand the mock HAL its areas", || core.mock.reachability().is_some()).await;
        core
    }

    /// It counts the sites as the program does, more often: a test moves the clock.
    pub fn counts_sites(&mut self) {
        self.tasks.push(tokio::spawn(self.engine.clone().keep_counting_sites(COUNT_AGAIN)));
    }

    /// Plugins come from what `plugins` published, and run on its host, as a box's do: this core's mock
    /// HAL hands it the area and reports what it tells. Every plugin's loop runs as the program has it run,
    /// faster ([`PLUGINS_SOON`]).
    pub async fn takes_plugins(&mut self, plugins: &PluginBox) {
        self.takes_plugins_as(plugins, PLUGINS_SOON).await;
    }

    /// [`TestCore::takes_plugins`], as fast as `timing` says.
    pub async fn takes_plugins_as(&mut self, plugins: &PluginBox, timing: Timing) {
        // Each plugin runs in threads of its own.
        in_real_time();
        let from = plugins.published.folder().to_str().unwrap();
        let source = Source::named(from, wrenway_upgrade_file::Trust::default()).unwrap();
        self.engine.plugins_from(source, plugins.cache.clone(), timing);
        *plugins.hal.lock().unwrap() = Some(self.mock.clone());
        self.mock.keeps_plugin_data(Arc::new(KeptBy(plugins.host.clone())));
        self.mock.report(Observation::plugins(plugins.host.states()));
        let (mock, host) = (self.mock.clone(), plugins.host.clone());
        self.tasks.push(tokio::spawn(async move {
            let mut handed = None;
            loop {
                let now = mock.plugins();
                if now != handed {
                    host.apply(now.clone().expect("an area once handed stays")).unwrap();
                    handed = now;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }));
        self.tasks.push(tokio::spawn(self.engine.clone().keep_plugins()));
    }

    /// New versions of Wrenway come from the folder `releases` has, and the router updates itself at night
    /// as the program has it do, looking more often ([`RELEASES_SOON`]). `cache` is where files are fetched to.
    pub fn follows_releases(&mut self, releases: &wrenway_fakes::releases::Published, cache: &Path) {
        let from = releases.folder().to_str().unwrap();
        let source = releases::Source::named(from, wrenway_upgrade_file::Trust::default()).unwrap();
        self.engine.upgrades_from(source, cache.to_owned(), RELEASES_SOON);
        self.tasks.push(tokio::spawn(self.engine.clone().keep_up_to_date()));
    }

    /// The firmware of adopted devices comes from the folder `makers` has, as the program has it come,
    /// faster ([`DEVICES_SOON`]). `cache` is where files are fetched to.
    pub fn upgrades_devices(&self, makers: &wrenway_fakes::makers::Makers, cache: &Path) {
        let source = wrenway_core::device_firmware::Makers::in_folder(makers.folder(), RELEASES_SOON.stalled).unwrap();
        self.engine.device_firmware_from(source, cache.to_owned(), DEVICES_SOON);
    }

    /// The core stops, as in a power cut: nothing of it goes on.
    pub fn stops(&self) {
        self.tasks.iter().for_each(|task| task.abort());
    }

    /// Whether the core stops to start again within a few seconds, as after a restore: the program then
    /// exits with 4, and its unit starts it again. A test core goes on serving.
    pub async fn starts_again(&self) -> bool {
        tokio::time::timeout(Duration::from_secs(5), self.engine.restore_asked()).await.is_ok()
    }

    /// The core stops as the program does on SIGTERM: what it counted is written first.
    pub fn stop(self) {
        self.engine.write_usage();
    }

    /// Another browser, with no session.
    pub fn anonymous(&self) -> Client {
        Client { session: None, ..self.client.clone() }
    }

    /// A device that got a lease at `ip_address`, an address of the computer's loopback other than
    /// `127.0.0.1` (such as `127.0.2.1`), and a browser on it, with this core's client's session:
    /// its requests come from that address. Gives the device as the API lists it, and the browser.
    pub async fn device_browser(&self, mac: &str, hostname: &str, ip_address: &str) -> (Value, Client) {
        let device = self.report_lease_at(mac, hostname, ip_address).await;
        (device, self.client.from(ip_address.parse().unwrap()))
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.client.get(path).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        self.client.patch(path, body).await
    }

    pub async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        self.client.put(path, body).await
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.client.post(path, body).await
    }

    pub async fn delete(&self, path: &str) -> (u16, Value) {
        self.client.delete(path).await
    }

    pub async fn live(&self) -> Live {
        self.client.live().await
    }

    /// The HAL reports a lease for `mac`, and the core has handled it once the device is listed.
    pub async fn report_lease(&self, mac: &str, hostname: &str) -> Value {
        self.report_lease_at(mac, hostname, "192.0.2.10").await
    }

    /// The HAL reports a lease for `mac` at `ip_address`, as `report_lease` does.
    pub async fn report_lease_at(&self, mac: &str, hostname: &str, ip_address: &str) -> Value {
        self.mock.report(Observation::lease(Lease {
            hardware_address: mac.into(),
            ip_address: ip_address.into(),
            hostname: Some(hostname.into()),
            granted: None,
            asked_again: false,
            client: None,
        }));
        for _ in 0..500 {
            let (_, list) = self.get("/api/v1/devices").await;
            let found = list["items"].as_array().unwrap().iter().find(|d| d["status"]["hardware_addresses"][0] == mac);
            if let Some(device) = found {
                return device.clone();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the core never listed {mac}");
    }

    /// The HAL reports that `port` sees an upstream that gave the appliance a lease, with the
    /// internet coming through it or not. Both date from one moment by the HAL's clock.
    pub fn report_upstream(&self, port: u32, internet: bool) {
        let now = Time("2030-01-01T00:00:00Z".parse().unwrap());
        let lease = UpstreamLease {
            address: format!("198.51.100.{}", 100 + port),
            gateway: Some("198.51.100.1".into()),
            obtained: now,
            internet,
            reached_internet: internet.then_some(now),
            server_hardware_address: None,
        };
        self.mock.report(Observation::upstream(Upstream { port, lease: Some(lease), listened: true }));
    }

    /// A phone is plugged into the box, and shares its mobile internet.
    pub fn report_phone(&self) {
        self.mock.report(Observation::mobile(MobileConnections {
            connections: vec![MobileConnection {
                number: MOBILE_FROM,
                serial: "EXAMPLE0001".into(),
                name: "Pixel 7a".into(),
                sharing: true,
                home_address: None,
            }],
        }));
        self.report_upstream(MOBILE_FROM, true);
    }

    /// The HAL has listened on every port of the box long enough, and nothing hands out addresses there.
    pub fn report_quiet_ports(&self) {
        for port in 1..=4 {
            self.mock.report(Observation::upstream(Upstream { port, lease: None, listened: true }));
        }
    }

    /// Something at `ip_address` (`127.0.5.x`) that answers SNMP as a `kind` of `model`, named
    /// `name`, with the hardware address `mac`, does, until the core stops.
    pub async fn answering(&mut self, ip_address: &str, kind: Kind, mac: &str, name: &str, model: &str) {
        self.answering.push((ip_address.into(), kind, mac.into(), name.into()));
        let agent = Agent::answering_as(kind, bytes(mac), name, model);
        let port = self.snmp_port.local_addr().unwrap().port();
        let socket = tokio::net::UdpSocket::bind((ip_address.parse::<IpAddr>().unwrap(), port)).await.unwrap();
        self.served.push((ip_address.into(), agent.clone()));
        self.agents.push(tokio::spawn(agent.serve(socket)));
    }

    /// Something at `ip_address` that answers as `answering` does, and tells of its `ports` too: what
    /// each runs at, the hardware addresses it learned there and its LLDP neighbour, as the hardware
    /// simulator's switches and access points do.
    /// Gives the agent: [`Agent::replace`] changes what it tells from then on, as a switch's tables
    /// change while it runs.
    pub async fn answering_wired(
        &mut self,
        ip_address: &str,
        kind: Kind,
        mac: &str,
        (name, model): (&str, &str),
        ports: &[Port],
    ) -> Agent {
        self.answering.push((ip_address.into(), kind, mac.into(), name.into()));
        let agent = Agent::wired(kind, bytes(mac), name, model, ports);
        let port = self.snmp_port.local_addr().unwrap().port();
        let socket = tokio::net::UdpSocket::bind((ip_address.parse::<IpAddr>().unwrap(), port)).await.unwrap();
        self.served.push((ip_address.into(), agent.clone()));
        self.agents.push(tokio::spawn(agent.clone().serve(socket)));
        agent
    }

    /// A GS1900-10HP at `ip_address`, as it comes from the factory (`wrenway-fakes`), telling of
    /// `ports` as its wiring: its SNMP agent on the core's port, its web UI over HTTP and HTTPS on
    /// ports of its own, which the core's adoption driver is told of. Its management moving to a VLAN
    /// is heard by the HAL there, at the same address. Gives the switch.
    pub async fn gs1900(&mut self, ip_address: &str, mac: &str, ports: &[Port]) -> wrenway_fakes::gs1900::Gs1900 {
        use wrenway_core::adoption::{Timing, WebPorts};
        use wrenway_fakes::gs1900::{Gs1900, TESTED_FIRMWARE};
        self.answering.push((ip_address.into(), Kind::Switch, mac.into(), "GS1900".into()));
        let at: IpAddr = ip_address.parse().unwrap();
        let switch = Gs1900::factory(bytes(mac), "GS1900-10HP", TESTED_FIRMWARE, 10, Duration::from_millis(20));
        switch.wire(bytes(mac), "GS1900-10HP", ports);
        let port = self.snmp_port.local_addr().unwrap().port();
        let socket = tokio::net::UdpSocket::bind((at, port)).await.unwrap();
        self.served.push((ip_address.into(), switch.agent()));
        self.agents.push(tokio::spawn(switch.agent().serve(socket)));
        let (http, https) = (
            tokio::net::TcpListener::bind((at, 0)).await.unwrap(),
            tokio::net::TcpListener::bind((at, 0)).await.unwrap(),
        );
        let web = WebPorts { http: http.local_addr().unwrap().port(), https: https.local_addr().unwrap().port() };
        self.agents.push(tokio::spawn(switch.clone().serve_http(http)));
        self.agents.push(tokio::spawn(switch.clone().serve_https(https)));
        let (mock, mac, ip_address) = (self.mock.clone(), mac.to_string(), ip_address.to_string());
        switch.on_management(move |vlan| {
            let at = Presence::online(mac.as_str(), Some(ip_address.clone())).on_vlan(Some(vlan));
            mock.report(Observation::presence(at));
        });
        let timing = Timing {
            read_back: Duration::from_secs(3),
            poll: Duration::from_millis(25),
            answer: Duration::from_millis(500),
        };
        self.engine.adopts_with(real_drivers(port, web, timing));
        switch
    }

    /// A GS108T without SNMP, either at its fallback address through the HAL or at a lease
    /// (`127.0.5.48`). It takes a lease at `127.0.5.49` as it restarts or its management changes.
    pub async fn gs108t(&mut self, mac: &str, fallback: bool, uplink: usize) -> wrenway_fakes::gs108t::Gs108t {
        let switch = wrenway_fakes::gs108t::Gs108t::factory(bytes(mac), uplink);
        let mut ports = vec![Port::default(); 8];
        ports[uplink - 1] = crate::links::switch_port(Some(1000), &[crate::links::THE_APPLIANCE], None);
        switch.wire(&ports);
        self.plug_gs108t(&switch, mac, fallback).await;
        switch
    }

    /// The HAL reports a GS108T on `vlan` once it has its lease, not on the LAN untagged: as the
    /// Debian HAL does when the lease is in the Infrastructure subnet, since a GS108T answers there on
    /// VLAN 99 too, and the HAL prefers the VLAN whose subnet holds the address (#358).
    pub fn gs108t_reported_on(&self, vlan: u16) {
        *self.gs108t_reported_on.lock().unwrap() = Some(vlan);
    }

    /// `switch` plugged in as [`TestCore::gs108t`] plugs a new one in, as it is: the same one again,
    /// after the core restarted.
    pub async fn plug_gs108t(&mut self, switch: &wrenway_fakes::gs108t::Gs108t, mac: &str, fallback: bool) {
        use wrenway_core::adoption::{Timing, WebPorts};
        use wrenway_driver_gs108t::FALLBACK_ADDRESS;
        use wrenway_hal::{FactoryAnswer, Relay};
        let at = "127.0.5.48";
        let snmp_port = self.snmp_port.local_addr().unwrap().port();
        let socket = tokio::net::UdpSocket::bind((at, snmp_port)).await.unwrap();
        self.agents.push(tokio::spawn(switch.agent().serve(socket)));
        let http = tokio::net::TcpListener::bind((at, 0)).await.unwrap();
        let served = http.local_addr().unwrap();
        self.agents.push(tokio::spawn(switch.clone().serve_http(http)));
        let web = WebPorts { http: served.port(), https: 0 };
        let timing = Timing {
            answer: Duration::from_secs(1),
            read_back: Duration::from_millis(300),
            poll: Duration::from_millis(20),
        };
        self.engine.adopts_with(real_drivers(snmp_port, web, timing));
        let factory = FALLBACK_ADDRESS.to_string();
        if fallback {
            self.mock.add_factory(&factory, FactoryAnswer { hardware_address: mac.into(), port: Some(2) });
            self.mock.set_relay(
                mac,
                &factory,
                served.port(),
                Relay { socket: None, address: Some(served.to_string()) },
            );
        }
        let (mock, hardware_address) = (self.mock.clone(), mac.to_string());
        let reported_on = self.gs108t_reported_on.clone();
        switch.on_lease(move || {
            // Nothing answers at its fallback address once it has a lease, even before a probe sees it go.
            let gone = Relay { socket: None, address: Some(format!("{at}:1")) };
            mock.set_relay(&hardware_address, &factory, served.port(), gone);
            mock.remove_factory(&factory, &hardware_address);
            let ip_address = "127.0.5.49".to_string();
            mock.report(Observation::lease(Lease {
                hardware_address: hardware_address.clone(),
                ip_address: ip_address.clone(),
                hostname: None,
                granted: None,
                asked_again: false,
                client: None,
            }));
            // Heard on the LAN untagged, as a real one is whatever its management VLAN (#257), unless
            // the HAL picks another VLAN it answers on (#358).
            let vlan = *reported_on.lock().unwrap();
            let at = Presence::online(hardware_address.as_str(), Some(ip_address)).on_vlan(vlan);
            mock.report(Observation::presence(at));
        });
        let socket = tokio::net::UdpSocket::bind(("127.0.5.49", snmp_port)).await.unwrap();
        self.agents.push(tokio::spawn(switch.agent().serve(socket)));
        let http = tokio::net::TcpListener::bind(("127.0.5.49", served.port())).await.unwrap();
        self.agents.push(tokio::spawn(switch.clone().serve_http(http)));
        self.mock.report(crate::links::heard(&[(mac, 2)]));
        // The relay's namespace hears the fallback reply. It doesn't populate
        // the LAN's neighbour table or generate an ordinary presence event.
        if !fallback {
            self.mock.report(Observation::presence(Presence::online(mac, Some(at.into()))));
        }
    }

    /// An OpenWrt switch at its first boot (`wrenway-fakes`), plugged into the box's port `port`: at
    /// its factory address, `192.168.1.1`, which the mock HAL finds it at and relays to, its ubus
    /// served over HTTPS at `ip_address` (`127.0.5.x`) on a port of its own, which the core's
    /// adoption driver is told of. Its management moving to a VLAN takes a lease at `ip_address`
    /// there, which the HAL hears; moving back off it, it is at its factory address alone again.
    /// Nothing is heard yet. Gives the switch.
    pub async fn openwrt(&mut self, ip_address: &str, mac: &str, port: u32) -> wrenway_fakes::openwrt::OpenWrt {
        use wrenway_core::adoption::{Timing, WebPorts};
        use wrenway_hal::{FactoryAnswer, Relay};
        const FACTORY: &str = "192.168.1.1";
        let switch = wrenway_fakes::openwrt::OpenWrt::first_boot();
        // Every OpenWrt's ubus on the one port the driver reaches them on, each at its own address.
        let https =
            tokio::net::TcpListener::bind((ip_address.parse::<IpAddr>().unwrap(), self.openwrt_https)).await.unwrap();
        let served = https.local_addr().unwrap();
        self.agents.push(tokio::spawn(switch.clone().serve_https(https)));
        let answer = FactoryAnswer { hardware_address: mac.into(), port: Some(port) };
        self.mock.add_factory(FACTORY, answer.clone());
        self.mock.set_relay(mac, FACTORY, served.port(), Relay { socket: None, address: Some(served.to_string()) });
        let (mock, mac, ip_address) = (self.mock.clone(), mac.to_string(), ip_address.to_string());
        switch.on_management(move |vlan| match vlan {
            Some(vlan) => {
                mock.remove_factory(FACTORY, &mac);
                mock.report(Observation::lease(Lease {
                    hardware_address: mac.clone(),
                    ip_address: ip_address.clone(),
                    hostname: Some("OpenWrt".into()),
                    granted: None,
                    asked_again: false,
                    client: None,
                }));
                let at = Presence::online(mac.as_str(), Some(ip_address.clone())).on_vlan(Some(vlan));
                mock.report(Observation::presence(at));
            }
            None => mock.add_factory(FACTORY, answer.clone()),
        });
        let timing = Timing {
            read_back: Duration::from_secs(3),
            poll: Duration::from_millis(25),
            answer: Duration::from_millis(500),
        };
        let web = WebPorts { http: 0, https: served.port() };
        let snmp_port = self.snmp_port.local_addr().unwrap().port();
        self.engine.adopts_with(real_drivers_with_ssh(snmp_port, web, timing, self.nwa_ssh));
        self.engine.sends_bursts_with(self.bursts.clone());
        self.openwrt_https = served.port();
        switch
    }

    /// A Zyxel NWA access point at its factory settings (`wrenway-fakes`), the password on its
    /// label `label`, cabled to the box's port `port`: it asks for an address on the LAN as
    /// `NWA50AX-PRO` and gets `ip_address` (`127.0.5.x`), where its SSH answers. Its management
    /// stays there, on the LAN untagged (#291). Gives it.
    pub async fn zyxel_nwa(
        &mut self,
        ip_address: &str,
        mac: &str,
        port: u32,
        label: &str,
    ) -> wrenway_fakes::zyxel_nwa::ZyxelNwa {
        let unit = wrenway_fakes::zyxel_nwa::ZyxelNwa::factory(label, 3);
        self.plug_zyxel_nwa(&unit, ip_address, mac, port).await;
        unit
    }

    /// The Zyxel NWA `unit`, as it is, cabled to the box's port `port` at `ip_address`, as
    /// [`TestCore::zyxel_nwa`] cables a new one: to a core started again on its store.
    pub async fn plug_zyxel_nwa(
        &mut self,
        unit: &wrenway_fakes::zyxel_nwa::ZyxelNwa,
        ip_address: &str,
        mac: &str,
        port: u32,
    ) {
        use wrenway_core::adoption::{Timing, WebPorts};
        let ssh_port = self.serve_zyxel_nwa(unit, ip_address).await;
        let timing = Timing {
            answer: Duration::from_secs(2),
            read_back: Duration::from_millis(300),
            poll: Duration::from_millis(20),
        };
        let snmp_port = self.snmp_port.local_addr().unwrap().port();
        self.engine.adopts_with(real_drivers_with_ssh(snmp_port, WebPorts { http: 0, https: 0 }, timing, ssh_port));
        self.cable_zyxel_nwa(ip_address, mac, port);
    }

    /// The SSH of the Zyxel NWA `unit` served at `ip_address`, on a port of its own, which it gives,
    /// and which an `openwrt` plugged in after it tells the core's adoption driver of; nothing heard.
    pub async fn serve_zyxel_nwa(&mut self, unit: &wrenway_fakes::zyxel_nwa::ZyxelNwa, ip_address: &str) -> u16 {
        let ssh = tokio::net::TcpListener::bind((ip_address.parse::<IpAddr>().unwrap(), 0)).await.unwrap();
        let ssh_port = ssh.local_addr().unwrap().port();
        self.agents.push(tokio::spawn(unit.clone().serve(ssh)));
        self.nwa_ssh = ssh_port;
        ssh_port
    }

    /// A Zyxel NWA served at `ip_address` is cabled to the box's port `port`, as `mac`: heard there,
    /// online, and asking for an address as `NWA50AX-PRO`, which it gets.
    pub fn cable_zyxel_nwa(&self, ip_address: &str, mac: &str, port: u32) {
        self.mock.report(crate::links::heard(&[(mac, port)]));
        self.mock.report(Observation::presence(Presence::online(mac, Some(ip_address.into()))));
        self.mock.report(Observation::lease(Lease {
            hardware_address: mac.into(),
            ip_address: ip_address.into(),
            hostname: Some("NWA50AX-PRO".into()),
            granted: None,
            asked_again: false,
            client: None,
        }));
    }

    /// The device at `ip_address`, `mac`, is cabled to port `port` of the fake OpenWrt `switch` (#221):
    /// a burst toward it crosses that switch there, and its forwarding table learns it there (#214).
    pub fn behind_openwrt(&self, ip_address: &str, mac: &str, switch: &wrenway_fakes::openwrt::OpenWrt, port: u32) {
        switch.learn(mac, port);
        self.bursts.0.lock().unwrap().push((ip_address.parse().unwrap(), switch.clone(), port));
    }

    /// Another OpenWrt at its first boot that took the hardware address `mac` of the one `openwrt`
    /// plugged in, at the factory address on the box's port `port` from now on, its ubus served at
    /// `ip_address` (`127.0.5.x`), where the relay to `mac` leads: a device spoofing it. Gives it.
    pub async fn impostor(&mut self, ip_address: &str, mac: &str, port: u32) -> wrenway_fakes::openwrt::OpenWrt {
        use wrenway_hal::{FactoryAnswer, Relay};
        let impostor = wrenway_fakes::openwrt::OpenWrt::first_boot();
        let https = tokio::net::TcpListener::bind((ip_address.parse::<IpAddr>().unwrap(), 0)).await.unwrap();
        let served = https.local_addr().unwrap();
        self.agents.push(tokio::spawn(impostor.clone().serve_https(https)));
        let answer = FactoryAnswer { hardware_address: mac.into(), port: Some(port) };
        self.mock.set_factory("192.168.1.1", vec![answer]);
        let relay = Relay { socket: None, address: Some(served.to_string()) };
        self.mock.set_relay(mac, "192.168.1.1", self.openwrt_https, relay);
        impostor
    }

    /// Everything `answering` put on the network stops answering, as a switch does that was unplugged
    /// or had SNMP turned off.
    pub fn stop_answering(&mut self) {
        for agent in self.agents.drain(..) {
            agent.abort();
        }
        self.answering.clear();
        self.served.clear();
    }

    /// What answers at `ip_address`, trusted, is set up by hand as its steps say: from now on it
    /// answers the SNMP community `community` alone, read-only, no longer `public`; and its management
    /// is on the Infrastructure network's VLAN, 99, as its last step says (#199), which the HAL hears,
    /// once the core has heard so.
    pub async fn set_up_by_hand(&self, ip_address: &str, community: &str) {
        self.set_community(ip_address, community);
        self.on_the_infrastructure_vlan(ip_address).await;
    }

    /// What answers at `ip_address` has its SNMP step done alone: from now on it answers the
    /// community `community` alone, read-only, no longer `public`.
    pub fn set_community(&self, ip_address: &str, community: &str) {
        for (_, agent) in self.served.iter().filter(|(at, _)| at == ip_address) {
            agent.communities([(community, wrenway_snmp::Access::ReadOnly)]);
        }
    }

    /// What answers at `ip_address`, trusted, has its management moved onto the Infrastructure
    /// network's VLAN, 99, as its last step says (#199): the HAL hears it answer there, and this
    /// answers once the core no longer holds it on the LAN untagged.
    pub async fn on_the_infrastructure_vlan(&self, ip_address: &str) {
        for (_, _, mac, _) in self.answering.iter().filter(|(at, ..)| at == ip_address) {
            let at = Presence::online(mac.as_str(), Some(ip_address.into())).on_vlan(Some(INFRASTRUCTURE_VLAN));
            self.mock.report(Observation::presence(at));
        }
        let (_, items) = self.get("/api/v1/infrastructure").await;
        let item = items["items"].as_array().unwrap().iter().find(|i| i["status"]["ip_address"] == ip_address);
        if let Some(id) = item.and_then(|i| i["id"].as_str()) {
            let untagged = format!("management_vlan:{id}");
            self.get_until("/api/v1/anomalies", |list| {
                list["items"].as_array().unwrap().iter().all(|a| a["id"] != untagged.as_str())
            })
            .await;
        }
    }

    /// The HAL hears everything `answering` put on the network online, each at its address, and the
    /// core asks each what it is: this answers once each switch and access point is listed among the
    /// infrastructure, and each printer among the devices, named as it names itself.
    pub async fn heard_answering(&self) {
        for (ip_address, _, mac, _) in &self.answering {
            self.mock.report(Observation::presence(Presence::online(mac.as_str(), Some(ip_address.clone()))));
        }
        for (_, kind, mac, name) in &self.answering {
            match kind {
                Kind::Printer => {
                    self.get_until("/api/v1/devices", |list| {
                        list["items"].as_array().unwrap().iter().any(|d| {
                            d["spec"]["name"] == name.as_str() && d["status"]["hardware_addresses"][0] == mac.as_str()
                        })
                    })
                    .await;
                }
                _ => {
                    self.get_until("/api/v1/infrastructure", |list| {
                        list["items"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|i| i["status"]["hardware_address"] == mac.as_str())
                    })
                    .await;
                }
            }
        }
    }

    /// `GET path`, again and again until its answer passes `check`, and that answer.
    pub async fn get_until(&self, path: &str, check: impl Fn(&Value) -> bool) -> Value {
        let tries = Tries::new();
        while tries.another().await {
            let (_, answer) = self.get(path).await;
            if check(&answer) {
                return answer;
            }
        }
        panic!("{path} never answered as expected: {}", self.get(path).await.1);
    }
}

impl Drop for TestCore {
    fn drop(&mut self) {
        for task in self.tasks.iter().chain(&self.agents) {
            task.abort();
        }
    }
}

/// One browser: it keeps the session cookie the core gives it, and sends the anti-forgery header
/// with every write, as the web UI does.
#[derive(Clone)]
pub struct Client {
    pub base: String,
    http: reqwest::Client,
    /// The session cookie's value, once the core has given one.
    pub session: Option<String>,
    /// The address its requests come from, when it isn't `127.0.0.1`.
    from: Option<IpAddr>,
}

impl Client {
    /// The same browser, with its session, calling from `address`: a loopback address of this
    /// computer, which a socket can be bound to.
    pub fn from(&self, address: IpAddr) -> Client {
        let http = reqwest::Client::builder().local_address(address).build().unwrap();
        Client { http, from: Some(address), ..self.clone() }
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        answer(self.request(Method::GET, path).send().await.unwrap()).await
    }

    pub async fn patch(&self, path: &str, body: Value) -> (u16, Value) {
        answer(self.write(Method::PATCH, path).json(&body).send().await.unwrap()).await
    }

    pub async fn put(&self, path: &str, body: Value) -> (u16, Value) {
        answer(self.write(Method::PUT, path).json(&body).send().await.unwrap()).await
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        answer(self.write(Method::POST, path).json(&body).send().await.unwrap()).await
    }

    pub async fn delete(&self, path: &str) -> (u16, Value) {
        answer(self.write(Method::DELETE, path).send().await.unwrap()).await
    }

    /// A request with this browser's session cookie, if it has one, and nothing else.
    pub fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let request = self.http.request(method, format!("{}{path}", self.base));
        match &self.session {
            Some(session) => request.header(COOKIE, format!("{SESSION_COOKIE}={session}")),
            None => request,
        }
    }

    /// A write, as the web UI sends it: with the anti-forgery header.
    pub fn write(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.request(method, path).header("Wrenway-Anti-Forgery", "1")
    }

    /// Saves the admin password, as the password step does, and keeps the session it gives.
    pub async fn save_password(&mut self, password: &str) -> (u16, Value) {
        let response = self
            .write(Method::POST, "/api/v1/accounts")
            .json(&json!({ "spec": { "password": password } }))
            .send()
            .await;
        let response = response.unwrap();
        self.keep_session(&response);
        answer(response).await
    }

    /// Downloads the configuration file with `password`, as the Settings tab does: the status, the
    /// file, and the name the answer gives it (from `Content-Disposition`).
    pub async fn download(&self, password: &str) -> (u16, Vec<u8>, Option<String>) {
        self.download_as(json!({ "password": password })).await
    }

    /// [`Client::download`], of everything.
    pub async fn download_everything(&self, password: &str) -> (u16, Vec<u8>, Option<String>) {
        self.download_as(json!({ "password": password, "everything": true })).await
    }

    async fn download_as(&self, what: Value) -> (u16, Vec<u8>, Option<String>) {
        let response = self.write(Method::POST, "/api/v1/system/configuration").json(&what).send().await.unwrap();
        let status = response.status().as_u16();
        let disposition = response.headers().get("content-disposition").map(|value| value.to_str().unwrap().to_owned());
        (status, response.bytes().await.unwrap().to_vec(), disposition)
    }

    /// Restores `file` at `path` (`/api/v1/system/restore` or `/api/v1/system/recovery/restore`), as
    /// a form with its passwords.
    pub async fn restore(&self, path: &str, file: &[u8], password: &str, file_password: Option<&str>) -> (u16, Value) {
        self.restore_from_another_box(path, file, password, file_password, false).await
    }

    /// [`Client::restore`], saying whether to restore a file made on another box all the same.
    pub async fn restore_from_another_box(
        &self,
        path: &str,
        file: &[u8],
        password: &str,
        file_password: Option<&str>,
        another_box: bool,
    ) -> (u16, Value) {
        let file = reqwest::multipart::Part::bytes(file.to_vec()).file_name("wrenway-configuration.age");
        let mut form = reqwest::multipart::Form::new().part("file", file).text("password", password.to_owned());
        if let Some(file_password) = file_password {
            form = form.text("file_password", file_password.to_owned());
        }
        if another_box {
            form = form.text("another_box", "true");
        }
        answer(self.write(Method::POST, path).multipart(form).send().await.unwrap()).await
    }

    /// Restores only the settings of `file`, a file with everything.
    pub async fn restore_settings_only(&self, path: &str, file: &[u8], password: &str) -> (u16, Value) {
        let file = reqwest::multipart::Part::bytes(file.to_vec()).file_name("wrenway-everything.age");
        let form = reqwest::multipart::Form::new().part("file", file).text("password", password.to_owned());
        let form = form.text("settings_only", "true");
        answer(self.write(Method::POST, path).multipart(form).send().await.unwrap()).await
    }

    /// Installs onto `disk`, as the Settings tab does: a form with the disk and the admin password.
    pub async fn install(&self, disk: &str, password: &str) -> (u16, Value) {
        let form = reqwest::multipart::Form::new().text("disk", disk.to_owned()).text("password", password.to_owned());
        answer(self.write(Method::POST, "/api/v1/system/install").multipart(form).send().await.unwrap()).await
    }

    /// Installs onto `disk` bringing the configuration file `file`, as the stick's first page does: a form
    /// with the disk, the file and its passwords (as a restore takes them).
    pub async fn install_bringing(
        &self,
        disk: &str,
        file: &[u8],
        password: &str,
        file_password: Option<&str>,
    ) -> (u16, Value) {
        let file = reqwest::multipart::Part::bytes(file.to_vec()).file_name("wrenway-configuration.age");
        let mut form = reqwest::multipart::Form::new()
            .text("disk", disk.to_owned())
            .part("file", file)
            .text("password", password.to_owned());
        if let Some(file_password) = file_password {
            form = form.text("file_password", file_password.to_owned());
        }
        answer(self.write(Method::POST, "/api/v1/system/install").multipart(form).send().await.unwrap()).await
    }

    /// Signs in to the root account, as the sign-in page does, and keeps the session it gives.
    pub async fn sign_in(&mut self, password: &str) -> (u16, Value) {
        let response = self
            .write(Method::POST, "/api/v1/accounts/root/sessions")
            .json(&json!({ "password": password }))
            .send()
            .await
            .unwrap();
        self.keep_session(&response);
        answer(response).await
    }

    fn keep_session(&mut self, response: &reqwest::Response) {
        if let Some(session) = session_cookie(response) {
            self.session = Some(session);
        }
    }

    /// A live-updates socket.
    pub async fn live(&self) -> Live {
        match self.try_live().await {
            Ok(live) => live,
            Err(status) => panic!("the socket was refused with {status}"),
        }
    }

    /// A live-updates socket, or the HTTP status it was refused with.
    pub async fn try_live(&self) -> Result<Live, u16> {
        self.try_live_from(None).await
    }

    /// The same, opened by a page of `origin`, as a browser says it.
    pub async fn try_live_from(&self, origin: Option<&str>) -> Result<Live, u16> {
        let url = format!("{}/api/v1/events", self.base.replacen("http", "ws", 1));
        let mut request = url.into_client_request().unwrap();
        if let Some(session) = &self.session {
            request.headers_mut().insert(COOKIE, format!("{SESSION_COOKIE}={session}").parse().unwrap());
        }
        if let Some(origin) = origin {
            request.headers_mut().insert(reqwest::header::ORIGIN, origin.parse().unwrap());
        }
        let socket = TcpSocket::new_v4().unwrap();
        if let Some(from) = self.from {
            socket.bind(SocketAddr::new(from, 0)).unwrap();
        }
        let tcp = socket.connect(self.base.trim_start_matches("http://").parse().unwrap()).await.unwrap();
        match tokio_tungstenite::client_async(request, MaybeTlsStream::Plain(tcp)).await {
            Ok((socket, _)) => Ok(Live(socket)),
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) => Err(response.status().as_u16()),
            Err(e) => panic!("the socket failed: {e}"),
        }
    }
}

/// The value of the session cookie a response sets, if it sets one.
pub fn session_cookie(response: &reqwest::Response) -> Option<String> {
    set_cookie(response)?.split(';').next()?.strip_prefix(&format!("{SESSION_COOKIE}=")).map(str::to_owned)
}

/// The `Set-Cookie` header of a response, if it has one.
pub fn set_cookie(response: &reqwest::Response) -> Option<String> {
    Some(response.headers().get(reqwest::header::SET_COOKIE)?.to_str().unwrap().to_owned())
}

async fn answer(response: reqwest::Response) -> (u16, Value) {
    (response.status().as_u16(), response.json().await.unwrap_or(Value::Null))
}

pub struct Live(WebSocketStream<MaybeTlsStream<TcpStream>>);

/// Whether `text` is the heartbeat the server sends every two seconds on every socket.
fn is_heartbeat(text: &str) -> bool {
    serde_json::from_str::<Value>(text).is_ok_and(|m| m["topic"] == "heartbeat")
}

impl Live {
    /// The next message that passes `check`, within a few seconds.
    pub async fn next_where(&mut self, check: impl Fn(&Value) -> bool) -> Value {
        let within = tokio::time::Instant::now() + Duration::from_secs(5);
        while let Some(message) = self.next_message(within - tokio::time::Instant::now()).await {
            if check(&message) {
                return message;
            }
        }
        panic!("no such message within five seconds");
    }

    pub async fn subscribe(&mut self, topic: &str) {
        let message = json!({ "type": "subscribe", "topic": topic }).to_string();
        self.0.send(Message::text(message)).await.unwrap();
    }

    /// The next message from the server but a heartbeat, within a few seconds.
    pub async fn next(&mut self) -> Value {
        let within = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let message = tokio::time::timeout_at(within, self.0.next())
                .await
                .expect("a message within five seconds")
                .expect("the socket stays open")
                .unwrap();
            if let Message::Text(text) = message
                && !is_heartbeat(text.as_str())
            {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    /// What the core's clock reads, as the next heartbeat says, within the time between two.
    pub async fn clock(&mut self) -> u64 {
        let within = tokio::time::Instant::now() + Duration::from_millis(2_500);
        loop {
            let message = tokio::time::timeout_at(within, self.0.next())
                .await
                .expect("a heartbeat within two seconds")
                .expect("the socket stays open")
                .unwrap();
            if let Message::Text(text) = message
                && is_heartbeat(text.as_str())
            {
                return serde_json::from_str::<Value>(&text).unwrap()["now"].as_u64().expect("the core's clock");
            }
        }
    }

    /// The next message from the server, a heartbeat too, or `None` when none comes `within`.
    pub async fn next_message(&mut self, within: Duration) -> Option<Value> {
        let within = tokio::time::Instant::now() + within;
        loop {
            let message =
                tokio::time::timeout_at(within, self.0.next()).await.ok()?.expect("the socket stays open").unwrap();
            if let Message::Text(text) = message {
                return Some(serde_json::from_str(&text).unwrap());
            }
        }
    }

    /// The close code the server ends the socket with, by the heartbeat after next; `None` when a
    /// message other than a heartbeat comes instead.
    pub async fn closed(&mut self) -> Option<u16> {
        let within = tokio::time::Instant::now() + Duration::from_secs(4);
        loop {
            let message = tokio::time::timeout_at(within, self.0.next()).await.expect("the socket closes");
            match message {
                Some(Ok(Message::Close(Some(frame)))) => return Some(frame.code.into()),
                Some(Ok(Message::Text(text))) if is_heartbeat(text.as_str()) => continue,
                _ => return None,
            }
        }
    }

    /// Nothing more arrives for a while, but heartbeats.
    pub async fn is_quiet(&mut self) -> bool {
        let within = tokio::time::Instant::now() + Duration::from_millis(200);
        loop {
            match tokio::time::timeout_at(within, self.0.next()).await {
                Err(_) => return true,
                Ok(Some(Ok(Message::Text(text)))) if is_heartbeat(text.as_str()) => continue,
                Ok(_) => return false,
            }
        }
    }
}

pub async fn eventually(what: &str, f: impl Fn() -> bool) {
    let tries = Tries::new();
    while tries.another().await {
        if f() {
            return;
        }
    }
    panic!("timed out waiting for {what}");
}

/// Looking again and again for what is to come, for up to 30 seconds: often at first, then less so.
struct Tries {
    since: tokio::time::Instant,
}

impl Tries {
    fn new() -> Tries {
        Tries { since: tokio::time::Instant::now() }
    }

    /// Waits for the next try: whether there is one.
    async fn another(&self) -> bool {
        let often = self.since.elapsed() < Duration::from_secs(2);
        tokio::time::sleep(Duration::from_millis(if often { 5 } else { 50 })).await;
        self.since.elapsed() < Duration::from_secs(30)
    }
}

/// Runs `life` until it ends in a power cut: nothing of it goes on, not even a job a core began.
pub fn until_a_power_cut<T: Send>(life: impl AsyncFnOnce() -> T + Send) -> T {
    let runs = || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(life());
    std::thread::scope(|scope| scope.spawn(runs).join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
}

/// What the store at `db` holds on the disk, as text: its file and its write-ahead log, where what it
/// wrote last is until the log is moved into the file.
pub fn store_on_disk(db: &Path) -> String {
    let mut log = db.as_os_str().to_owned();
    log.push("-wal");
    let mut bytes = std::fs::read(db).unwrap();
    bytes.extend(std::fs::read(log).unwrap_or_default());
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A hardware address written `02:00:00:00:00:21`, as its six bytes.
pub fn bytes(mac: &str) -> [u8; 6] {
    let bytes: Vec<u8> = mac.split(':').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
    bytes.try_into().unwrap()
}

/// The compiled-in adoption drivers configured for a test core's ports and timings.
fn real_drivers(
    snmp_port: u16,
    web: wrenway_core::adoption::WebPorts,
    timing: wrenway_core::adoption::Timing,
) -> Arc<wrenway_core::adoption::Registry> {
    real_drivers_with_ssh(snmp_port, web, timing, 0)
}

/// [`real_drivers`], the Zyxel NWA's SSH on `ssh_port`.
fn real_drivers_with_ssh(
    snmp_port: u16,
    web: wrenway_core::adoption::WebPorts,
    timing: wrenway_core::adoption::Timing,
    ssh_port: u16,
) -> Arc<wrenway_core::adoption::Registry> {
    Arc::new(
        wrenway_core::adoption::Registry::new()
            .with_driver(Arc::new(wrenway_driver_zyxel_nwa::ZyxelNwa::new(ssh_port, timing)))
            .with_driver(Arc::new(wrenway_driver_gs108t::Gs108t { web, timing, snmp_port }))
            .with_driver(Arc::new(wrenway_driver_gs1900::Gs1900 { snmp_port, web, timing }))
            .with_driver(Arc::new(wrenway_driver_openwrt::OpenWrt {
                web,
                timing,
                rollback: wrenway_driver_openwrt::OpenWrt::ROLLBACK,
            }))
            // The fakes come up on the Infrastructure VLAN at once: a wait that ends is one that fails.
            .with_reached_within(Duration::from_secs(5)),
    )
}
