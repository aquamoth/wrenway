//! The HAL and systemd: telling systemd it is ready and still alive (`Type=notify`, `WatchdogSec=`).
//! The socket systemd opened for it (`wrenway-hal.socket`) is `Listener::from_systemd`'s.

use std::time::Duration;

use sd_notify::NotifyState;

/// How often the HAL tells systemd it is alive. The unit's `WatchdogSec=` is 30 seconds, so a
/// HAL that hangs is restarted within 30.
pub const WATCHDOG_EVERY: Duration = Duration::from_secs(10);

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
