//! `wrenway-core`: starts the core. See `docs/development.md`.
//!
//! Exit codes: 0 when stopped (Ctrl-C or SIGTERM), 1 when it can't start (the store, the port),
//! 2 when its command line is wrong, 3 when it refuses the HAL (another contract version).

use std::{net::SocketAddr, path::PathBuf, process::ExitCode, time::Duration};

use clap::{Parser, Subcommand};
use wrenway_core::{api, engine::Engine, hal_link, store::SqliteStore};
use wrenway_hal::varlink::{Endpoint, VarlinkHal};

/// The core of a Wrenway appliance: the store, the REST API and the web server. It talks to the
/// hardware only through the HAL's socket.
#[derive(Debug, Parser)]
#[command(name = "wrenway-core", version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// The store's SQLite database file. It is created when missing.
    #[arg(long, value_name = "FILE", default_value_os_t = default_db())]
    db: PathBuf,

    /// The HAL's socket.
    #[arg(long, value_name = "SOCKET", default_value_os_t = default_hal())]
    hal: PathBuf,

    /// The address the web server listens on.
    #[arg(long, value_name = "ADDRESS", default_value = "127.0.0.1:8780")]
    listen: SocketAddr,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Print the OpenAPI document of the REST API, and exit.
    Openapi,
}

/// `$XDG_STATE_HOME/wrenway/store.sqlite`, or `~/.local/state/wrenway/store.sqlite`.
fn default_db() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(std::env::temp_dir);
    state.join("wrenway/store.sqlite")
}

fn default_hal() -> PathBuf {
    let Endpoint::Unix(path) = Endpoint::development_default();
    path
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(Command::Openapi) = cli.command {
        print!("{}", api::openapi_json());
        return ExitCode::SUCCESS;
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,zlink=warn".into()),
        )
        // No timestamps: the core reads no time from its OS, not even for its log. A service manager
        // such as journald stamps each line as it arrives.
        .without_time()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .init();
    let runtime = tokio::runtime::Runtime::new().expect("a Tokio runtime");
    match runtime.block_on(run(cli)) {
        Ok(code) => code,
        Err(e) => {
            tracing::error!("{e:#}");
            ExitCode::from(1)
        }
    }
}

async fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    let store = SqliteStore::open(&cli.db).map_err(|e| anyhow::anyhow!("{}: {e}", cli.db.display()))?;
    tracing::info!("store: {}", cli.db.display());
    let engine = Engine::new(store);

    let listener = tokio::net::TcpListener::bind(cli.listen)
        .await
        .map_err(|e| anyhow::anyhow!("can't listen on {}: {e}", cli.listen))?;
    tracing::info!("web server: http://{}", listener.local_addr()?);
    let server = axum::serve(listener, api::router(engine.clone()));

    let hal = std::sync::Arc::new(VarlinkHal::new(Endpoint::Unix(cli.hal.clone())));
    tracing::info!("HAL socket: {}", cli.hal.display());
    let link = hal_link::run(engine, hal, Duration::from_millis(500));

    tokio::select! {
        served = server => {
            served?;
            Ok(ExitCode::SUCCESS)
        }
        refused = link => {
            tracing::error!("refusing the HAL: {refused}");
            Ok(ExitCode::from(3))
        }
        () = stopped() => {
            tracing::info!("stopping");
            Ok(ExitCode::SUCCESS)
        }
    }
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
