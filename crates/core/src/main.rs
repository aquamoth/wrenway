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
    engine::{Engine, READ_EVERY},
    factory_reset::{self, Files},
    hal_link,
    snapshot::{self, Placed},
    snmp::SnmpReader,
    store::SqliteStore,
    web::{self, Listeners, certificate::Certificate},
};
use wrenway_hal::{
    restart::restarting,
    varlink::{Endpoint, VarlinkHal},
};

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

    /// The port the core reaches an adopted switch's web UI on over plain HTTP, where it serves no
    /// HTTPS: 80 on real hardware, the simulator's unless given.
    #[arg(long, value_name = "PORT", default_value_t = wrenway_core::adoption::WebPorts::DEVELOPMENT.http)]
    switch_http_port: u16,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the OpenAPI document of the REST API, and exit.
    Openapi,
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

/// `web/dist` in the checkout this core was built from. An image names its own directory.
fn default_ui() -> PathBuf {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    crate_dir.ancestors().nth(2).unwrap_or(crate_dir).join("web").join("dist")
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(Command::Openapi) = cli.command {
        print!("{}", api::openapi_json());
        return ExitCode::SUCCESS;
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
    let files = Files::beside(&cli.db);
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
    let engine = Engine::with_snmp(store, SnmpReader::snmp(cli.snmp_port));
    engine.erases(files);
    tracing::info!("SNMP: port {}", cli.snmp_port);
    engine.adopts_with(std::sync::Arc::new(wrenway_core::adoption::Real {
        snmp_port: cli.snmp_port,
        web: wrenway_core::adoption::WebPorts { https: cli.switch_https_port, http: cli.switch_http_port },
        timing: wrenway_core::adoption::Timing::REAL,
    }));
    // The HAL's relays to a switch at its factory address are beside its socket (#213).
    engine.reaches_hal_at(cli.hal.clone());

    let store_dir = cli.db.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or(Path::new("."));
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
    // The switches and access points are read over SNMP every few minutes, in a task of its
    // own that starts again when it panics.
    tokio::spawn({
        let engine = engine.clone();
        restarting("reading the switches and access points", move || engine.clone().keep_reading(READ_EVERY))
    });

    tokio::select! {
        // The web server serves until the core stops, so its end is a failure, even without an
        // error: on the appliance only a non-zero exit gets the box going again.
        served = server => {
            served?;
            anyhow::bail!("the web server stopped")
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

/// Ctrl-C, or SIGTERM from a service manager. Every change is in the store before it is answered,
/// so stopping at once loses nothing.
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
