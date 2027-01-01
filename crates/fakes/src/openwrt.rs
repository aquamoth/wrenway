//! An OpenWrt switch at its first-boot settings, as OpenWrt 25.12 behaves in the virtual lab (#209):
//! its ubus over HTTP or HTTPS at `/ubus`, as rpcd serves it through uhttpd.
//!
//! - **Sign-in** (`session login`): root with no password, which then takes any; once a password is
//!   set (`luci setPassword`), that one alone. An unknown user is refused with status 6.
//! - **UCI**: `get` (a section, or a config's sections of a type), `set` (no empty list, as
//!   OpenWrt), `add`, `delete`, `changes`, `apply` and `confirm`, but no `commit`, which LuCI's ACLs
//!   don't grant root, each change staged in the session
//!   that made it. `apply` with rollback
//!   applies them, and puts them all back unless `confirm` comes within its timeout, as OpenWrt does.
//! - **The board** (`system board`): OpenWrt 25.12.6, until upgraded.
//! - **An upgrade** (#416), as LuCI makes one and OpenWrt 25.12 was seen to in a virtual machine: the
//!   image goes up through `cgi-upload`, is checked (`validate_firmware_image`, `sysupgrade --test`)
//!   and installed (`sysupgrade`), which keeps the settings, the password and the certificate, and
//!   leaves the packages the image has.
//!
//! Its first boot is a four-port switch's, as OpenWrt's switch build (the `realtek` target) makes it:
//! the VLAN-aware bridge `switch`, `lan1` to `lan4` untagged on its one bridge VLAN, VLAN 1
//! (`lan_vlan`), the LAN on that VLAN (`switch.1`) at 192.168.1.1/24, and no DHCP server. It
//! records what was done to it ([`OpenWrt::log`]) and can be told to fail at a step ([`Fault`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use serde_json::{Map, Value, json};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpListener,
    time::Instant,
};

/// The release its board tells.
pub const VERSION: &str = "25.12.6";
pub const REVISION: &str = "r33311-981c978eff";

/// Its front ports: `lan1` to `lan4`.
pub const PORTS: u32 = 4;
/// The port it is cabled to the box by, until told another ([`OpenWrt::set_uplink`]), as the lab's.
pub const UPLINK: u32 = 4;
/// The box's hardware address, which its forwarding table learns on its uplink (#214).
pub const BOX: &str = "02:00:00:00:ff:fe";
/// The packets each request the router makes brings in on its uplink: a connection of its own, its
/// TLS handshake and its request.
pub const PACKETS_PER_REQUEST: u64 = 8;

/// A step it can be told to fail at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    /// Its root session may not call `uci apply`, as a LuCI without it.
    NoApply,
    /// It refuses every new `bridge-vlan` section (status 6).
    Vlans,
    /// It takes a VLAN's ports but stages nothing.
    Ports,
    /// It takes the new root password but keeps the old one.
    Password,
    /// It takes the new root password, but the answer is lost: the connection closes without one.
    PasswordUnanswered,
    /// Once it applied its changes it answers nothing until it has put them back, as a switch whose
    /// management moved where the router doesn't reach it.
    Unreached,
    /// Its `confirm` finds nothing to confirm (status 5).
    Save,
    /// Its package manager can't reach OpenWrt's feed: `update` fails (#214).
    NoFeed,
    /// It has no `rpc-sys packagelist` (#416) until `luci-app-attendedsysupgrade` is installed.
    NoPackageList,
    /// It finds every image invalid.
    RefusesImage,
    /// An upgrade fails: it starts again on the version it had.
    KeepsOldFirmware,
    /// An upgrade breaks it: it never answers again.
    BrokenByUpgrade,
}

/// A UCI section: its type, whether it is anonymous, its options.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Section {
    kind: String,
    anonymous: bool,
    options: Map<String, Value>,
}

/// A device on its Wi-Fi (#421).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phone {
    /// Which of its radios it is on.
    pub radio: usize,
    /// The signal it is heard at there.
    pub signal_dbm: i32,
    /// What it answers when it is asked which radios it hears: each by its BSSID, with its signal, as
    /// heard just now. `None` when it doesn't answer, as a dozing phone.
    pub hears: Option<Vec<(String, i32)>>,
    /// Whether it heard them when it last joined instead, as a phone that hardly ever scans.
    pub scans_to_join: bool,
}

/// Its UCI configs: each config's sections, by name, in order.
type Configs = BTreeMap<String, Vec<(String, Section)>>;

struct Inner {
    /// What it runs.
    running: Configs,
    /// Its root password; `None` as at its first boot.
    password: Option<String>,
    /// Each session's staged configs and changes, by its token.
    sessions: BTreeMap<String, (Configs, Vec<Value>)>,
    /// What it runs before the apply waiting for its confirm, and which apply that is.
    pending: Option<(Configs, u64)>,
    applies: u64,
    faults: BTreeSet<Fault>,
    log: Vec<String>,
    firewall_file: Option<String>,
    tokens: u64,
    /// Its first boot's configs, which a power cycle brings back while nothing was saved.
    first: Configs,
    /// What it confirmed last: what a power cycle brings back.
    saved: Option<Configs>,
    /// Its certificate, made at its first boot: what it serves TLS with, and the certificate as DER.
    certificate: (Arc<rustls::ServerConfig>, Vec<u8>),
    /// Each port's received-packet count, as `network.device status` tells it.
    received: BTreeMap<u32, u64>,
    /// Each port's sent-packet count, as `network.device status` tells it: what the router sends to
    /// someone behind it crosses it there (#221).
    sent: BTreeMap<u32, u64>,
    /// The switch it is plugged into, and that switch's port: what the router sends it crosses that
    /// one first ([`OpenWrt::plug_into`]).
    behind: Option<(OpenWrt, u32)>,
    /// The ports with a link.
    carrier: BTreeSet<u32>,
    /// The port the router reaches it through: every request it serves comes in there.
    uplink: Option<u32>,
    /// What a busy device on a port sends it, in packets, for every request it serves.
    chatter: BTreeMap<u32, u64>,
    /// What a busy device on a port sends it, in packets, from one reading of its counters to the
    /// next, whatever it serves meanwhile ([`OpenWrt::busy`]).
    busy: BTreeMap<u32, u64>,
    /// Told the VLAN its management is on, off the LAN, whenever that changes ([`OpenWrt::on_management`]).
    on_management: Option<Arc<dyn Fn(Option<u16>) + Send + Sync>>,
    /// A change to tell `on_management` of, once the lock is let go.
    moved: Option<Option<u16>>,
    /// Whether its rollback runs out by itself ([`OpenWrt::keeping_time`]), and one to arm once the
    /// lock is let go.
    keeps_time: bool,
    to_arm: Option<Duration>,
    /// The packages installed beyond its first boot's, by name (#214).
    packages: BTreeSet<String>,
    /// What its forwarding table learned beyond its own addresses: each hardware address's port.
    learned: BTreeMap<String, u32>,
    /// The hardware address its radios' BSSIDs are made from, and who is on its Wi-Fi.
    radio_address: String,
    phones: BTreeMap<String, Phone>,
    /// When a device was sent off its Wi-Fi last, to scan: it joined again at once.
    sent_off: BTreeMap<String, tokio::time::Instant>,
    /// Its release and revision, as its board tells them.
    version: (String, String),
    /// The image put on it, until it is installed or it starts again.
    uploaded: Option<Vec<u8>>,
    /// How long a restart for an upgrade takes, and until when it is down for one: answering nothing.
    restart_takes: Duration,
    down_until: Option<Instant>,
}

/// A fake OpenWrt. A clone is the same device.
#[derive(Clone)]
pub struct OpenWrt {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for OpenWrt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenWrt").finish_non_exhaustive()
    }
}

/// When the first of them was asked what a device hears: their clocks start there.
static STARTED: std::sync::LazyLock<tokio::time::Instant> = std::sync::LazyLock::new(tokio::time::Instant::now);

/// The BSSID of the radio on 5 GHz (`five`), or on 2.4 GHz, of the one whose radios are made from
/// `hardware_address` ([`OpenWrt::radios_from`]).
pub fn bssid(hardware_address: &str, five: bool) -> String {
    let rest = hardware_address.split_once(':').map_or("", |(_, rest)| rest);
    format!("{}:{}", if five { "0a" } else { "06" }, rest.to_ascii_lowercase())
}

fn section(kind: &str, options: Value) -> Section {
    Section { kind: kind.into(), anonymous: false, options: options.as_object().cloned().unwrap_or_default() }
}

impl OpenWrt {
    /// One at its first boot.
    pub fn first_boot() -> OpenWrt {
        // As `config_generate` writes it from a board that names its bridge, as the switch build's do.
        let network = vec![
            (
                "loopback".to_string(),
                section("interface", json!({ "device": "lo", "proto": "static", "ipaddr": "127.0.0.1/8" })),
            ),
            ("globals".to_string(), section("globals", json!({ "dhcp_default_duid": "auto", "ula_prefix": "auto" }))),
            (
                "switch".to_string(),
                section("device", json!({ "name": "switch", "type": "bridge", "macaddr": "02:00:00:00:00:31" })),
            ),
            (
                "lan_vlan".to_string(),
                section("bridge-vlan", json!({ "device": "switch", "vlan": "1", "ports": "lan1 lan2 lan3 lan4" })),
            ),
            (
                "cfg050f15".to_string(),
                Section {
                    anonymous: true,
                    ..section("device", json!({ "name": "switch.1", "macaddr": "02:00:00:00:00:31" }))
                },
            ),
            (
                "lan".to_string(),
                section(
                    "interface",
                    json!({ "device": "switch.1", "proto": "static", "ipaddr": "192.168.1.1/24", "ip6assign": "60" }),
                ),
            ),
        ];
        OpenWrt {
            inner: Arc::new(Mutex::new(Inner {
                running: Configs::from([("network".into(), network.clone())]),
                password: None,
                sessions: BTreeMap::new(),
                pending: None,
                applies: 0,
                faults: BTreeSet::new(),
                log: Vec::new(),
                firewall_file: None,
                tokens: 0,
                first: Configs::from([("network".into(), network)]),
                saved: None,
                certificate: crate::gs1900::web::self_signed_with_der("OpenWrt"),
                received: (1..=PORTS).map(|p| (p, 0)).collect(),
                sent: (1..=PORTS).map(|p| (p, 0)).collect(),
                behind: None,
                carrier: BTreeSet::from([UPLINK]),
                uplink: Some(UPLINK),
                chatter: BTreeMap::new(),
                busy: BTreeMap::new(),
                on_management: None,
                moved: None,
                keeps_time: false,
                to_arm: None,
                packages: BTreeSet::new(),
                learned: BTreeMap::new(),
                radio_address: "02:00:00:00:00:31".into(),
                phones: BTreeMap::new(),
                sent_off: BTreeMap::new(),
                version: (VERSION.into(), REVISION.into()),
                uploaded: None,
                restart_takes: Duration::from_millis(300),
                down_until: None,
            })),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn fail_at(&self, fault: Fault) {
        self.inner().faults.insert(fault);
    }

    /// It no longer fails at `fault`.
    pub fn heal(&self, fault: Fault) {
        self.inner().faults.remove(&fault);
    }

    /// Its rollback runs out by itself, after the time its apply gave, as a real one's does: for the
    /// hardware simulator. A test's runs out when the test says ([`OpenWrt::time_out`]).
    pub fn keeping_time(self) -> OpenWrt {
        self.inner().keeps_time = true;
        self
    }

    /// Root's password is `password`, as one set since its first boot.
    pub fn set_root_password(&self, password: &str) {
        self.inner().password = Some(password.into());
    }

    /// The certificate it shows, as DER.
    pub fn certificate(&self) -> Vec<u8> {
        self.inner().certificate.1.clone()
    }

    /// It makes a new certificate, as one reset to its first boot, or another switch, shows.
    pub fn new_certificate(&self) {
        self.inner().certificate = crate::gs1900::web::self_signed_with_der("OpenWrt");
    }

    /// The router reaches it through port `port`, cabled: each request it serves comes in there.
    /// `None`: through none of its ports, as no real one is reached.
    pub fn set_uplink(&self, port: Option<u32>) {
        let mut inner = self.inner();
        inner.uplink = port;
        inner.carrier.extend(port);
    }

    /// It is plugged into `upstream`'s port `port` (#221): what the router sends it crosses that
    /// switch, out of that port.
    pub fn plug_into(&self, upstream: &OpenWrt, port: u32) {
        upstream.inner().carrier.insert(port);
        self.inner().behind = Some((upstream.clone(), port));
    }

    /// The router sends `packets` toward someone behind its port `port`, cabled: they come in on its
    /// uplink and go out there, and cross every switch it is plugged into on the way (#221).
    pub fn traffic_toward(&self, port: u32, packets: u64) {
        let behind = {
            let mut inner = self.inner();
            inner.carrier.insert(port);
            *inner.sent.entry(port).or_default() += packets;
            if let Some(uplink) = inner.uplink {
                *inner.received.entry(uplink).or_default() += packets;
            }
            inner.behind.clone()
        };
        if let Some((upstream, at)) = behind {
            upstream.traffic_toward(at, packets);
        }
    }

    /// A busy device on port `port`, cabled, sends it `packets` for every request it serves.
    pub fn chatter(&self, port: u32, packets: u64) {
        let mut inner = self.inner();
        inner.carrier.insert(port);
        inner.chatter.insert(port, packets);
    }

    /// A busy device on port `port`, cabled, as two devices copying files through it: it sends
    /// `packets` from one reading of the counters (`network.device status`) to the next, whatever it
    /// serves meanwhile, so the same in two windows read back to back, the burst's or a quiet one.
    pub fn busy(&self, port: u32, packets: u64) {
        let mut inner = self.inner();
        inner.carrier.insert(port);
        inner.busy.insert(port, packets);
    }

    /// `f` is told the VLAN its management is on whenever an apply moves it off the LAN (`Some`), or
    /// it is put back onto it (`None`), by a rollback or a power cycle.
    pub fn on_management(&self, f: impl Fn(Option<u16>) + Send + Sync + 'static) {
        self.inner().on_management = Some(Arc::new(f));
    }

    /// It is reset to its first boot, as its reset button does: nothing saved, no root password, and
    /// a new certificate, made at its next start.
    pub fn factory_reset(&self) {
        {
            let mut inner = self.inner();
            inner.saved = None;
            inner.firewall_file = None;
            inner.packages.clear();
            inner.certificate = crate::gs1900::web::self_signed_with_der("OpenWrt");
        }
        self.power_cycle();
    }

    /// Its forwarding table learns `hardware_address` on its port `port` (#214), and so does each
    /// switch it is plugged into, on its port toward it.
    pub fn learn(&self, hardware_address: &str, port: u32) {
        let behind = {
            let mut inner = self.inner();
            inner.learned.insert(hardware_address.to_ascii_lowercase(), port);
            inner.behind.clone()
        };
        if let Some((upstream, port)) = behind {
            upstream.learn(hardware_address, port);
        }
    }

    /// Its forwarding table is `table`, each hardware address by the port it learned it on, as the
    /// simulator's cabling has it (#214).
    pub fn forwards(&self, table: BTreeMap<String, u32>) {
        self.inner().learned = table.into_iter().map(|(address, port)| (address.to_ascii_lowercase(), port)).collect();
    }

    /// Its radios' BSSIDs are made from `hardware_address`: `06:` and `0a:` in place of its first
    /// two digits, for a radio on 2.4 GHz and one on 5 GHz ([`bssid`]).
    pub fn radios_from(&self, hardware_address: &str) {
        self.inner().radio_address = hardware_address.to_ascii_lowercase();
    }

    /// Whether it has a radio.
    pub fn has_wifi(&self) -> bool {
        self.inner().radios().as_object().is_some_and(|radios| !radios.is_empty())
    }

    /// Those on its Wi-Fi are `phones`, by hardware address.
    pub fn on_its_wifi(&self, phones: BTreeMap<String, Phone>) {
        self.inner().phones = phones;
    }

    /// The packages installed beyond its first boot's.
    pub fn packages(&self) -> BTreeSet<String> {
        self.inner().packages.clone()
    }

    /// Its packages installed, as from OpenWrt's feed.
    pub fn install(&self, packages: &[&str]) {
        self.inner().packages.extend(packages.iter().map(|p| p.to_string()));
    }

    /// A firmware upgrade that kept its settings: its packages beyond its first boot's are gone, and
    /// it starts again.
    pub fn upgrade_firmware(&self) {
        self.inner().packages.clear();
        self.power_cycle();
    }

    /// It runs `version`, as one that came with it, or was upgraded by hand.
    pub fn set_version(&self, version: &str) {
        self.inner().version = (version.into(), "r1-abc".into());
    }

    /// The version it runs.
    pub fn version(&self) -> String {
        self.inner().version.0.clone()
    }

    /// Every restart for an upgrade takes `takes` from now on.
    pub fn restarts_in(&self, takes: Duration) {
        self.inner().restart_takes = takes;
    }

    /// Installs the image put on it, as `sysupgrade` does: it goes down, and is back on it.
    fn sysupgrade(&self, image: &[u8]) {
        let Some(image) = crate::makers::read_image(image, "openwrt") else { return };
        {
            let mut inner = self.inner();
            inner.log.push(format!("sysupgrade {}", image.version));
            let broken = inner.faults.contains(&Fault::BrokenByUpgrade);
            let takes = if broken { Duration::from_secs(1 << 30) } else { inner.restart_takes };
            inner.down_until = Some(Instant::now() + takes);
            if !inner.faults.contains(&Fault::KeepsOldFirmware) {
                inner.version = (image.version, "r2-def".into());
                inner.packages = image.packages.into_iter().collect();
            }
        }
        self.power_cycle();
    }

    fn down(&self) -> bool {
        self.inner().down_until.is_some_and(|until| Instant::now() < until)
    }

    /// LuCI's upload (`cgi-io`): the file of a signed-in session, kept at the path it names.
    fn upload(&self, body: &[u8]) -> String {
        let reply = |status: &str, body: Value| {
            let body = body.to_string();
            format!("HTTP/1.0 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        };
        let field = |name: &str| {
            let head = format!("name=\"{name}\"");
            let at = body.windows(head.len()).position(|w| w == head.as_bytes())?;
            let start = at + body[at..].windows(4).position(|w| w == b"\r\n\r\n")? + 4;
            let end = start + body[start..].windows(4).position(|w| w == b"\r\n--")?;
            Some(body[start..end].to_vec())
        };
        let mut inner = self.inner();
        let session = field("sessionid").map(|s| String::from_utf8_lossy(&s).into_owned()).unwrap_or_default();
        if !inner.sessions.contains_key(&session) || field("filename").as_deref() != Some(b"/tmp/firmware.bin") {
            return reply("403 Forbidden", json!({ "message": "Upload failed", "failure": [1, "Forbidden"] }));
        }
        let Some(file) = field("filedata") else {
            return reply("400 Bad Request", json!({ "message": "Upload failed", "failure": [22, "Invalid"] }));
        };
        let mut sha256 = wrenway_upgrade_file::Sha256::default();
        sha256.update(&file);
        let told = json!({ "size": file.len(), "checksum": "0", "sha256sum": sha256.finish() });
        inner.log.push("cgi-upload".into());
        inner.uploaded = Some(file);
        reply("200 OK", told)
    }

    /// It loses power and starts again on what it last saved (confirmed): at its first boot, its
    /// root password none again, while nothing was saved.
    pub fn power_cycle(&self) {
        {
            let mut inner = self.inner();
            inner.pending = None;
            inner.uploaded = None;
            inner.sessions.clear();
            match inner.saved.clone() {
                Some(saved) => inner.running = saved,
                None => {
                    inner.running = inner.first.clone();
                    inner.password = None;
                }
            }
            inner.moved = Some(management_of(&inner.running));
            inner.log.push("power cycled".into());
        }
        self.tell_moved();
    }

    /// Tells `on_management` of a move made under the lock, if any.
    fn tell_moved(&self) {
        let (moved, to) = {
            let mut inner = self.inner();
            (inner.moved.take(), inner.on_management.clone())
        };
        if let (Some(vlan), Some(to)) = (moved, to) {
            to(vlan);
        }
    }

    /// What was done to it, in order: each call that changes something, and each sign-in.
    pub fn log(&self) -> Vec<String> {
        self.inner().log.clone()
    }

    /// Its root password: `None` as at its first boot.
    pub fn password(&self) -> Option<String> {
        self.inner().password.clone()
    }

    /// Option `option` of section `name` of `config`, as it runs.
    pub fn running(&self, config: &str, name: &str, option: &str) -> Option<Value> {
        let inner = self.inner();
        let sections = inner.running.get(config)?;
        sections.iter().find(|(n, _)| n == name).and_then(|(_, s)| s.options.get(option).cloned())
    }

    /// The names of the sections of type `kind` in `config`, as it runs.
    pub fn names(&self, config: &str, kind: &str) -> Vec<String> {
        let inner = self.inner();
        let sections = inner.running.get(config).into_iter().flatten();
        sections.filter(|(_, s)| s.kind == kind).map(|(name, _)| name.clone()).collect()
    }

    /// Whether it runs a section `name` in `config`.
    pub fn runs(&self, config: &str, name: &str) -> bool {
        self.inner().running.get(config).is_some_and(|s| s.iter().any(|(n, _)| n == name))
    }

    /// Sets `option` of `section` in `config` as it runs, as a hand would have since its first boot.
    pub fn set_running(&self, config: &str, section: &str, option: &str, value: Value) {
        let mut inner = self.inner();
        if let Some((_, found)) =
            inner.running.get_mut(config).and_then(|s| s.iter_mut().find(|(name, _)| name == section))
        {
            found.options.insert(option.into(), value);
        }
    }

    /// Lays its network out as OpenWrt's router builds' first boot does, not its switch build's: the
    /// ports in a bridge `br-lan` with no bridge VLAN, the LAN on it. What a switch's adoption refuses.
    pub fn lay_out_as_a_router(&self) {
        let bridge = Section {
            anonymous: true,
            ..section(
                "device",
                json!({ "name": "br-lan", "type": "bridge", "ports": ["lan1", "lan2", "lan3", "lan4"] }),
            )
        };
        let lan = section("interface", json!({ "device": "br-lan", "proto": "static", "ipaddr": "192.168.1.1/24" }));
        let network = vec![("cfg030f15".to_string(), bridge), ("lan".to_string(), lan)];
        self.inner().running.insert("network".into(), network);
    }

    /// Router build with a single disabled first-boot radio.
    pub fn lay_out_as_an_access_point(&self) {
        self.lay_out_as_a_router();
        let wireless = vec![
            ("radio0".into(), section("wifi-device", json!({"type":"mac80211","disabled":"1"}))),
            ("default_radio0".into(), section("wifi-iface", json!({"device":"radio0","mode":"ap","ssid":"OpenWrt"}))),
        ];
        let mut inner = self.inner();
        inner.running.insert("wireless".into(), wireless);
        inner.running.insert(
            "dhcp".into(),
            vec![
                ("lan".into(), section("dhcp", json!({"interface":"lan"}))),
                ("dns".into(), section("dnsmasq", json!({"port":"53"}))),
            ],
        );
        inner
            .running
            .insert("firewall".into(), vec![("defaults".into(), section("defaults", json!({"forward":"ACCEPT"})))]);
    }

    /// An extra physical socket, shared by the two factory WAN interfaces.
    pub fn lay_out_as_wifi_router(&self) {
        self.lay_out_as_an_access_point();
        let mut inner = self.inner();
        inner.received.insert(PORTS + 1, 0);
        inner.running.get_mut("network").unwrap().extend([
            ("wan".into(), section("interface", json!({"device":"wan","proto":"dhcp"}))),
            ("wan6".into(), section("interface", json!({"device":"@wan","proto":"dhcpv6"}))),
        ]);
    }

    /// A second radio, on 5 GHz, off as the first is at its first boot.
    pub fn add_a_5_ghz_radio(&self) {
        let mut inner = self.inner();
        let wireless = inner.running.get_mut("wireless").unwrap();
        wireless.push(("radio1".into(), section("wifi-device", json!({"type":"mac80211","band":"5g","disabled":"1"}))));
        let network = json!({"device":"radio1","mode":"ap","ssid":"OpenWrt"});
        wireless.push(("default_radio1".into(), section("wifi-iface", network)));
    }

    /// Whether an apply waits for its confirm.
    pub fn pending(&self) -> bool {
        self.inner().pending.is_some()
    }

    /// Serves its ubus over HTTP on `listener`.
    pub async fn serve_http(self, listener: TcpListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let me = self.clone();
            tokio::spawn(async move { me.connection(stream).await });
        }
    }

    /// Serves its ubus over HTTPS on `listener`, with a certificate self-signed at its first start,
    /// as its switch build's uhttpd does (`luci-ssl`).
    pub async fn serve_https(self, listener: TcpListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            // The certificate it shows now: a new one once it made one.
            let acceptor = tokio_rustls::TlsAcceptor::from(self.inner().certificate.0.clone());
            let me = self.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(stream).await {
                    me.connection(stream).await;
                }
            });
        }
    }

    async fn connection(&self, mut stream: impl AsyncRead + AsyncWrite + Unpin) {
        let Some((head, body)) = read_request(&mut stream).await else { return };
        if self.down() {
            return;
        }
        if head.starts_with("POST /cgi-bin/cgi-upload ") {
            let answer = self.upload(&body);
            let _ = stream.write_all(answer.as_bytes()).await;
            let _ = stream.shutdown().await;
            return;
        }
        let body = String::from_utf8_lossy(&body).into_owned();
        let unreached = {
            let mut inner = self.inner();
            // The request came in on its uplink; a busy port's device sent meanwhile too.
            let uplink = inner.uplink;
            if let Some(count) = uplink.and_then(|port| inner.received.get_mut(&port)) {
                *count += PACKETS_PER_REQUEST;
            }
            let chatter = inner.chatter.clone();
            for (port, packets) in chatter {
                *inner.received.entry(port).or_default() += packets;
            }
            (inner.faults.contains(&Fault::Unreached) && inner.pending.is_some(), inner.behind.clone())
        };
        let (unreached, behind) = unreached;
        // On its way, it crossed the switch it is plugged into.
        if let Some((upstream, port)) = behind {
            upstream.traffic_toward(port, PACKETS_PER_REQUEST);
        }
        if unreached {
            return;
        }
        if let Some(target) = head.split_whitespace().nth(1).filter(|t| t.starts_with("/cgi-bin/luci/")) {
            let answer = self.luci(&head, target, &body);
            let _ = stream.write_all(answer.as_bytes()).await;
            let _ = stream.shutdown().await;
            return;
        }
        let answer = match serde_json::from_str::<Value>(&body) {
            Ok(request) => self.answer(&request),
            Err(_) => json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } }),
        };
        self.tell_moved();
        // Its answer to the call that installs it was sent off before it goes down.
        if answer["result"] == json!([7]) {
            let image = self.inner().uploaded.take();
            if let Some(image) = image {
                self.sysupgrade(&image);
            }
        }
        let to_arm = self.inner().to_arm.take();
        if let Some(after) = to_arm {
            self.arm_rollback(after);
        }
        if answer.get("lost").is_some() {
            return;
        }
        let body = answer.to_string();
        let head = format!(
            "HTTP/1.0 200 OK\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(head.as_bytes()).await;
        let _ = stream.write_all(body.as_bytes()).await;
        let _ = stream.shutdown().await;
    }

    /// LuCI at `target` (#214), as its ucode dispatcher answers: its sign-in form at `/cgi-bin/luci/`,
    /// which sets the session's cookie, and luci-app-commands' `admin/system/commands`, whose page
    /// carries the session's token, and its `run/<id>`, which runs the command kept in `luci` for a
    /// signed-in session, posted with that token alone (#501). Only `bridge -j fdb show`
    /// runs, with the bridge's own addresses and what it learned, `iperf3 -s`, which serves nothing, and
    /// the router's Wi-Fi measurement (`wrenway_hearing`, #421), for a device on its Wi-Fi.
    fn luci(&self, head: &str, target: &str, body: &str) -> String {
        let reply = |status: &str, headers: &str, body: &str| {
            format!("HTTP/1.0 {status}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len())
        };
        let mut inner = self.inner();
        if target == "/cgi-bin/luci/" && head.starts_with("POST") {
            let fields = crate::request::form_fields(body);
            let field = |name: &str| fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default();
            let password = field("luci_password");
            if field("luci_username") != "root" || inner.password.as_ref().is_some_and(|p| *p != password) {
                return reply(
                    "403 Forbidden",
                    "Content-Type: text/html\r\n",
                    "<form>Invalid username and/or password!</form>",
                );
            }
            inner.tokens += 1;
            let token = format!("{:032x}", inner.tokens);
            let running = inner.running.clone();
            inner.sessions.insert(token.clone(), (running, Vec::new()));
            inner.log.push("luci login".into());
            let cookie = format!(
                "Set-Cookie: sysauth_https={token}; path=/cgi-bin/luci/; SameSite=strict; HttpOnly\r\nLocation: /cgi-bin/luci/\r\n"
            );
            return reply("302 Found", &cookie, "");
        }
        // The token of the session its cookie names: never the cookie's own value, as in LuCI.
        let token = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .filter(|(name, _)| name.eq_ignore_ascii_case("cookie"))
            .flat_map(|(_, value)| value.split(';').filter_map(|c| c.trim().split_once('=')))
            .find(|(n, session)| n.starts_with("sysauth") && inner.sessions.contains_key(*session))
            .map(|(_, session)| session.chars().rev().collect::<String>());
        let Some(rest) = target.strip_prefix("/cgi-bin/luci/admin/system/commands") else {
            return reply("404 Not Found", "", "");
        };
        let Some(token) = token else {
            return reply("403 Forbidden", "Content-Type: text/html\r\n", "<form>Authorization Required</form>");
        };
        if !inner.packages.contains("luci-app-commands") {
            return reply("404 Not Found", "", "");
        }
        if rest.is_empty() {
            let page = format!("<script>L = new LuCI({{ \"token\": \"{token}\", \"apply_holdoff\": 4 }});</script>");
            return reply("200 OK", "Content-Type: text/html\r\n", &page);
        }
        let Some(id) = rest.strip_prefix("/run/") else { return reply("404 Not Found", "", "") };
        if !head.starts_with("POST") {
            return reply("405 Method Not Allowed", "Allow: POST\r\n", "");
        }
        let fields = crate::request::form_fields(body);
        let field = |name: &str| fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        if field("token") != Some(token.as_str()) {
            return reply("403 Forbidden", "Content-Type: text/html\r\n", "<h2>Form token mismatch</h2>");
        }
        let argument = field("args").unwrap_or_default();
        let command =
            inner.running.get("luci").into_iter().flatten().find(|(n, s)| n == id && s.kind == "command").and_then(
                |(_, s)| {
                    let takes = argument.is_empty() || s.options.get("param") == Some(&json!("1"));
                    s.options.get("command").and_then(Value::as_str).filter(|_| takes).map(str::to_string)
                },
            );
        let Some(command) = command else { return reply("404 No such command", "", "") };
        inner.log.push(format!("luci command {id}"));
        let (exitcode, stdout, stderr) = if command.starts_with("/usr/bin/iperf3 -s ") {
            match inner.packages.contains("iperf3") {
                true => (0, String::new(), String::new()),
                false => (127, String::new(), "/usr/bin/iperf3: not found".into()),
            }
        } else if id == "wrenway_hearing" {
            (0, inner.hears(argument), String::new())
        } else if command != "/usr/sbin/bridge -j fdb show" {
            (127, String::new(), format!("{command}: not found"))
        } else if !inner.packages.contains("ip-bridge") {
            (127, String::new(), "/usr/sbin/bridge: not found".into())
        } else {
            let mut table: Vec<Value> = (1..=PORTS)
                .map(|p| {
                    json!({ "mac": format!("02:00:00:00:00:{:02x}", 0x30 + p), "ifname": format!("lan{p}"),
                        "vlan": 1, "flags": [], "master": "switch", "state": "permanent" })
                })
                .collect();
            // The box: every request the router makes comes in on its uplink.
            if let Some(uplink) = inner.uplink {
                table.push(json!({ "mac": BOX, "ifname": format!("lan{uplink}"), "vlan": 1, "flags": [],
                    "master": "switch", "state": "" }));
            }
            table.extend(inner.learned.iter().map(|(mac, port)| {
                json!({ "mac": mac, "ifname": format!("lan{port}"), "vlan": 1, "flags": [], "master": "switch", "state": "" })
            }));
            (0, Value::Array(table).to_string(), String::new())
        };
        let ran = json!({ "ok": true, "command": command, "stdout": stdout, "stderr": stderr, "exitcode": exitcode, "binary": false });
        reply("200 OK", "Content-Type: application/json\r\n", &ran.to_string())
    }

    fn answer(&self, request: &Value) -> Value {
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let params = request.get("params").and_then(Value::as_array).cloned().unwrap_or_default();
        let [session, object, method, args] = params.as_slice() else {
            return json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32602, "message": "Invalid params" } });
        };
        let (session, object, method) = (
            session.as_str().unwrap_or_default(),
            object.as_str().unwrap_or_default(),
            method.as_str().unwrap_or_default(),
        );
        let result = self.call(session, object, method, args);
        match result {
            Called::Result(status, data) => {
                let mut result = vec![json!(status)];
                result.extend(data);
                json!({ "jsonrpc": "2.0", "id": id, "result": result })
            }
            Called::Denied => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32002, "message": "Access denied" } })
            }
            // Not sent: the connection closes without an answer.
            Called::Lost => json!({ "lost": true }),
        }
    }

    fn call(&self, session: &str, object: &str, method: &str, args: &Value) -> Called {
        let mut inner = self.inner();
        let arg = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        if (object, method) == ("session", "login") {
            let (user, password) = (arg("username"), arg("password"));
            let takes = user == "root" && inner.password.as_ref().is_none_or(|p| *p == password);
            inner.log.push(format!("login {}", if takes { "taken" } else { "refused" }));
            if !takes {
                return Called::Result(6, None);
            }
            inner.tokens += 1;
            let token = format!("{:032x}", inner.tokens);
            let mut uci = vec!["get", "set", "add", "delete", "changes", "confirm"];
            if !inner.faults.contains(&Fault::NoApply) {
                uci.push("apply");
            }
            let acls = json!({
                "ubus": {
                    "uci": uci,
                    "luci": ["setPassword"],
                    "system": ["board", "reboot"],
                    "session": ["access", "login"],
                },
                "uci": { "network": ["read", "write"] },
            });
            let running = inner.running.clone();
            inner.sessions.insert(token.clone(), (running, Vec::new()));
            return Called::Result(0, Some(json!({ "ubus_rpc_session": token, "timeout": 300, "acls": acls })));
        }
        // As rpcd: anyone may ask whether their session has access, and is told.
        if (object, method) == ("session", "access") {
            return Called::Result(0, Some(json!({ "access": inner.sessions.contains_key(session) })));
        }
        if !inner.sessions.contains_key(session) {
            return Called::Denied;
        }
        match (object, method) {
            ("file", "read") if arg("path") == "/etc/firewall.user" => match &inner.firewall_file {
                Some(data) => Called::Result(0, Some(json!({"data":data}))),
                None => Called::Result(4, None),
            },
            ("file", "write") if arg("path") == "/etc/firewall.user" => {
                inner.firewall_file = Some(arg("data"));
                Called::Result(0, None)
            }
            ("file", "exec") if arg("command") == "/usr/sbin/nft" => {
                let device = inner
                    .running
                    .get("firewall")
                    .into_iter()
                    .flatten()
                    .find(|(name, _)| name == "wrenway_guard")
                    .and_then(|(_, section)| section.options.get("device"))
                    .and_then(Value::as_str)
                    .unwrap_or("0");
                // Its guard's rules load only with the kernel's bridge filtering (#214).
                let listing = if inner.packages.contains("kmod-nft-bridge") {
                    include_str!("openwrt-nft.json").replace("lan4", device)
                } else {
                    r#"{"nftables":[]}"#.to_string()
                };
                Called::Result(0, Some(json!({"code":0,"stdout":listing})))
            }
            ("file", "stat") => {
                let installed = match arg("path").as_str() {
                    "/usr/sbin/bridge" => inner.packages.contains("ip-bridge"),
                    "/usr/bin/iperf3" => inner.packages.contains("iperf3"),
                    "/usr/share/ucode/luci/controller/commands.uc" => inner.packages.contains("luci-app-commands"),
                    "/etc/modules.d/nft-bridge" => inner.packages.contains("kmod-nft-bridge"),
                    _ => false,
                };
                if installed { Called::Result(0, Some(json!({ "type": "file" }))) } else { Called::Result(4, None) }
            }
            ("file", "exec") if arg("command") == "/usr/libexec/package-manager-call" => {
                let params: Vec<String> = args
                    .get("params")
                    .and_then(Value::as_array)
                    .map(|p| p.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                inner.log.push(format!("package-manager-call {}", params.join(" ")));
                let told = match params.first().map(String::as_str) {
                    Some("update") if inner.faults.contains(&Fault::NoFeed) => {
                        json!({ "code": 4, "pkmcmd": "apk update ", "stderr": "WARNING: fetching failed" })
                    }
                    Some("update") => json!({ "code": 0, "pkmcmd": "apk update ", "stdout": "OK" }),
                    Some("remove") => {
                        for package in &params[1..] {
                            inner.packages.remove(package);
                        }
                        json!({ "code": 0, "pkmcmd": "apk del", "stdout": "OK" })
                    }
                    Some("install") if inner.faults.contains(&Fault::NoFeed) => {
                        json!({ "code": 1, "pkmcmd": "apk add", "stderr": "ERROR: unable to select packages" })
                    }
                    Some("install") => {
                        inner.packages.extend(params[1..].iter().cloned());
                        json!({ "code": 0, "pkmcmd": "apk add", "stdout": "OK" })
                    }
                    _ => json!({ "code": 1, "stderr": "Usage" }),
                };
                Called::Result(0, Some(json!({ "code": 0, "stdout": format!("{told}\n") })))
            }
            ("network.device", "status") => {
                let busy = inner.busy.clone();
                for (port, packets) in busy {
                    *inner.received.entry(port).or_default() += packets;
                }
                Called::Result(0, Some(inner.devices()))
            }
            ("system", "board") => {
                let (version, revision) = &inner.version;
                Called::Result(
                    0,
                    Some(json!({
                        "hostname": "OpenWrt",
                        "model": "Example 4-port switch",
                        "board_name": "example,switch-4",
                        "rootfs_type": "squashfs",
                        "release": {
                            "distribution": "OpenWrt",
                            "version": version,
                            "revision": revision,
                            "target": "x86/64",
                            "description": format!("OpenWrt {version} {revision}"),
                        },
                    })),
                )
            }
            // One with a radio (`lay_out_as_an_access_point`) has the basic `wpad` of OpenWrt's own images,
            // with no RADIUS client (#434), and its radio is up as soon as it is configured.
            ("luci", "getFeatures") => {
                let full = inner.packages.contains("wpad-openssl");
                Called::Result(0, Some(json!({ "hostapd": { "eap": full, "11r": true, "sae": true, "acs": true } })))
            }
            ("luci-rpc", "getWirelessDevices") => Called::Result(0, Some(inner.radios())),
            ("iwinfo", "assoclist") => {
                let on = |phone: &Phone| format!("radio{}-ap0", phone.radio) == arg("device");
                let results = inner.phones.iter().filter(|(_, phone)| on(phone));
                let results: Vec<Value> =
                    results.map(|(mac, phone)| json!({ "mac": mac, "signal": phone.signal_dbm })).collect();
                Called::Result(0, Some(json!({ "results": results })))
            }
            (_, "del_client") if object.starts_with("hostapd.") => {
                let ban = args.get("ban_time").and_then(Value::as_u64).unwrap_or(0);
                inner.log.push(format!("{object} del_client {} ban {ban}", arg("addr")));
                Called::Result(0, None)
            }
            ("rpc-sys", "packagelist")
                if inner.faults.contains(&Fault::NoPackageList)
                    && !inner.packages.contains("luci-app-attendedsysupgrade") =>
            {
                Called::Denied
            }
            ("rpc-sys", "packagelist") => {
                let first = ["base-files", "luci-base", "rpcd-mod-rpcsys"].map(str::to_string);
                let all = first.into_iter().chain(inner.packages.iter().cloned());
                let packages: Map<String, Value> = all.map(|name| (name, json!("1.0-r1"))).collect();
                Called::Result(0, Some(json!({ "packages": packages })))
            }
            ("system", "validate_firmware_image") => {
                let valid = inner.takes_uploaded(&arg("path"));
                Called::Result(
                    0,
                    Some(json!({ "tests": { "fwtool_device_match": valid }, "valid": valid, "forceable": false,
                        "allow_backup": true })),
                )
            }
            ("file", "exec") if arg("command") == "/sbin/sysupgrade" => {
                let params: Vec<&str> =
                    args["params"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                match params.as_slice() {
                    ["--test", path] => {
                        let code = if inner.takes_uploaded(path) { 0 } else { 1 };
                        Called::Result(0, Some(json!({ "code": code, "stderr": "" })))
                    }
                    // It goes down before the command ends: rpcd answers a timeout.
                    [path] if inner.takes_uploaded(path) => Called::Result(7, None),
                    _ => Called::Result(0, Some(json!({ "code": 1, "stderr": "Image check failed." }))),
                }
            }
            ("luci", "setPassword") => {
                inner.log.push("setPassword".into());
                if arg("username") != "root" {
                    return Called::Result(4, None);
                }
                if !inner.faults.contains(&Fault::Password) {
                    inner.password = Some(arg("password"));
                }
                if inner.faults.contains(&Fault::PasswordUnanswered) && !arg("password").is_empty() {
                    return Called::Lost;
                }
                Called::Result(0, Some(json!({ "result": true })))
            }
            ("uci", method) => inner.uci(session, method, args),
            _ => Called::Denied,
        }
    }

    /// Done with its changes: puts back what apply `which` changed, unless it was confirmed.
    fn roll_back(&self, which: u64) {
        self.roll_back_locked(which);
        self.tell_moved();
    }

    fn roll_back_locked(&self, which: u64) {
        let mut inner = self.inner();
        if let Some((before, apply)) = inner.pending.take() {
            if apply == which {
                let was = management_of(&inner.running);
                inner.running = before;
                if management_of(&inner.running) != was {
                    inner.moved = Some(management_of(&inner.running));
                }
                // Each session read what was applied; now it reads what runs again.
                let running = inner.running.clone();
                for (staged, changes) in inner.sessions.values_mut() {
                    *staged = running.clone();
                    changes.clear();
                }
                inner.log.push("rolled back".into());
            } else {
                inner.pending = Some((before, apply));
            }
        }
    }
}

enum Called {
    Result(u64, Option<Value>),
    Denied,
    /// It did what was asked, but its answer is lost.
    Lost,
}

impl Inner {
    /// Whether the image put on it at `path` is one it takes.
    fn takes_uploaded(&self, path: &str) -> bool {
        path == "/tmp/firmware.bin"
            && !self.faults.contains(&Fault::RefusesImage)
            && self.uploaded.as_ref().is_some_and(|image| crate::makers::read_image(image, "openwrt").is_some())
    }

    /// `network.device status`, as netifd answers it: each front port, its link and speed (`1000F`)
    /// and its received-packet count, and the bridge with its VLAN device.
    fn devices(&self) -> Value {
        let mut all = Map::new();
        for port in 1..=PORTS {
            let up = self.carrier.contains(&port);
            all.insert(
                format!("lan{port}"),
                json!({
                    "external": false,
                    "present": true,
                    "type": "Network device",
                    "up": true,
                    "carrier": up,
                    "speed": if up { "1000F" } else { "-1F" },
                    "statistics": {
                        "rx_packets": self.received.get(&port).copied().unwrap_or(0),
                        "tx_packets": self.sent.get(&port).copied().unwrap_or(0),
                    },
                }),
            );
        }
        if let Some(count) = self.received.get(&(PORTS + 1)) {
            all.insert(
                "wan".into(),
                json!({"carrier":self.carrier.contains(&(PORTS + 1)), "statistics":{"rx_packets":count}}),
            );
        }
        let members: Vec<String> = (1..=PORTS).map(|p| format!("lan{p}")).collect();
        let total: u64 = self.received.values().sum();
        let named = |(_, s): &&(String, Section)| s.options.get("name") == Some(&json!("br-lan"));
        let router = self.running.get("network").is_some_and(|all| all.iter().find(named).is_some());
        all.insert(
            if router { "br-lan" } else { "switch" }.into(),
            json!({
                "type": "bridge",
                "up": true,
                "carrier": true,
                "bridge-members": members,
                "statistics": { "rx_packets": total, "tx_packets": 0 },
            }),
        );
        all.insert("switch.1".into(), json!({ "type": "VLAN", "up": true, "carrier": true }));
        Value::Object(all)
    }

    /// What the router's Wi-Fi measurement tells of the device `address`: nothing where radio
    /// measurement is off, or it isn't on its Wi-Fi.
    fn hears(&mut self, asked: &str) -> String {
        let (address, send_off) = asked.split_once(' ').map_or((asked, false), |(address, _)| (address, true));
        let since_start = |at: tokio::time::Instant| at.duration_since(*STARTED).as_secs_f64() + 1.0;
        let up = since_start(tokio::time::Instant::now());
        let done = format!("done {up:.2}\n");
        let network = format!("default_radio{}", self.phones.get(address).map_or(0, |phone| phone.radio));
        let wireless = self.running.get("wireless").into_iter().flatten();
        let measures = wireless.clone().any(|(n, s)| *n == network && s.options.get("ieee80211k") == Some(&json!("1")));
        let Some(phone) = self.phones.get(address).filter(|_| measures) else { return done };
        let on = bssid(&self.radio_address, phone.radio == 1);
        if send_off {
            let sent_off = format!("on {on} {} 1\noff\n{done}", phone.signal_dbm);
            self.log.push(format!("hostapd.radio{}-ap0 del_client {address} ban 0", phone.radio));
            self.sent_off.insert(address.into(), tokio::time::Instant::now());
            return sent_off;
        }
        let scanned =
            if phone.scans_to_join { self.sent_off.get(address).copied().map_or(1.0, since_start) } else { up };
        let mut told = format!("on {on} {0} 1\non {on} {0} 2\n", phone.signal_dbm);
        for (bssid, signal_dbm) in phone.hears.iter().flatten() {
            let report = json!({ "beacon-report": { "address": address, "bssid": bssid, "rep-mode": 0,
                "rcpi": (signal_dbm + 110) * 2, "start-time": (scanned * 1e6) as u64, "report": "" } });
            told += &format!("told {up:.2} {report}\n");
        }
        told + &done
    }

    /// Each radio, with the networks it serves, as LuCI tells them.
    fn radios(&self) -> Value {
        let wireless = self.running.get("wireless").into_iter().flatten();
        let (radios, rest): (Vec<_>, Vec<_>) = wireless.partition(|(_, s)| s.kind == "wifi-device");
        let (serves, others): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(_, s)| s.kind == "wifi-iface");
        let stations_all: Vec<_> = others.into_iter().filter(|(_, s)| s.kind == "wifi-station").collect();
        let on = |s: &Section| s.options.get("disabled").and_then(Value::as_str) != Some("1");
        let told = radios.into_iter().map(|(radio, device)| {
            let interfaces: Vec<Value> = serves
                .iter()
                .filter(|(_, s)| s.options.get("device") == Some(&json!(radio)) && on(s))
                .map(|(iface_name, s)| {
                    let stations: Vec<Value> = stations_all
                        .iter()
                        .filter(|(_, st)| match st.options.get("iface") {
                            Some(Value::Array(list)) if !list.is_empty() => {
                                list.iter().any(|v| v.as_str() == Some(iface_name.as_str()))
                            }
                            Some(Value::String(one)) if !one.is_empty() => one == iface_name,
                            _ => true,
                        })
                        .map(|(name, st)| json!({ "section": name, "config": st.options }))
                        .collect();
                    let five = device.options.get("band") == Some(&json!("5g"));
                    let (channel, frequency) = if five { (36, 5180) } else { (6, 2437) };
                    let iwinfo = json!({ "ssid": s.options.get("ssid"), "bssid": bssid(&self.radio_address, five),
                        "channel": channel, "frequency": frequency });
                    json!({
                        "section": iface_name,
                        "ifname": format!("{radio}-ap0"),
                        "config": s.options,
                        "stations": stations,
                        "iwinfo": iwinfo,
                    })
                })
                .collect();
            (radio.clone(), json!({ "up": on(device), "pending": false, "interfaces": interfaces }))
        });
        Value::Object(told.collect())
    }

    fn uci(&mut self, session: &str, method: &str, args: &Value) -> Called {
        let arg = |name: &str| args.get(name).and_then(Value::as_str).unwrap_or_default().to_string();
        let (config, name) = (arg("config"), arg("section"));
        let faults = self.faults.clone();
        let Some((staged, changes)) = self.sessions.get_mut(session) else { return Called::Denied };
        let found = |staged: &Configs, name: &str| -> Option<(String, Section)> {
            let sections = staged.get(&config)?;
            match name.strip_prefix('@').and_then(|r| r.split_once('[')) {
                Some((kind, index)) => {
                    let index: usize = index.trim_end_matches(']').parse().ok()?;
                    sections.iter().filter(|(_, s)| s.kind == kind).nth(index).cloned()
                }
                None => sections.iter().find(|(n, _)| n == name).cloned(),
            }
        };
        let shown = |name: &str, s: &Section| {
            let mut values = s.options.clone();
            values.insert(".anonymous".into(), json!(s.anonymous));
            values.insert(".type".into(), json!(s.kind));
            values.insert(".name".into(), json!(name));
            Value::Object(values)
        };
        match method {
            "get" => {
                if !name.is_empty() {
                    return match found(staged, &name) {
                        Some((n, s)) => Called::Result(0, Some(json!({ "values": shown(&n, &s) }))),
                        None => Called::Result(4, None),
                    };
                }
                let kind = arg("type");
                let all: Map<String, Value> = staged
                    .get(&config)
                    .into_iter()
                    .flatten()
                    .filter(|(_, s)| kind.is_empty() || s.kind == kind)
                    .map(|(n, s)| (n.clone(), shown(n, s)))
                    .collect();
                if all.is_empty() && !staged.contains_key(&config) {
                    return Called::Result(4, None);
                }
                if all.is_empty() {
                    return Called::Result(5, None);
                }
                Called::Result(0, Some(json!({ "values": all })))
            }
            "add" => {
                let kind = arg("type");
                if kind == "bridge-vlan" && faults.contains(&Fault::Vlans) {
                    return Called::Result(6, None);
                }
                let mut new = section(&kind, args.get("values").cloned().unwrap_or(json!({})));
                let name = match arg("name") {
                    n if n.is_empty() => {
                        new.anonymous = true;
                        format!("cfg{:06x}", changes.len() + 1)
                    }
                    n => n,
                };
                if found(staged, &name).is_some() {
                    return Called::Result(2, None);
                }
                staged.entry(config.clone()).or_default().push((name.clone(), new));
                changes.push(json!(["add", config, name, kind]));
                self.log.push(format!("uci add {config} {kind} {name}"));
                Called::Result(0, Some(json!({ "section": name })))
            }
            "set" => {
                let Some((real, _)) = found(staged, &name) else { return Called::Result(4, None) };
                let values = args.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
                // As OpenWrt's: an empty list is an invalid argument.
                if values.values().any(|v| v.as_array().is_some_and(Vec::is_empty)) {
                    return Called::Result(2, None);
                }
                if faults.contains(&Fault::Ports) && values.contains_key("ports") {
                    return Called::Result(0, None);
                }
                if let Some((_, s)) = staged.get_mut(&config).and_then(|all| all.iter_mut().find(|(n, _)| *n == real)) {
                    for (option, value) in &values {
                        s.options.insert(option.clone(), value.clone());
                        changes.push(json!(["set", config, real, option, value]));
                    }
                }
                let options: Vec<&String> = values.keys().collect();
                self.log.push(format!("uci set {config} {real} {options:?}"));
                Called::Result(0, None)
            }
            "delete" => {
                let Some((real, _)) = found(staged, &name) else { return Called::Result(4, None) };
                let options: Vec<String> = args
                    .get("options")
                    .and_then(Value::as_array)
                    .map(|o| o.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let all = staged.entry(config.clone()).or_default();
                if options.is_empty() {
                    all.retain(|(n, _)| *n != real);
                } else if let Some((_, s)) = all.iter_mut().find(|(n, _)| *n == real) {
                    // As OpenWrt's: none of them there is not found.
                    if !options.iter().any(|o| s.options.contains_key(o)) {
                        return Called::Result(4, None);
                    }
                    for option in &options {
                        s.options.remove(option);
                    }
                }
                changes.push(json!(["remove", config, real]));
                self.log.push(format!("uci delete {config} {real} {options:?}"));
                Called::Result(0, None)
            }
            "changes" => {
                let mut by_config: Map<String, Value> = Map::new();
                for change in changes.iter() {
                    let config = change.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
                    let entry = by_config.entry(config).or_insert_with(|| json!([]));
                    if let Some(list) = entry.as_array_mut() {
                        list.push(change.clone());
                    }
                }
                Called::Result(0, Some(json!({ "changes": by_config })))
            }
            "apply" => {
                if faults.contains(&Fault::NoApply) {
                    return Called::Denied;
                }
                if changes.is_empty() {
                    return Called::Result(5, None);
                }
                if self.pending.is_some() {
                    return Called::Result(6, None);
                }
                let before = std::mem::replace(&mut self.running, staged.clone());
                changes.clear();
                self.applies += 1;
                let timeout = args.get("timeout").and_then(Value::as_u64).unwrap_or(30);
                let rollback = args.get("rollback").and_then(Value::as_bool).unwrap_or(false);
                self.log.push(format!("uci apply rollback {rollback}"));
                let (was, now) = (management_of(&before), management_of(&self.running));
                if was != now {
                    self.moved = Some(now);
                }
                if rollback {
                    self.pending = Some((before, self.applies));
                    if self.keeps_time {
                        self.to_arm = Some(Duration::from_secs(timeout));
                    }
                    return Called::Result(0, Some(json!({ "rollback_in": timeout, "apply": self.applies })));
                }
                // Without a rollback, saved at once.
                self.saved = Some(self.running.clone());
                Called::Result(0, None)
            }
            "confirm" => {
                self.log.push("uci confirm".into());
                if faults.contains(&Fault::Save) || self.pending.take().is_none() {
                    return Called::Result(5, None);
                }
                self.saved = Some(self.running.clone());
                Called::Result(0, None)
            }
            _ => Called::Denied,
        }
    }
}

impl OpenWrt {
    /// Arms the rollback of the apply waiting for its confirm, if any: it puts its changes back once
    /// `after` has passed unless it was confirmed by then. The fake doesn't keep time on its own: a
    /// test arms it as its apply was made, or rolls back at once with [`OpenWrt::time_out`].
    pub fn arm_rollback(&self, after: Duration) {
        let Some(which) = self.inner().pending.as_ref().map(|(_, apply)| *apply) else { return };
        let me = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            me.roll_back(which);
        });
    }

    /// Its rollback's time ran out: the apply waiting for its confirm is put back.
    pub fn time_out(&self) {
        let which = self.inner().pending.as_ref().map(|(_, apply)| *apply);
        if let Some(which) = which {
            self.roll_back(which);
        }
    }
}

/// The head and the body of the one HTTP request on `stream`.
async fn read_request(stream: &mut (impl AsyncRead + Unpin)) -> Option<(String, Vec<u8>)> {
    let mut bytes = Vec::new();
    let mut buffer = [0u8; 4096];
    let head_end = loop {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..n]);
        if let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if bytes.len() > 65_536 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..head_end]).to_ascii_lowercase();
    let length: usize =
        head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    while bytes.len() < head_end + length {
        let n = stream.read(&mut buffer).await.ok()?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..n]);
    }
    Some((String::from_utf8_lossy(&bytes[..head_end]).into_owned(), bytes[head_end..].to_vec()))
}

/// The VLAN its management is on by `configs`, off the LAN: its interface `lan` on its bridge's VLAN
/// N by DHCP, as an adoption moves it. `None` on the LAN.
fn management_of(configs: &Configs) -> Option<u16> {
    let lan = configs.get("network")?.iter().find(|(name, _)| name == "lan").map(|(_, s)| s)?;
    let text = |option: &str| lan.options.get(option).and_then(Value::as_str);
    let vlan: u16 = text("device")?.rsplit_once('.')?.1.parse().ok()?;
    (vlan != 1 && text("proto") == Some("dhcp")).then_some(vlan)
}
