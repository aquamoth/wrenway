//! A Zyxel NWA50AX PRO on its standalone firmware, V7.10(ACGE.4), as the captures on the
//! `research/nwa50ax-pro-capture` and `research/nwa50ax-pro-radius-and-reboot` branches show it
//! (#241, #249), committed beside its driver in `crates/drivers/zyxel-nwa/transcripts/`: its CLI over
//! SSH, signed in as `admin`, with the forced first password change at a sign-in with the password
//! on its label, a running and a saved configuration (`write` saves, `reboot` drops what wasn't
//! saved), and the answers and error lines the unit gave.
//!
//! Its factory running configuration is the captured one. The commands it takes are those the
//! captures show the unit take, and those the driver sends that the unit's help lists but no
//! capture shows taken (`netconf inactivate`, `manager ap ac-discovery disable`, a slot's `activate`
//! and `no activate`), which it takes as the help says; and `manager ap vlan vlan-id N tag|untag`,
//! which the lab saw taken and the driver never sends (#291), as an owner may type it. No
//! `dot11r` line: the driver never sends one (it can leave the network open on this firmware), so
//! the fake takes none. Anything else is the unit's parse error.
//!
//! Its FTP server ([`ftp`]) takes newer firmware as its CLI reference says (#416): turned on, an
//! image put in its root is checked and installed, and it restarts into it, dropping what wasn't
//! saved as a restart does.
//!
//! Its own `iperf3` server (#417), `iperf server` at the privileged prompt, stands until its session ends,
//! as in `transcripts/v7.12-acge.1/iperf.txt`, and takes a run a moment after it started. Nothing listens.
//!
//! It records what was typed ([`ZyxelNwa::log`]) and
//! can be told to refuse a command or to behave otherwise ([`Fault`]).

mod ftp;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use russh::{
    Channel, ChannelId,
    keys::{HashAlg, PrivateKey, ssh_key::private::Ed25519Keypair},
    server::{self, Auth, Msg, Session},
};
use tokio::time::Instant;

/// What the unit's captured factory running configuration is.
const FACTORY: &str = include_str!("../../drivers/zyxel-nwa/transcripts/v7.10-acge.4/factory-running.txt");
/// The parse error the unit gives for a command it doesn't know.
const PARSE_ERROR: &str = "% (after '{}'): Parse error\nretval = -1\nERROR: Parse error/command not found!";

/// How long after its `iperf3` server started its first run is over.
const RUN: Duration = Duration::from_millis(300);

/// Something to make the fake do otherwise than the unit did in the captures.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fault {
    /// Refuse every command that starts with this, with the unit's parse error.
    Refuse(String),
    /// Stay at the prompt after the forced password change, rather than end the session.
    StaysAfterPasswordChange,
    /// Answer no sign-in, nor anything typed, from the moment it is set: the router no longer
    /// reaches it, as if it were unplugged.
    Unreached,
    /// Take this long, in milliseconds, to come back to a prompt on leaving a radio, SSID or
    /// security profile, printing `Setup …` lines meanwhile, and one more after the prompt: as a
    /// unit reconfiguring its radios does.
    SlowRadios(u64),
    /// Take this long, in milliseconds, to come back to a prompt after a command that starts with
    /// this, such as `wlan slot2`, printing `Setup …` lines meanwhile, and one more after the
    /// prompt: as a unit entering a radio right after it came back did.
    SlowToEnter(String, u64),
    /// Answer nothing, not even its echo or a prompt, to the next this many commands that start
    /// with this, such as `show running-config`, the session left open: as a lab unit busy with a
    /// radio change did once (#297).
    Misses(String, u32),
    /// Take this long, in milliseconds, before it reads an image put on it: what the router does to the
    /// connection meanwhile, it finds then.
    SlowToTake(u64),
    /// Find every image put on it invalid (#416).
    RefusesImage,
    /// Fail an upgrade: it starts again on the version it had.
    KeepsOldFirmware,
    /// Break at an upgrade: it never answers again.
    BrokenByUpgrade,
}

/// One top-level line of the configuration and the lines of its block.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Block {
    head: String,
    body: Vec<String>,
}

/// Everything the unit keeps: its running and saved state.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Kept {
    config: Vec<Block>,
    /// The admin password; `None` while it is the one on its label, which must be changed.
    admin: Option<String>,
    netconf: bool,
}

struct Inner {
    label: String,
    running: Kept,
    saved: Kept,
    standalone: bool,
    registered: bool,
    /// Set up already, by hand or by its web wizard: `show wizard status` isn't `default`.
    set_up: bool,
    /// Each security profile's mode as `show wlan-security-profile` says it: the last one typed,
    /// whatever its running configuration has since.
    shown_security: BTreeMap<String, String>,
    /// The passwords tried at its sign-in, right or wrong.
    sign_ins: u32,
    /// How it shows it locked sign-in, while it does.
    lockout: Option<Lockout>,
    /// The wrong passwords that lock it, and how it shows it then; and how many it was given. As
    /// the unit at its factory settings (`users retry-count 5`, [`RETRY_COUNT`]) unless told
    /// otherwise; it stays locked until told, where the unit locks for a while (`users
    /// lockout-period 30`), so that a router that keeps trying a wrong password is caught (#296).
    locks_after: Option<(u32, Lockout)>,
    wrong: u32,
    stations: Vec<(String, i32)>,
    faults: BTreeSet<Fault>,
    /// How many commands it answered nothing to ([`Fault::Misses`]).
    missed: u32,
    log: Vec<String>,
    reboots: u32,
    /// Raised at every restart and management move: a session of an older one is cut off.
    generation: u64,
    on_management: Option<Arc<dyn Fn(Option<u16>) + Send + Sync>>,
    /// Its firmware, as `show version` tells it.
    version: String,
    ftp: ftp::Server,
    /// Whether its `iperf3` server stands, and how often it did.
    iperf: bool,
    iperf_starts: u32,
    /// How long a restart for an upgrade takes, and until when it is down for one.
    restart_takes: Duration,
    down_until: Option<Instant>,
}

/// How a unit shows it locked sign-in after too many wrong passwords (`users retry-count`), as a
/// lab unit on `V7.10(ACGE.4)` did (`transcripts/v7.10-acge.4/lockout.txt`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lockout {
    /// A new connection gets the line `Not allowed at this time` instead of its SSH banner, and is
    /// closed.
    Banner,
    /// A new connection is offered sign-in by public key alone.
    PublicKeyOnly,
}

/// The wrong passwords in a row that lock a unit at its factory settings (`users retry-count 5`).
pub const RETRY_COUNT: u32 = 5;

/// The line a locked unit sends a new connection instead of its SSH banner.
pub const NOT_ALLOWED: &str = "Not allowed at this time";

/// The fake unit. Clones share it.
#[derive(Clone)]
pub struct ZyxelNwa {
    inner: Arc<Mutex<Inner>>,
    key: Arc<PrivateKey>,
    /// The certificate it made itself, `default`: what its web and FTP servers show.
    certificate: Arc<(Arc<rustls::ServerConfig>, Vec<u8>)>,
}

fn parse(text: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with("show ") || trimmed.ends_with('#') {
            continue;
        }
        if line.starts_with(' ') {
            if let Some(block) = blocks.last_mut() {
                block.body.push(trimmed.to_string());
            }
        } else {
            blocks.push(Block { head: trimmed.to_string(), body: Vec::new() });
        }
    }
    blocks
}

fn render(config: &[Block]) -> String {
    let mut out = String::from("!\n!\n");
    for block in config {
        out.push_str(&block.head);
        out.push('\n');
        for line in &block.body {
            out.push(' ');
            out.push_str(line);
            out.push('\n');
        }
        out.push_str("!\n");
    }
    out
}

/// The words of a body line that a later line of the same words replaces.
fn key_of(line: &str) -> String {
    let words: Vec<&str> = line.split_whitespace().collect();
    let take = match words.as_slice() {
        ["ssid", "profile", ..] => 3,
        ["server-auth", ..] | ["mac-auth", ..] => 2,
        _ => 1,
    };
    words.iter().take(take).copied().collect::<Vec<_>>().join(" ")
}

impl Default for ZyxelNwa {
    fn default() -> Self {
        Self::factory("label-password", 1)
    }
}

impl ZyxelNwa {
    /// A unit at its factory settings, the password on its label `label`, its host key made from
    /// `seed` (another seed, another unit).
    pub fn factory(label: &str, seed: u8) -> ZyxelNwa {
        let config = parse(FACTORY);
        let kept = Kept { config, admin: None, netconf: true };
        let keypair = Ed25519Keypair::from_seed(&[seed; 32]);
        ZyxelNwa {
            inner: Arc::new(Mutex::new(Inner {
                label: label.into(),
                running: kept.clone(),
                saved: kept,
                standalone: true,
                registered: false,
                set_up: false,
                shown_security: BTreeMap::new(),
                sign_ins: 0,
                lockout: None,
                locks_after: Some((RETRY_COUNT, Lockout::Banner)),
                wrong: 0,
                stations: Vec::new(),
                faults: BTreeSet::new(),
                missed: 0,
                log: Vec::new(),
                reboots: 0,
                generation: 0,
                on_management: None,
                version: "V7.10(ACGE.4)".into(),
                ftp: ftp::Server::default(),
                iperf: false,
                iperf_starts: 0,
                restart_takes: Duration::from_millis(300),
                down_until: None,
            })),
            certificate: Arc::new(crate::gs1900::web::self_signed_with_der("nwa50ax-pro")),
            key: Arc::new(PrivateKey::from(keypair)),
        }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The fingerprint of its host key, as the driver pins it: `SHA256:…`.
    pub fn pin(&self) -> String {
        self.key.public_key().fingerprint(HashAlg::Sha256).to_string()
    }

    pub fn fail_at(&self, fault: Fault) {
        self.inner().faults.insert(fault);
    }

    /// Whether it answers nothing to `typed` ([`Fault::Misses`]): one fewer to miss then.
    fn misses(&self, typed: &str) -> bool {
        let mut inner = self.inner();
        let typed = typed.trim();
        let Some(Fault::Misses(prefix, times)) =
            inner.faults.iter().find(|f| matches!(f, Fault::Misses(p, _) if typed.starts_with(p.as_str()))).cloned()
        else {
            return false;
        };
        inner.missed += 1;
        inner.faults.remove(&Fault::Misses(prefix.clone(), times));
        if times > 1 {
            inner.faults.insert(Fault::Misses(prefix, times - 1));
        }
        true
    }

    /// How many commands it answered nothing to ([`Fault::Misses`]).
    pub fn missed(&self) -> u32 {
        self.inner().missed
    }

    /// Every fault it was given is over.
    pub fn heal(&self) {
        self.inner().faults.clear();
    }

    /// Managed from Nebula, as a unit claimed there is.
    pub fn in_nebula(&self) {
        let mut inner = self.inner();
        inner.standalone = false;
        inner.registered = true;
    }

    /// Its security profile `profile` loses its `mode` line, in its running and its saved
    /// configuration, while `show wlan-security-profile` still says the mode it had: as both lab
    /// units did after 802.11r was set in a WPA2-PSK profile and they restarted, beaconing open.
    pub fn lose_security(&self, profile: &str) {
        let mut inner = self.inner();
        let inner = &mut *inner;
        let head = format!("wlan-security-profile {profile}");
        for config in [&mut inner.running.config, &mut inner.saved.config] {
            if let Some(block) = config.iter_mut().find(|b| b.head == head) {
                block.body.retain(|l| !l.starts_with("mode "));
            }
        }
    }

    /// What `command` prints in configure mode, as typed by hand.
    pub fn shows(&self, command: &str) -> String {
        self.command(&mut Mode::Config, command).0
    }

    /// How many passwords were tried at its sign-in, right or wrong.
    pub fn sign_ins(&self) -> u32 {
        self.inner().sign_ins
    }

    /// It locks sign-in now, shown `how`; `None`: the lockout lifts.
    pub fn lock_out(&self, how: Option<Lockout>) {
        let mut inner = self.inner();
        inner.lockout = how;
        inner.wrong = 0;
    }

    /// It locks sign-in at the `wrong`th wrong password from now: that refusal leaves sign-in by
    /// public key alone on its connection, and from then on it shows its lockout `then`.
    pub fn locks_after(&self, wrong: u32, then: Lockout) {
        let mut inner = self.inner();
        inner.locks_after = Some((wrong, then));
        inner.wrong = 0;
    }

    /// Its admin password changed by hand to `password`, saved: the one on its label no longer
    /// signs in, and no new password is asked for.
    pub fn password_changed_by_hand(&self, password: &str) {
        let mut inner = self.inner();
        inner.running.admin = Some(password.into());
        inner.saved.admin = Some(password.into());
    }

    /// Factory reset by its owner (#296): running and saved, its settings and its admin password as
    /// they came from the factory, the password on its label to be changed at the next sign-in; its
    /// sessions cut off. Its host key stays.
    pub fn factory_reset(&self) {
        let mut inner = self.inner();
        let kept = Kept { config: parse(FACTORY), admin: None, netconf: true };
        inner.running = kept.clone();
        inner.saved = kept;
        inner.standalone = true;
        inner.registered = false;
        inner.set_up = false;
        inner.shown_security.clear();
        inner.lockout = None;
        inner.wrong = 0;
        inner.generation += 1;
        if let Some(f) = inner.on_management.clone() {
            drop(inner);
            f(None);
        }
    }

    /// It runs `version`, as one upgraded by hand.
    pub fn set_version(&self, version: &str) {
        self.inner().version = version.into();
    }

    /// The version it runs.
    pub fn version(&self) -> String {
        self.inner().version.clone()
    }

    /// Every restart for an upgrade takes `takes` from now on.
    pub fn restarts_in(&self, takes: Duration) {
        self.inner().restart_takes = takes;
    }

    /// Whether its FTP server is on.
    pub fn ftp_on(&self) -> bool {
        self.inner().ftp.active
    }

    /// Whether its `iperf3` server stands.
    pub fn iperf_stands(&self) -> bool {
        self.inner().iperf
    }

    /// How many times its `iperf3` server started.
    pub fn iperf_starts(&self) -> u32 {
        self.inner().iperf_starts
    }

    /// Starts its `iperf3` server, unless one stands or it refuses to: whether it did.
    fn starts_iperf(&self) -> bool {
        let mut inner = self.inner();
        let refused =
            inner.faults.iter().any(|f| matches!(f, Fault::Refuse(p) if "iperf server".starts_with(p.as_str())));
        let starts = !inner.iperf && !refused;
        inner.iperf |= starts;
        inner.iperf_starts += u32::from(starts);
        starts
    }

    /// Installs the image of `version`: it goes down, and is back on it, what wasn't saved gone.
    fn upgrades_to(&self, version: &str) {
        let mut inner = self.inner();
        let broken = inner.faults.contains(&Fault::BrokenByUpgrade);
        let takes = if broken { Duration::from_secs(1 << 30) } else { inner.restart_takes };
        inner.down_until = Some(Instant::now() + takes);
        if !inner.faults.contains(&Fault::KeepsOldFirmware) {
            inner.version = version.into();
        }
        inner.running = inner.saved.clone();
        inner.ftp.active = false;
        inner.ftp.tls_required = false;
        inner.reboots += 1;
        inner.generation += 1;
    }

    fn down(&self) -> bool {
        self.inner().down_until.is_some_and(|until| Instant::now() < until)
    }

    /// Set up already, by hand or by its web wizard.
    pub fn set_up_already(&self) {
        self.inner().set_up = true;
    }

    /// Its Wi-Fi clients: each hardware address and its signal in dBm.
    pub fn stations(&self, stations: &[(&str, i32)]) {
        self.inner().stations = stations.iter().map(|(m, d)| (m.to_string(), *d)).collect();
    }

    /// `f` is called each time its management VLAN moves: with the VLAN when tagged, `None` when
    /// back on VLAN 1 untagged.
    pub fn on_management(&self, f: impl Fn(Option<u16>) + Send + Sync + 'static) {
        self.inner().on_management = Some(Arc::new(f));
    }

    /// Its admin password as it is running, if it was changed from the one on its label.
    pub fn password(&self) -> Option<String> {
        self.inner().running.admin.clone()
    }

    /// Its running configuration, as `show running-config` prints it.
    pub fn running_config(&self) -> String {
        render(&self.inner().running.config)
    }

    /// Its saved configuration, as it would come back after a restart.
    pub fn saved_config(&self) -> String {
        render(&self.inner().saved.config)
    }

    /// Whether everything running is saved.
    pub fn saved(&self) -> bool {
        let inner = self.inner();
        inner.running == inner.saved
    }

    /// Whether cloud management (NETCONF) is on, running.
    pub fn netconf(&self) -> bool {
        self.inner().running.netconf
    }

    pub fn reboots(&self) -> u32 {
        self.inner().reboots
    }

    /// Every line typed at its CLI in configuration mode, in order (passwords too: a test's).
    pub fn log(&self) -> Vec<String> {
        self.inner().log.clone()
    }

    /// Types `command` at its CLI in configuration mode, as someone editing it by hand.
    pub fn by_hand(&self, commands: &[&str]) {
        let mut mode = Mode::Config;
        for command in commands {
            let _ = self.command(&mut mode, command);
        }
    }

    /// Serves its SSH on `listener` until the task is dropped, and its FTP server, while it is on, on
    /// another port of the same address, which its CLI tells.
    pub async fn serve(self, listener: tokio::net::TcpListener) {
        let ftp = async {
            let Ok(address) = listener.local_addr() else { return };
            if let Ok(ftp) = tokio::net::TcpListener::bind((address.ip(), 0)).await {
                self.inner().ftp.port = ftp.local_addr().map_or(0, |a| a.port());
                self.clone().serve_ftp(ftp).await;
            }
        };
        tokio::join!(ftp, self.clone().serve_ssh(&listener));
    }

    async fn serve_ssh(self, listener: &tokio::net::TcpListener) {
        let config = Arc::new(server::Config {
            server_id: russh::SshId::Standard("SSH-2.0-Zyxel SSH server".into()),
            keys: vec![(*self.key).clone()],
            auth_rejection_time: Duration::from_millis(5),
            auth_rejection_time_initial: Some(Duration::ZERO),
            // As the unit: both, so a client such as OpenSSH may spend two tries on one connection.
            methods: russh::MethodSet::from(&[russh::MethodKind::Password, russh::MethodKind::KeyboardInteractive][..]),
            ..server::Config::default()
        });
        loop {
            let Ok((mut stream, _)) = listener.accept().await else { return };
            let _ = stream.set_nodelay(true);
            if self.down() {
                continue;
            }
            if self.inner().lockout == Some(Lockout::Banner) {
                use tokio::io::AsyncWriteExt;
                let _ = stream.write_all(format!("{NOT_ALLOWED}\r\n").as_bytes()).await;
                let _ = stream.shutdown().await;
                continue;
            }
            let unit = self.clone();
            let config = config.clone();
            tokio::spawn(async move {
                let generation = unit.inner().generation;
                let handler =
                    Connection { unit, mode: Mode::Login, line: String::new(), generation, new: None, iperf: false };
                if let Ok(running) = server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    }

    /// Runs `command` in `mode`: what it prints, and whether the session ends after it.
    fn command(&self, mode: &mut Mode, command: &str) -> (String, bool) {
        let command = command.trim();
        if command.is_empty() {
            return (String::new(), false);
        }
        let mut inner = self.inner();
        let refused = inner.faults.iter().any(|f| matches!(f, Fault::Refuse(p) if command.starts_with(p.as_str())));
        let error = || (PARSE_ERROR.replace("{}", command.split_whitespace().next().unwrap_or_default()), false);
        if refused {
            return error();
        }
        if matches!(mode, Mode::Config | Mode::Sub(..)) {
            inner.log.push(command.to_string());
        }
        let words: Vec<&str> = command.split_whitespace().collect();
        // Answers in any mode.
        match words.as_slice() {
            ["show", "version"] => {
                return (
                    format!(
                        "Zyxel Communications Corp.\nmodel           : NWA50AX PRO\nfirmware version: {}\nbuild date      : 2026-01-12 11:50:12",
                        inner.version
                    ),
                    false,
                );
            }
            ["write"] if *mode != Mode::User => {
                inner.saved = inner.running.clone();
                return (String::new(), false);
            }
            ["reboot"] if *mode != Mode::User => {
                inner.running = inner.saved.clone();
                inner.reboots += 1;
                inner.generation += 1;
                let vlan = management_vlan(&inner.running.config);
                if let Some(f) = inner.on_management.clone() {
                    drop(inner);
                    f(vlan);
                }
                return ("% EnterpriseWLAN is going to reboot!".into(), true);
            }
            _ => {}
        }
        match (mode.clone(), words.as_slice()) {
            (Mode::User, ["enable"]) => {
                *mode = Mode::Privileged;
                (String::new(), false)
            }
            (Mode::Privileged, ["configure", "terminal"]) => {
                *mode = Mode::Config;
                (String::new(), false)
            }
            // One that starts is the session's ([`Connection`]).
            (Mode::Privileged, ["iperf", "server"]) if inner.iperf => {
                let why = "iperf3: error - unable to start listener for connections: Address in use\niperf3: exiting";
                (why.into(), false)
            }
            (Mode::Privileged, ["show", "running-config"]) => ("% Insufficient privilege".into(), false),
            (Mode::Config, ["show", "running-config"]) => (render(&inner.running.config), false),
            (Mode::Config, ["show", "wlan-security-profile", profile]) => {
                // Not as the unit lays it out, which no capture shows; only its mode, as it says it.
                match inner.shown_security.get(*profile) {
                    Some(mode) => (format!("Profile Name: {profile}\nSecurity: {mode}"), false),
                    None => error(),
                }
            }
            (Mode::Config, ["show", "hybrid-mode"]) => {
                (format!("mode: {}", if inner.standalone { "standalone" } else { "cloud" }), false)
            }
            (Mode::Config, ["show", "ip", "ftp", "server", "status"]) => (inner.ftp.status(), false),
            (Mode::Config, ["ip", "ftp", "server"]) => {
                inner.ftp.active = true;
                (String::new(), false)
            }
            (Mode::Config, ["no", "ip", "ftp", "server"]) => {
                inner.ftp.active = false;
                (String::new(), false)
            }
            (Mode::Config, ["ip", "ftp", "server", "tls-required"]) => {
                inner.ftp.tls_required = true;
                (String::new(), false)
            }
            (Mode::Config, ["no", "ip", "ftp", "server", "tls-required"]) => {
                inner.ftp.tls_required = false;
                (String::new(), false)
            }
            (Mode::Config, ["show", "ca", "category", "local", "name", "default", "format", "pem"]) => {
                (ftp::pem(&self.certificate.1), false)
            }
            (Mode::Config, ["show", "nebula", "claim", "status"]) => match inner.registered {
                false => ("Nebula Claim status : fail\nNebula Claim reason : Not registered yet".into(), false),
                true => ("Nebula Claim status : success\nNebula Claim reason : Registered".into(), false),
            },
            (Mode::Config, ["show", "netconf", "status"]) => {
                (format!("active: {}", if inner.running.netconf { "yes" } else { "no" }), false)
            }
            (Mode::Config, ["show", "wizard", "status"]) => {
                // `status` is `default` at the factory and after the forced password change alone;
                // `wizard` reads `default` whatever was set.
                let but_admin = |config: &[Block]| -> Vec<Block> {
                    config.iter().filter(|b| !b.head.starts_with("username admin ")).cloned().collect()
                };
                let changed = inner.set_up || but_admin(&inner.running.config) != but_admin(&parse(FACTORY));
                let status = if changed { "notDefault" } else { "default" };
                (format!("status: {status}\nwizard: default"), false)
            }
            (Mode::Config, ["show", "manager", "vlan"]) => {
                let line = inner
                    .running
                    .config
                    .iter()
                    .find_map(|b| b.head.strip_prefix("manager ap vlan vlan-id "))
                    .unwrap_or("1 untag")
                    .to_string();
                let (vlan, tag) = line.split_once(' ').unwrap_or(("1", "untag"));
                (
                    format!(
                        "Management Interface:\n\tVLAN ID: {vlan}\n\tVLAN Tag: {tag}\n\tIP Status: dhcp\n\tIP Address: 192.0.2.10\n\tMask: 255.255.255.0\n\tGateway: 192.0.2.1"
                    ),
                    false,
                )
            }
            (Mode::Config, ["show", "wireless-hal", "station", "info"]) => {
                let rows: Vec<String> = inner
                    .stations
                    .iter()
                    .enumerate()
                    .map(|(n, (mac, dbm))| {
                        format!(
                            "index: {n}\n  MAC: {}\n  IPv4: 192.0.2.30\n  Slot: 2\n  RSSI: 100\n  RSSI dBm: {dbm}\n  Band: 5GHz",
                            mac.to_ascii_uppercase()
                        )
                    })
                    .collect();
                (rows.join("\n"), false)
            }
            (Mode::Config, ["netconf", "inactivate"]) => {
                inner.running.netconf = false;
                (String::new(), false)
            }
            (Mode::Config, ["netconf", "activate"]) => {
                inner.running.netconf = true;
                (String::new(), false)
            }
            (Mode::Config, ["manager", "ap", "ac-discovery", "disable"]) => {
                set_top(&mut inner.running.config, "manager ap ac-discovery", command);
                (String::new(), false)
            }
            (Mode::Config, ["manager", "ap", "login-ip", address]) if address.parse::<std::net::Ipv4Addr>().is_ok() => {
                set_top(&mut inner.running.config, "manager ap login-ip", command);
                (String::new(), false)
            }
            // Removed, the line is gone from its running configuration (`no manager ap login-ip`
            // is a parse error, as any command it doesn't know).
            (Mode::Config, ["manager", "ap", "no", "login-ip"]) => {
                inner.running.config.retain(|b| !b.head.starts_with("manager ap login-ip"));
                (String::new(), false)
            }
            (Mode::Config, ["manager", "ap", "vlan", "vlan-id", vlan, tag @ ("tag" | "untag")]) => {
                let Ok(vlan) = vlan.parse::<u16>() else { return error() };
                set_top(&mut inner.running.config, "manager ap vlan vlan-id", command);
                inner.generation += 1;
                let moved = (*tag == "tag").then_some(vlan);
                if let Some(f) = inner.on_management.clone() {
                    drop(inner);
                    f(moved);
                }
                // Its address went with it: the session hangs up.
                (String::new(), true)
            }
            (Mode::Config, ["wlan-ssid-profile", name]) => {
                block(&mut inner.running.config, &format!("wlan-ssid-profile {name}"));
                *mode = Mode::Sub(format!("config-wlan-ssid {name}"), format!("wlan-ssid-profile {name}"));
                (String::new(), false)
            }
            (Mode::Config, ["wlan-security-profile", name]) => {
                block(&mut inner.running.config, &format!("wlan-security-profile {name}"));
                *mode = Mode::Sub(format!("config-wlan-security {name}"), format!("wlan-security-profile {name}"));
                (String::new(), false)
            }
            (Mode::Config, ["wlan", slot]) if inner.running.config.iter().any(|b| b.head == format!("wlan {slot}")) => {
                *mode = Mode::Sub("config-wlan-slot".into(), format!("wlan {slot}"));
                (String::new(), false)
            }
            (Mode::Sub(_, head), ["exit"]) => {
                *mode = Mode::Config;
                let out = if head.starts_with("wlan slot") { "Setup 5G 11AX HE80 channel 36" } else { "" };
                (out.into(), false)
            }
            (Mode::Sub(_, head), _) => match sub(&head, command) {
                Some(line) => {
                    match line {
                        Line::Set(line) => {
                            if let (Some(profile), Some(mode)) =
                                (head.strip_prefix("wlan-security-profile "), line.strip_prefix("mode "))
                            {
                                inner.shown_security.insert(profile.to_string(), mode.to_string());
                            }
                            let block = block(&mut inner.running.config, &head);
                            let key = key_of(&line);
                            match block.body.iter_mut().find(|l| key_of(l) == key) {
                                Some(existing) => *existing = line,
                                None => block.body.push(line),
                            }
                        }
                        Line::Remove(key) => block(&mut inner.running.config, &head).body.retain(|l| key_of(l) != key),
                    }
                    (String::new(), false)
                }
                None => error(),
            },
            _ => error(),
        }
    }
}

/// A body line set or removed by a sub-mode command.
enum Line {
    Set(String),
    Remove(String),
}

/// What a command in the sub-mode of block `head` does to it, as the captures and the help show;
/// `None` for one the unit doesn't take there.
fn sub(head: &str, command: &str) -> Option<Line> {
    let words: Vec<&str> = command.split_whitespace().collect();
    let rest = |n: usize| command.splitn(n + 1, ' ').nth(n).map(str::trim).unwrap_or_default();
    if head.starts_with("wlan-ssid-profile ") {
        return match words.as_slice() {
            // The rest of the line, as it is: quotes and backslashes are part of the name.
            ["ssid", _, ..] => Some(Line::Set(format!("ssid {}", rest(1)))),
            ["security", name] => Some(Line::Set(format!("security {name}"))),
            ["data-forward", how @ ("localbridge" | "nat")] => Some(Line::Set(format!("data-forward {how}"))),
            ["vlan-id", vlan] if vlan.parse::<u16>().is_ok_and(|v| (1..=4094).contains(&v)) => {
                Some(Line::Set(format!("vlan-id {vlan}")))
            }
            ["description", _, ..] => Some(Line::Set(format!("description {}", rest(1)))),
            ["qos", "wmm"] => Some(Line::Set("qos wmm".into())),
            _ => None,
        };
    }
    if head.starts_with("wlan-security-profile ") {
        return match words.as_slice() {
            ["mode", mode @ ("wpa2" | "wpa3" | "enhanced-open" | "none")] => Some(Line::Set(format!("mode {mode}"))),
            ["wpa-psk", key] if (8..=63).contains(&key.len()) => {
                // Its encrypted form: the fake's own, the same each time for the same key.
                let encrypted: String = key.bytes().rev().map(|b| format!("{:02x}", b ^ 0x5a)).collect();
                Some(Line::Set(format!("encrypted-wpa-psk {encrypted}")))
            }
            _ => None,
        };
    }
    if head.starts_with("wlan slot") {
        return match words.as_slice() {
            ["ssid", "profile", n, name] if n.parse::<u8>().is_ok_and(|n| (1..=8).contains(&n)) => {
                Some(Line::Set(format!("ssid profile {n} {name}")))
            }
            ["activate"] => Some(Line::Set("activate".into())),
            ["no", "activate"] => Some(Line::Remove("activate".into())),
            _ => None,
        };
    }
    None
}

/// The block `head`, made at the end where there is none.
fn block<'a>(config: &'a mut Vec<Block>, head: &str) -> &'a mut Block {
    let at = match config.iter().position(|b| b.head == head) {
        Some(at) => at,
        None => {
            config.push(Block { head: head.into(), body: Vec::new() });
            config.len() - 1
        }
    };
    &mut config[at]
}

/// Puts the top-level `line` in place of the one starting with `prefix`, or adds it.
fn set_top(config: &mut Vec<Block>, prefix: &str, line: &str) {
    match config.iter_mut().find(|b| b.head.starts_with(prefix)) {
        Some(existing) => existing.head = line.into(),
        None => config.push(Block { head: line.into(), body: Vec::new() }),
    }
}

/// The management VLAN when tagged; `None` on VLAN 1 untagged.
fn management_vlan(config: &[Block]) -> Option<u16> {
    let line = config.iter().find_map(|b| b.head.strip_prefix("manager ap vlan vlan-id "))?;
    let (vlan, tag) = line.split_once(' ')?;
    (tag == "tag").then(|| vlan.parse().ok()).flatten()
}

/// Where a session's CLI is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mode {
    /// Signed in, not yet at its prompt: at the forced password change.
    Login,
    User,
    Privileged,
    Config,
    /// A sub-mode: its prompt's inside and the head of the block it edits.
    Sub(String, String),
}

impl Mode {
    fn prompt(&self) -> String {
        match self {
            Mode::Login => String::new(),
            Mode::User => "Router> ".into(),
            Mode::Privileged => "Router# ".into(),
            Mode::Config => "Router(config)# ".into(),
            Mode::Sub(inner, _) => format!("Router({inner})# "),
        }
    }
}

/// One SSH connection to the fake.
struct Connection {
    unit: ZyxelNwa,
    mode: Mode,
    line: String,
    generation: u64,
    /// The new password typed once at the forced change, waiting for its confirmation.
    new: Option<String>,
    /// The `iperf3` server stands in this session.
    iperf: bool,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if self.iperf {
            self.unit.inner().iperf = false;
        }
    }
}

impl Connection {
    fn cut_off(&self) -> bool {
        let inner = self.unit.inner();
        inner.generation != self.generation
            || inner.faults.contains(&Fault::Unreached)
            || inner.down_until.is_some_and(|until| Instant::now() < until)
    }
}

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

impl Connection {
    /// A password tried at its sign-in, by either method: each counts toward its lockout.
    fn try_password(&mut self, user: &str, password: &str) -> Auth {
        if self.cut_off() {
            return Auth::reject();
        }
        let mut inner = self.unit.inner();
        inner.sign_ins += 1;
        if inner.lockout.is_some() {
            return public_key_only();
        }
        let expected = inner.running.admin.clone().unwrap_or_else(|| inner.label.clone());
        if user == "admin" && password == expected {
            inner.wrong = 0;
            return Auth::Accept;
        }
        inner.wrong += 1;
        match inner.locks_after {
            Some((wrong, then)) if inner.wrong >= wrong => {
                inner.lockout = Some(then);
                public_key_only()
            }
            _ => Auth::reject(),
        }
    }
}

/// A refusal that leaves sign-in by public key alone, as a locked unit answers.
fn public_key_only() -> Auth {
    Auth::Reject {
        proceed_with_methods: Some(russh::MethodSet::from(&[russh::MethodKind::PublicKey][..])),
        partial_success: false,
    }
}

impl server::Handler for Connection {
    type Error = russh::Error;

    async fn auth_none(&mut self, _user: &str) -> Result<Auth, Self::Error> {
        Ok(if self.unit.inner().lockout.is_some() { public_key_only() } else { Auth::reject() })
    }

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(self.try_password(user, password))
    }

    async fn auth_keyboard_interactive<'a>(
        &'a mut self,
        user: &str,
        _submethods: &str,
        response: Option<server::Response<'a>>,
    ) -> Result<Auth, Self::Error> {
        let Some(mut response) = response else {
            return Ok(Auth::Partial {
                name: "".into(),
                instructions: "".into(),
                prompts: vec![("Password: ".into(), false)].into(),
            });
        };
        let password = response.next().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        Ok(self.try_password(user, &password))
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _cols: u32,
        _rows: u32,
        _pw: u32,
        _ph: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        let must_change = self.unit.inner().running.admin.is_none();
        let greeting = if must_change {
            self.mode = Mode::Login;
            "For enhanced security, you are required to change the admin default password.\nNew password: ".to_string()
        } else {
            self.mode = Mode::User;
            self.mode.prompt()
        };
        session.data(channel, crlf(&greeting).into_bytes())?;
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        if self.cut_off() {
            session.close(channel)?;
            return Ok(());
        }
        self.line.push_str(&String::from_utf8_lossy(data));
        while let Some(end) = self.line.find(['\n', '\r']) {
            let typed: String = self.line[..end].to_string();
            self.line.drain(..=end);
            if self.line.starts_with('\n') {
                self.line.remove(0);
            }
            if self.mode == Mode::Login {
                // The forced change: the new password, then again; not echoed.
                match self.new.take() {
                    None => {
                        self.new = Some(typed);
                        session.data(channel, b"\r\nConfirm password: ".to_vec())?;
                    }
                    Some(first) if first == typed && (4..=63).contains(&typed.len()) && !typed.contains(' ') => {
                        let stays = {
                            let mut inner = self.unit.inner();
                            inner.running.admin = Some(typed);
                            // Saved at once, as the unit does.
                            inner.saved.admin = inner.running.admin.clone();
                            if let Some(user) =
                                inner.running.config.iter_mut().find(|b| b.head.starts_with("username admin "))
                            {
                                user.head = "username admin encrypted-password $4$fake$ user-type admin".into();
                            }
                            inner.saved.config = inner.running.config.clone();
                            inner.faults.contains(&Fault::StaysAfterPasswordChange)
                        };
                        session.data(channel, b"\r\nPassword changed successfully.\r\n\r\n".to_vec())?;
                        if stays {
                            self.mode = Mode::User;
                            session.data(channel, self.mode.prompt().into_bytes())?;
                        } else {
                            session.eof(channel)?;
                            session.close(channel)?;
                        }
                    }
                    Some(_) => {
                        session.data(channel, b"\r\nPasswords do not match.\r\n".to_vec())?;
                        session.close(channel)?;
                    }
                }
                continue;
            }
            if self.unit.misses(&typed) {
                continue;
            }
            if self.iperf {
                continue;
            }
            if self.mode == Mode::Privileged && typed.trim() == "iperf server" && self.unit.starts_iperf() {
                self.iperf = true;
                let takes = |n: u32| {
                    let rule = "-".repeat(59);
                    crlf(&format!("{rule}\nServer listening on 5201 (test #{n})\n{rule}\n")).into_bytes()
                };
                session.data(channel, crlf(&format!("{typed}\n")).into_bytes())?;
                session.data(channel, takes(1))?;
                let handle = session.handle();
                tokio::spawn(async move {
                    tokio::time::sleep(RUN).await;
                    let _ = handle.data(channel, takes(2)).await;
                });
                continue;
            }
            let leaving = typed.trim() == "exit" && matches!(self.mode, Mode::Sub(..));
            let slow = self.unit.inner().faults.iter().find_map(|f| match f {
                Fault::SlowRadios(ms) if leaving => Some(Duration::from_millis(*ms)),
                Fault::SlowToEnter(p, ms) if typed.trim().starts_with(p.as_str()) => Some(Duration::from_millis(*ms)),
                _ => None,
            });
            let (answer, ends) = self.unit.command(&mut self.mode, &typed);
            if let (Some(slow), false) = (slow, ends) {
                // The prompt comes long after, between unprompted lines, as the unit's does.
                let (handle, prompt) = (session.handle(), self.mode.prompt());
                let setup = "Setup 5G 11AX HE160 channel 44\n";
                let answer = if answer.is_empty() { answer } else { format!("{answer}\n") };
                session.data(channel, crlf(&format!("{typed}\n{answer}{setup}{setup}")).into_bytes())?;
                tokio::spawn(async move {
                    tokio::time::sleep(slow / 2).await;
                    let _ = handle.data(channel, crlf(&setup.repeat(3)).into_bytes()).await;
                    tokio::time::sleep(slow / 2).await;
                    let _ = handle.data(channel, crlf(&format!("{prompt}\n{setup}")).into_bytes()).await;
                });
                continue;
            }
            let mut out = format!("{typed}\n");
            if !answer.is_empty() {
                out.push_str(&answer);
                out.push('\n');
            }
            if ends {
                session.data(channel, crlf(&out).into_bytes())?;
                session.eof(channel)?;
                session.close(channel)?;
                return Ok(());
            }
            out.push_str(&self.mode.prompt());
            session.data(channel, crlf(&out).into_bytes())?;
        }
        Ok(())
    }
}
