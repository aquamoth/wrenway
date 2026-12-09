//! The HAL and systemd: the socket systemd opened for it (`wrenway-hal.socket`), and telling
//! systemd it is ready and still alive (`Type=notify`, `WatchdogSec=`).

use std::{os::fd::FromRawFd, time::Duration};

use sd_notify::NotifyState;

/// How often the HAL tells systemd it is alive. The unit's `WatchdogSec=` is 30 seconds, so a
/// HAL that hangs is restarted within 30.
pub const WATCHDOG_EVERY: Duration = Duration::from_secs(10);

/// The listening Unix socket systemd handed this process, if it handed one.
pub fn socket() -> std::io::Result<Option<std::os::unix::net::UnixListener>> {
    let mut fds = sd_notify::listen_fds()?;
    match (fds.next(), fds.len()) {
        (None, _) => Ok(None),
        // SAFETY: systemd passed this descriptor to this process (`LISTEN_PID` names it), and
        // nothing else here owns it. Rust can't check that; systemd's protocol guarantees it.
        (Some(fd), 0) => Ok(Some(unsafe { std::os::unix::net::UnixListener::from_raw_fd(fd) })),
        (Some(_), more) => Err(std::io::Error::other(format!(
            "systemd passed {} sockets; the HAL listens on one (ListenStream=)",
            more + 1
        ))),
    }
}

/// Tells systemd the HAL is ready: it holds its socket and knows its ports. Nothing happens when
/// systemd didn't start it.
pub fn ready() -> std::io::Result<()> {
    sd_notify::notify(&[NotifyState::Ready])
}

/// Tells systemd the HAL is alive, every [`WATCHDOG_EVERY`], for as long as it runs.
pub async fn keep_alive() {
    let mut every = tokio::time::interval(WATCHDOG_EVERY);
    loop {
        every.tick().await;
        if let Err(e) = sd_notify::notify(&[NotifyState::Watchdog]) {
            tracing::warn!("can't tell systemd the HAL is alive: {e}");
        }
    }
}
