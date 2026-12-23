//! The daemons the HAL runs, each under the box's own service manager: systemd's units on Debian,
//! procd's services on OpenWrt ([`crate::openwrt::procd`]). A daemon goes by its unit's name on both,
//! and its state by systemd's words (`active`, `inactive`, `activating`, `failed`). Neither ties a
//! daemon to the HAL: one that stops or restarts leaves them running. A thin edge.

use crate::{
    openwrt::procd,
    platform::{self, Platform},
    tools::run,
};

/// The state of `unit` now.
pub async fn state(unit: &str) -> Result<String, String> {
    match platform::now() {
        Platform::Debian => {
            Ok(run("systemctl", &["show", "--property=ActiveState", "--value", unit]).await?.trim().to_string())
        }
        Platform::OpenWrt => procd::state(unit).await,
    }
}

/// `unit`'s current run: another with each start. Empty when it has never run.
pub async fn invocation(unit: &str) -> Result<String, String> {
    match platform::now() {
        Platform::Debian => {
            Ok(run("systemctl", &["show", "--property=InvocationID", "--value", unit]).await?.trim().to_string())
        }
        Platform::OpenWrt => procd::invocation(unit).await,
    }
}

/// Starts `unit`, answering once it is ready.
pub async fn start(unit: &str) -> Result<(), String> {
    match platform::now() {
        Platform::Debian => run("systemctl", &["start", unit]).await.map(drop),
        Platform::OpenWrt => procd::start(unit).await,
    }
}

/// Restarts `unit`, or starts it when it isn't running, answering once it is ready.
pub async fn restart(unit: &str) -> Result<(), String> {
    match platform::now() {
        Platform::Debian => run("systemctl", &["restart", unit]).await.map(drop),
        Platform::OpenWrt => procd::start(unit).await,
    }
}

/// Stops `unit`; one that isn't running is stopped already.
pub async fn stop(unit: &str) -> Result<(), String> {
    match platform::now() {
        Platform::Debian => run("systemctl", &["stop", unit]).await.map(drop),
        Platform::OpenWrt => procd::stop(unit).await,
    }
}

/// Lets a `unit` that failed too often in a row start again. procd never gives up on one.
pub async fn reset_failed(unit: &str) -> Result<(), String> {
    match platform::now() {
        Platform::Debian => run("systemctl", &["reset-failed", unit]).await.map(drop),
        Platform::OpenWrt => Ok(()),
    }
}

/// SIGHUP to `unit`'s main process: it reads again what it reads on one.
pub async fn hang_up(unit: &str) -> Result<(), String> {
    match platform::now() {
        Platform::Debian => run("systemctl", &["kill", "--signal=SIGHUP", "--kill-whom=main", unit]).await.map(drop),
        Platform::OpenWrt => procd::hang_up(unit).await,
    }
}
