//! `wrenway-core`: starts the core. See `docs/development.md`.
//!
//! Exit codes: 0 when stopped (Ctrl-C or SIGTERM), or once a factory reset is done and the box
//! powers off; 1 when it can't start (the store, the certificate, a port, a restored configuration it
//! can't put in place), its web server stops, or the box doesn't power off after a factory reset; 2
//! when its command line is wrong; 3 when it refuses the HAL (another contract version); 4 once a
//! restore was asked for. On the appliance the core's unit starts it again on 4, without a reboot, and
//! any other exit but 0 reboots the box.
//!
//! A restore stops the core too, once its snapshot is written next to the store, and the core puts
//! it in place as it starts again, before it opens the store (`snapshot::put_in_place`), after a
//! power cut too.
//!
//! A factory reset stops the core: everything it runs stops with its runtime, so the store is
//! closed, and every connection with it. Then it finishes the factory reset
//! (`factory_reset::finish`). A core that starts while one is under way, since the power went in the
//! middle, finishes it before anything else.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use clap::{Parser, Subcommand};
use wrenway_core::{
    api,
    device_firmware::Makers,
    engine::{
        COUNT_EVERY, COUNT_SITES_EVERY, COUNT_WATCHED_EVERY, DeviceFirmwareTiming, Engine, READ_EVERY, WATCH_EVERY,
        WATCH_LASTS, WIFI_EVERY,
    },
    factory_reset::{self, Files},
    hal_link,
    kept_password::{self, KeptPassword},
    plugins::{self, Source},
    releases,
    snapshot::{self, Placed},
    snmp::SnmpReader,
    store::{SqliteStore, Store},
    web::{self, Listeners, certificate::Certificate},
};
use wrenway_hal::{
    restart::restarting,
    varlink::{Endpoint, VarlinkHal},
};
use wrenway_upgrade_file::Trust;

/// The core of a Wrenway appliance: the store, the REST API and the web server. It talks to the
/// hardware only through the HAL's socket.
#[derive(Debug, Parser)]
#[command(name = "wrenway-core", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// The store's SQLite database file. It is created when missing. The appliance's certificate
    /// is kept next to it, made on the first start.
    #[arg(long, value_name = "FILE", default_value_os_t = default_db())]
    db: PathBuf,

    /// The directory the usage is kept in, what every device sent and received, and which sites it
    /// used: the store's unless given. On a router whose own flash takes only so many writes, one in memory.
    #[arg(long, value_name = "DIR")]
    usage_in: Option<PathBuf>,

    /// The HAL's socket: a Unix socket (unix:PATH, or just PATH) or TCP on the loopback
    /// (tcp:127.0.0.1:PORT). A Unix socket by default, and TCP on Windows.
    #[arg(long, value_name = "SOCKET", default_value_t = Endpoint::development_default())]
    hal: Endpoint,

    /// Where to serve HTTPS: the web UI, the REST API and its live updates. Unused when systemd
    /// passes the core its sockets, named https and http, as on the appliance.
    #[arg(long, value_name = "ADDRESS", default_value = "127.0.0.1:8443")]
    https: SocketAddr,

    /// Where to serve plain HTTP, which only ever answers with the doorway to HTTPS. Unused when
    /// systemd passes the core its sockets.
    #[arg(long, value_name = "ADDRESS", default_value = "127.0.0.1:8080")]
    http: SocketAddr,

    /// The built web UI's directory, as `pnpm --dir web build` leaves it.
    #[arg(long, value_name = "DIR", default_value_os_t = default_ui())]
    ui: PathBuf,

    /// The port the core reads switches, access points and devices on over SNMP: 161 on real
    /// hardware. The default is the hardware simulator's, since binding 161 needs privileges.
    #[arg(long, value_name = "PORT", default_value_t = wrenway_snmp::DEVELOPMENT_PORT)]
    snmp_port: u16,

    /// The port the core reaches an adopted switch's web UI on over HTTPS: 443 on real hardware. The
    /// default is the hardware simulator's, since binding 443 needs privileges.
    #[arg(long, value_name = "PORT", default_value_t = wrenway_core::adoption::WebPorts::DEVELOPMENT.https)]
    switch_https_port: u16,

    /// The port the core reaches an adopted switch's web UI on over plain HTTP, for a model that
    /// serves no HTTPS (a GS108T): 80 on real hardware, the simulator's unless given.
    #[arg(long, value_name = "PORT", default_value_t = wrenway_core::adoption::WebPorts::DEVELOPMENT.http)]
    switch_http_port: u16,

    /// The port the core reaches an access point's CLI on over SSH, such as a Zyxel NWA's: 22, as on
    /// real hardware, unless given; the hardware simulator's Zyxel NWAs serve theirs on 1022.
    #[arg(long, value_name = "PORT", default_value_t = wrenway_driver_zyxel_nwa::SSH_PORT)]
    access_point_ssh_port: u16,

    /// Where the plugins come from: the https:// address of the folder that holds the plugin index and the
    /// plugin files, or a folder on this computer by its absolute path, such as the hardware
    /// simulator's. Of a folder, the public keys in it (upgrade-keys/) are taken too.
    #[arg(long, value_name = "SOURCE", default_value = plugins::DEFAULT_SOURCE)]
    plugins_from: String,

    /// Where new versions of Wrenway come from: the https:// address of the project's repository as
    /// GitHub's API serves it, or a folder on this computer by its absolute path, such as the hardware
    /// simulator's, which holds a list of the same form (releases.json), the upgrade files, and the public
    /// keys that sign them (upgrade-keys/).
    #[arg(long, value_name = "SOURCE", default_value = releases::DEFAULT_SOURCE)]
    releases_from: String,

    /// Development only: a folder on this computer, by its absolute path, that stands in for the sites
    /// the makers of switches and access points publish their firmware on, such as the hardware
    /// simulator's: the file of an address is at its host and path.
    #[arg(long, value_name = "FOLDER")]
    device_firmware_from: Option<PathBuf>,

    /// Development only: a folder on this computer, by its absolute path, that stands in for the web the
    /// lists of names are fetched from, such as the hardware simulator's: the file of an address is at its
    /// host and path.
    #[arg(long, value_name = "FOLDER")]
    name_lists_from: Option<PathBuf>,

    /// Development only: how many seconds a plugin's new version is on trial, in place of a minute.
    #[arg(long, value_name = "SECONDS")]
    plugin_trial: Option<u64>,

    /// Development only: keep the admin password readable too, beside the store, and serve the
    /// channel that fetches or resets it (`debug-admin-password`). A debug image's core does so
    /// without it, from the marker in its `/usr`; the shipped image's never does (ADR 0008).
    #[arg(long)]
    keep_admin_password: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the OpenAPI document of the REST API, and exit.
    Openapi,
    /// Development only: print the admin password that the running core (its store at --db) keeps
    /// readable, or reset it to a new random one and print that. Only a debug image's core, or one
    /// started with --keep-admin-password, answers. Exit codes: 0 printed; 1 when it can't be done;
    /// 3 when no password is kept that is the admin password now, so only a reset helps.
    DebugAdminPassword {
        /// Set a new random admin password, as the owner changing it would, and end every session.
        #[arg(long)]
        reset: bool,
        /// Print it sealed to this X25519 public key (hex), for a reader whose channel is logged,
        /// such as the hands-on lab's serial console.
        #[arg(long, value_name = "KEY")]
        sealed_to: Option<String>,
    },
}

/// `$XDG_STATE_HOME/wrenway/store.sqlite`, or `~/.local/state/wrenway/store.sqlite`; on Windows
/// `%LOCALAPPDATA%\wrenway\store.sqlite`, the user's own application data that stays on this
/// computer.
fn default_db() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|d| !d.is_empty()).map(PathBuf::from);
    let state = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_STATE_HOME").or_else(|| var("HOME").map(|h| h.join(".local/state")))
    };
    state.unwrap_or_else(std::env::temp_dir).join("wrenway").join("store.sqlite")
}

/// Where files are fetched to for the HAL (`what`: plugins, upgrade), or for a device it upgrades, a folder of its own that the core
/// empties: in the cache directory systemd gives the core, or else in `store_dir`. The HAL reads them
/// there, so it is told the folder itself, not the link systemd puts in its place.
fn cache_of(what: &str, store_dir: &Path) -> PathBuf {
    let cache = match std::env::var_os("CACHE_DIRECTORY") {
        Some(cache) => PathBuf::from(cache).join(what),
        None => std::path::absolute(store_dir).unwrap_or(store_dir.into()).join(format!("{what}-cache")),
    };
    let made = std::fs::create_dir_all(&cache).and_then(|()| std::fs::canonicalize(&cache));
    made.unwrap_or_else(|e| {
        tracing::error!("nothing can be fetched to {}: {e}", cache.display());
        cache
    })
}

/// `web/dist` in the checkout this core was built from. An image names its own directory.
fn default_ui() -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.ancestors().nth(2).unwrap_or(crate_dir).join("web").join("dist")
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match &cli.command {
        Some(Command::Openapi) => {
            print!("{}", api::openapi_json());
            return ExitCode::SUCCESS;
        }
        Some(Command::DebugAdminPassword { reset, sealed_to }) => {
            return debug_admin_password(&cli.db, *reset, sealed_to.as_deref());
        }
        None => {}
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,zlink_core=warn".into()),
        )
        // No timestamps: the core reads no time from its OS, not even for its log. A service manager
        // such as journald stamps each line as it arrives.
        .without_time()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .init();
    let mut files = Files::beside(&cli.db);
    if let Some(dir) = &cli.usage_in {
        files = files.with_usage_in(dir.clone());
    }
    let hal = cli.hal.clone();
    if files.under_way() {
        tracing::warn!("a factory reset was under way when the core stopped: finishing it");
        return finish_factory_reset(&files, hal);
    }
    // A restore that was asked for, or cut off by a power cut while its files were put in place.
    let placed = match snapshot::put_in_place(&files) {
        Ok(placed) => placed,
        Err(e) => {
            tracing::error!("the restored configuration couldn't be put in place: {e}");
            return ExitCode::from(1);
        }
    };
    match placed {
        Placed::Restored => tracing::warn!("a restored configuration is in place"),
        Placed::Carried => tracing::info!("the setup the install carried from the stick is in place"),
        Placed::Nothing => {}
    }
    let runtime = tokio::runtime::Runtime::new().expect("a Tokio runtime");
    let stopped = runtime.block_on(run(cli, files.clone()));
    // Everything the core ran stops with its runtime: the store closes, and every port and
    // connection with it.
    runtime.shutdown_timeout(Duration::from_secs(5));
    match stopped {
        Ok(Stop::Exit(code)) => code,
        Ok(Stop::FactoryReset) => finish_factory_reset(&files, hal),
        Ok(Stop::Restore) => ExitCode::from(RESTORED),
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::from(1)
        }
    }
}

/// The exit code once a restore was asked for: the core's unit starts it again on that code, without
/// a reboot, and it puts the restored configuration in place as it starts.
const RESTORED: u8 = 4;

/// Why the core stopped serving.
enum Stop {
    /// It exits with this code.
    Exit(ExitCode),
    /// A factory reset was asked for: it is finished next, with the store closed.
    FactoryReset,
    /// A restore was asked for: the core exits with [`RESTORED`], and starts again on it.
    Restore,
}

/// Finishes a factory reset with the HAL at `hal`: the HAL erases its part, the core its files, and
/// the box powers off.
fn finish_factory_reset(files: &Files, hal: Endpoint) -> ExitCode {
    let runtime = tokio::runtime::Runtime::new().expect("a Tokio runtime");
    let hal = VarlinkHal::new(hal);
    let finished = runtime.block_on(async {
        tokio::select! {
            finished = factory_reset::finish(files, &hal, Duration::from_millis(500)) => finished,
            // The box goes down, or someone stopped the core: what isn't done yet is done at its next
            // start, since the marker is still there until everything is erased.
            () = stopped() => {
                tracing::info!("stopping");
                Ok(())
            }
        }
    });
    match finished {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("the factory reset couldn't be finished: {e}");
            ExitCode::from(1)
        }
    }
}

async fn run(cli: Cli, files: Files) -> anyhow::Result<Stop> {
    let store = SqliteStore::open(&cli.db).map_err(|e| anyhow::anyhow!("{}: {e}", cli.db.display()))?;
    tracing::info!("store: {}", cli.db.display());
    // What a restore brought beside the store, once it was confirmed.
    let pending = store.window().map_err(|e| anyhow::anyhow!("{}: {e}", cli.db.display()))?.is_some();
    if snapshot::put_held_in_place(&files, pending)? {
        tracing::warn!("the history and the plugins' data of the restored configuration are in place");
    }
    let engine = Engine::with_snmp(store, SnmpReader::snmp(cli.snmp_port));
    engine.keeps_usage_in(&files.usage());
    engine.keeps_sites_in(&files.sites());
    engine.keeps_floor_plans_in(&files.floor_plans());
    engine
        .name_lists_in(&files.name_lists(), cli.name_lists_from.as_deref())
        .map_err(|e| anyhow::anyhow!("--name-lists-from: {e}"))?;
    engine.erases(files);
    if cli.keep_admin_password || Path::new(kept_password::MARKER).exists() {
        keep_admin_password(&engine, &cli.db);
    }
    tracing::info!("SNMP: port {}", cli.snmp_port);
    let web = wrenway_core::adoption::WebPorts { https: cli.switch_https_port, http: cli.switch_http_port };
    let timing = wrenway_core::adoption::Timing::REAL;
    let drivers = wrenway_core::adoption::Registry::new()
        .with_driver(std::sync::Arc::new(wrenway_driver_gs108t::Gs108t { web, timing, snmp_port: cli.snmp_port }))
        .with_driver(std::sync::Arc::new(wrenway_driver_gs1900::Gs1900 { snmp_port: cli.snmp_port, web, timing }))
        .with_driver(std::sync::Arc::new(wrenway_driver_openwrt::OpenWrt {
            web,
            timing,
            rollback: wrenway_driver_openwrt::OpenWrt::ROLLBACK,
        }))
        .with_driver(std::sync::Arc::new(wrenway_driver_zyxel_nwa::ZyxelNwa::new(cli.access_point_ssh_port, timing)));
    engine.adopts_with(std::sync::Arc::new(drivers));
    // The HAL's relays to a switch at its factory address are beside its socket (#213).
    engine.reaches_hal_at(cli.hal.clone());

    let store_dir = cli.db.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut timing = plugins::Timing::REAL;
    if let Some(seconds) = cli.plugin_trial {
        timing.trial = Duration::from_secs(seconds);
    }
    let source =
        Source::named(&cli.plugins_from, Trust::of_the_image()).map_err(|e| anyhow::anyhow!("--plugins-from: {e}"))?;
    engine.plugins_from(source, cache_of("plugins", store_dir), timing);
    tracing::info!("plugins: {}", cli.plugins_from);
    let source = releases::Source::named(&cli.releases_from, Trust::of_the_image())
        .map_err(|e| anyhow::anyhow!("--releases-from: {e}"))?;
    engine.upgrades_from(source, cache_of("upgrade", store_dir), releases::Timing::REAL);
    tracing::info!("releases: {}", cli.releases_from);

    let makers = match &cli.device_firmware_from {
        Some(folder) => Makers::in_folder(folder, releases::Timing::REAL.stalled),
        None => Makers::on_the_web(releases::Timing::REAL.stalled),
    };
    let makers = makers.map_err(|e| anyhow::anyhow!("--device-firmware-from: {e}"))?;
    engine.device_firmware_from(makers, cache_of("device-firmware", store_dir), DeviceFirmwareTiming::REAL);

    let certificate = Certificate::load_or_create(store_dir)?;
    tracing::info!("certificate: {}", certificate.path().display());

    let listeners = match web::systemd::listeners()? {
        Some(passed) => {
            tracing::info!("ports: passed by systemd");
            passed
        }
        None => {
            let bind = |address: SocketAddr| {
                std::net::TcpListener::bind(address).map_err(|e| anyhow::anyhow!("can't listen on {address}: {e}"))
            };
            Listeners { https: bind(cli.https)?, http: bind(cli.http)? }
        }
    };
    tracing::info!("web UI and REST API: https://{}", listeners.https.local_addr()?);
    tracing::info!("doorway: http://{}", listeners.http.local_addr()?);
    if !cli.ui.join("index.html").is_file() {
        tracing::warn!("no built web UI in {}: build it with `pnpm --dir web build`", cli.ui.display());
    }
    let server = web::serve(engine.clone(), listeners, certificate, cli.ui);

    tracing::info!("HAL socket: {}", cli.hal);
    let hal = std::sync::Arc::new(VarlinkHal::new(cli.hal));
    // The link starts again when it panics: a bug in it doesn't stop the core (the web server's
    // requests each run in a task of their own already).
    let link =
        restarting("the link to the HAL", || hal_link::run(engine.clone(), hal.clone(), Duration::from_millis(500)));
    tokio::spawn({
        let engine = engine.clone();
        restarting("updating adopted access points", move || engine.clone().keep_wifi(WIFI_EVERY))
    });
    tokio::spawn({
        let engine = engine.clone();
        restarting("setting adopted switches to the plan", move || engine.clone().keep_switches())
    });
    // The switches and access points are read over SNMP every few minutes, in a task of its
    // own that starts again when it panics.
    tokio::spawn({
        let engine = engine.clone();
        restarting("reading the switches and access points", move || engine.clone().keep_reading(READ_EVERY))
    });
    // And every few seconds those a page watches, their ports alone (#340).
    tokio::spawn({
        let engine = engine.clone();
        restarting("reading the switches and access points pages watch", move || {
            engine.clone().keep_watching(WATCH_EVERY, WATCH_LASTS)
        })
    });
    // And what everything sent and received is counted all the time (#386).
    tokio::spawn({
        let engine = engine.clone();
        restarting("counting the traffic", move || {
            engine.clone().keep_counting(COUNT_EVERY, COUNT_WATCHED_EVERY, WATCH_LASTS)
        })
    });
    // And which sites are used, in the access groups that ask for it (#390).
    tokio::spawn({
        let engine = engine.clone();
        restarting("counting the sites", move || engine.clone().keep_counting_sites(COUNT_SITES_EVERY))
    });
    // The plugins are installed, updated and asked how they are beside everything else: whatever goes
    // wrong with one is no other task's.
    tokio::spawn({
        let engine = engine.clone();
        restarting("keeping the plugins", move || engine.clone().keep_plugins())
    });
    tokio::spawn({
        let engine = engine.clone();
        restarting("keeping the router up to date", move || engine.clone().keep_up_to_date())
    });

    let stop = tokio::select! {
        // The web server serves until the core stops, so its end is a failure, even without an
        // error: on the appliance only a non-zero exit gets the box going again.
        served = server => {
            Err(served.err().map_or_else(|| anyhow::anyhow!("the web server stopped"), anyhow::Error::from))
        }
        refused = link => {
            tracing::error!("refusing the HAL: {refused}");
            Ok(Stop::Exit(ExitCode::from(3)))
        }
        () = factory_reset_asked(&engine) => {
            tracing::warn!("stopping, to finish the factory reset");
            Ok(Stop::FactoryReset)
        }
        () = restore_asked(&engine) => {
            // The engine said on what: a restored configuration, or what an install carried.
            tracing::warn!("stopping, to start again");
            Ok(Stop::Restore)
        }
        () = stopped() => {
            tracing::info!("stopping");
            Ok(Stop::Exit(ExitCode::SUCCESS))
        }
    };
    // What was counted in the last few minutes; a factory reset erases it all.
    if !matches!(stop, Ok(Stop::FactoryReset)) {
        engine.write_usage();
    }
    stop
}

/// Development only (ADR 0008): the engine keeps the admin password readable beside the store
/// `db`, and the channel that fetches or resets it is served, said once in the log.
fn keep_admin_password(engine: &std::sync::Arc<Engine>, db: &Path) {
    let kept = KeptPassword::beside(db);
    tracing::warn!(
        "for development, this core keeps the admin password readable in {}, and fetches or resets it on {}",
        kept.file().display(),
        kept.socket().display()
    );
    engine.keeps_admin_password(kept.clone());
    #[cfg(unix)]
    tokio::spawn({
        let engine = engine.clone();
        async move {
            if let Err(e) = kept_password::serve(engine, kept).await {
                tracing::error!("the channel that fetches or resets the admin password stopped: {e}");
            }
        }
    });
}

/// `debug-admin-password`: asks the running core whose store is `db` for the admin password, or to
/// reset it, and prints it, sealed to `sealed_to` when given (`sealed:` and the seal).
fn debug_admin_password(db: &Path, reset: bool, sealed_to: Option<&str>) -> ExitCode {
    #[cfg(unix)]
    {
        use kept_password::{Answer, Request};
        let request = if reset { Request::Reset } else { Request::Fetch };
        let password = match kept_password::ask(db, request, Duration::from_secs(30)) {
            Answer::Password(password) => password,
            Answer::NotKept(why) => {
                eprintln!("{why}");
                return ExitCode::from(3);
            }
            Answer::Refused(why) => {
                eprintln!("{why}");
                return ExitCode::from(1);
            }
        };
        match sealed_to.map(|key| wrenway_core::sealed::seal(&password, key)) {
            None => println!("{password}"),
            Some(Ok(sealed)) => println!("sealed:{sealed}"),
            Some(Err(e)) => {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
        }
        ExitCode::SUCCESS
    }
    #[cfg(not(unix))]
    {
        let _ = (db, reset, sealed_to);
        eprintln!("the admin password is kept readable on Linux only");
        ExitCode::from(1)
    }
}

/// Once a factory reset was asked for, and the answer that asked has had a moment to reach the
/// browser, before every connection closes.
async fn factory_reset_asked(engine: &Engine) {
    engine.factory_reset_asked().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
}

/// Once a restore was asked for, or an install is done, and the answer has had a moment to reach the
/// browser.
async fn restore_asked(engine: &Engine) {
    engine.restore_asked().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
}

/// Ctrl-C, or SIGTERM from a service manager. Every change is in the store before it is answered, and
/// the usage is written as the core stops, so stopping at once loses nothing.
async fn stopped() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a SIGTERM handler");
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = interrupt.await;
}
