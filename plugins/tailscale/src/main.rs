//! The Tailscale plugin: the owner's own devices reach home from anywhere, through the owner's Tailscale
//! account (`docs/plugins/tailscale.md`). It brings Tailscale's program, tailscaled, and
//!
//! - starts it ([`daemon`]), and ends when it does, for systemd to start both again;
//! - keeps it set as the owner wants, and knows how it is ([`keeper`], [`tailnet`]), over its local API
//!   ([`local_api`]);
//! - pings for it ([`ping`]).
//!
//! What tailscaled remembers, such as the identity it signed in with, is in the state directory, and
//! tailscaled's alone.

#[cfg(unix)]
mod daemon;
#[cfg(unix)]
mod keeper;
#[cfg(unix)]
mod local_api;
#[cfg(unix)]
mod ping;
#[cfg(unix)]
mod tailnet;

/// The plugin's id, as `plugin.json` says it.
#[cfg(unix)]
const ID: &str = "tailscale";

/// The environment variable that names another control server than Tailscale's own, for tests alone:
/// nothing sets it on a router.
#[cfg(unix)]
const CONTROL: &str = "WRENWAY_TAILSCALE_CONTROL";

#[cfg(unix)]
fn main() -> std::process::ExitCode {
    if ping::is_asked() { ping::run() } else { plugin() }
}

#[cfg(unix)]
#[tokio::main(flavor = "current_thread")]
async fn plugin() -> std::process::ExitCode {
    use std::{path::PathBuf, process::ExitCode, sync::Arc};

    let Some(state) = std::env::var_os("STATE_DIRECTORY").map(PathBuf::from) else {
        eprintln!("STATE_DIRECTORY names no folder to keep the sign-in in");
        return ExitCode::FAILURE;
    };
    // The plugin's own folder: its root on the router, and wherever the program is in development.
    let folder = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from)).unwrap_or("/".into());
    let control = std::env::var(CONTROL).ok();
    let keeper = Arc::new(keeper::Keeper::new(local_api::LocalApi::new(daemon::socket()), control));
    let tailscaled = async {
        // It runs as it was last set, so not before what the owner wants now is known.
        keeper.told().await;
        let mut tailscaled = match daemon::start(&folder, &state) {
            Ok(started) => started,
            Err(e) => return tracing::error!("can't start tailscaled: {e}"),
        };
        tokio::select! {
            status = tailscaled.wait() => match status {
                Ok(status) => tracing::error!("tailscaled ended: {status}"),
                Err(e) => tracing::error!("tailscaled is lost: {e}"),
            },
            () = keeper.keep() => tracing::error!("tailscaled is given up, and started again"),
        }
    };
    tokio::select! {
        ended = wrenway_plugin::run(keeper::Tailscale(keeper.clone())) => ended,
        () = tailscaled => ExitCode::FAILURE,
    }
}

#[cfg(not(unix))]
fn main() -> std::process::ExitCode {
    eprintln!("the Tailscale plugin runs on Linux only");
    std::process::ExitCode::FAILURE
}
