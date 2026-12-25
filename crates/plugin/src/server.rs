//! The plugin's end of the socket: what a plugin's program is made of.

use std::{
    future::{Future, pending},
    process::ExitCode,
    sync::Arc,
};

use async_trait::async_trait;
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};
use wrenway_varlink::{Endpoint, Listener, QuietDisconnects};

use crate::{Configuration, Filter, Group, Health, Info, Instead, Link, NameList, Status, Step};

/// A plugin, as the core calls it. Its calls come one at a time and have 10 seconds each, so do what
/// takes longer beside them, in a task of its own, and answer how far it is.
#[async_trait]
pub trait Plugin: Send + Sync {
    /// Which plugin this is, and its version: the manifest's.
    fn info(&self) -> Info;

    /// The settings to run with, whole. On every connection it comes right after the plugin said which
    /// it is, so a plugin that was started again is configured before it is asked how it is, and it
    /// comes again at every change: the same settings may come twice. What is wrong with them is
    /// [`Plugin::status`]'s to say; an error means they weren't taken, and the core sends them again.
    async fn configure(&self, configuration: Configuration) -> Result<(), String>;

    /// How it is now. It is asked every few seconds.
    async fn status(&self) -> Status;
}

/// Runs `plugin`, as the program systemd starts: on the socket systemd hands it, or in development on
/// the one its command line names (`--listen unix:PATH`, or `tcp:127.0.0.1:PORT`), until it is told to
/// stop (SIGTERM, Ctrl-C), whatever call it is in the middle of. It logs with `tracing` to its standard
/// error, which is the journal's.
pub async fn run(plugin: impl Plugin + 'static) -> ExitCode {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let lines = tracing_subscriber::fmt::layer().without_time().with_writer(std::io::stderr).with_ansi(false);
    // A plugin that logs its own way has set it up already.
    let _ = tracing_subscriber::registry().with(filter).with(QuietDisconnects).with(lines).try_init();
    let done = match listen().await {
        Ok(listener) => {
            let Info { id, version } = plugin.info();
            tracing::info!("{id} {version} listens on {}", listener.endpoint());
            // Not `stopped()` as what `serve` stops at: that waits for the call in progress, which a
            // plugin that hangs never ends.
            tokio::select! {
                served = serve(Arc::new(plugin), listener, pending()) => served.map_err(|e| e.to_string()),
                () = stopped() => Ok(()),
            }
        }
        Err(why) => Err(why),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            tracing::error!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Where this program is to listen, as [`run`] takes it: the socket systemd handed it, or else the one its
/// command line names. For a program that serves by itself ([`serve`]).
pub async fn listen() -> Result<Listener, String> {
    #[cfg(unix)]
    if let Some(listener) = Listener::from_systemd().map_err(|e| format!("the socket systemd passed: {e}"))? {
        return Ok(listener);
    }
    let mut arguments = std::env::args().skip(1);
    match (arguments.next().as_deref(), arguments.next(), arguments.next()) {
        (Some("--listen"), Some(endpoint), None) => {
            let endpoint: Endpoint = endpoint.parse().map_err(|e| format!("{endpoint}: {e}"))?;
            endpoint.bind().await.map_err(|e| format!("{endpoint}: {e}"))
        }
        _ => Err("systemd starts a plugin; to start one by hand, say where it listens: --listen unix:PATH".into()),
    }
}

/// Serves `plugin` on `listener` until `stop` completes, and the call in progress then is answered.
///
/// zlink serves every connection from one task, so this future isn't `Send`: run it on the thread that
/// made it (`block_on`, or `main`), not with `tokio::spawn`.
pub async fn serve(
    plugin: Arc<dyn Plugin>,
    listener: Listener,
    stop: impl Future<Output = ()>,
) -> Result<(), zlink::Error> {
    let service = Service { plugin: Plugin1(plugin) };
    zlink::Server::new(listener.serving("the core"), service).run_until(stop).await?;
    Ok(())
}

/// Until this process is told to stop.
async fn stopped() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            },
            Err(e) => {
                tracing::warn!("can't listen for SIGTERM: {e}");
                pending::<()>().await;
            }
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

/// The whole service on the socket.
#[derive(zlink::Service)]
#[zlink(vendor = "Wrenway", product = "Wrenway plugin", version = env!("CARGO_PKG_VERSION"))]
struct Service {
    plugin: Plugin1,
}

struct Plugin1(Arc<dyn Plugin>);

#[zlink::interface("org.wrenway.Plugin1", types = [Configuration, Filter, Group, Health, Instead, Link, NameList, Step])]
impl Plugin1 {
    /// Which plugin answers, and which version of it.
    async fn get_info(&self) -> Result<Info, Plugin1Error> {
        Ok(self.0.info())
    }

    /// The settings to run with, whole: after `GetInfo` on every connection, and again at every change.
    async fn configure(&self, configuration: Configuration) -> Result<(), Plugin1Error> {
        self.0.configure(configuration).await.map_err(|message| Plugin1Error::Failed { message })
    }

    /// How the plugin is now, for the owner to see.
    async fn status(&self) -> Result<Status, Plugin1Error> {
        Ok(self.0.status().await)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.Plugin1")]
enum Plugin1Error {
    Failed { message: String },
}
