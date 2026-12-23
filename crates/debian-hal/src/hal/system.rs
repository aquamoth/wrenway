//! The box itself: turning it off or restarting it, and following an install onto its disk.

use std::time::Duration;

use futures_util::{StreamExt, stream::BoxStream};
use wrenway_hal::{HalError, InstallPhase, UpgradeProgress};

use super::failed;
use crate::{
    firmware, install, openwrt, platform,
    power::{self, Power},
    tools,
};

/// Turns the box off or restarts it: its target, started through PID 1 ([`power`]).
#[cfg(target_os = "linux")]
pub(super) async fn go_down(power: Power) -> Result<(), HalError> {
    if platform::openwrt() {
        return openwrt::power::go_down(power).await.map_err(failed);
    }
    let target = power::target(power);
    crate::bus::start_unit(target, power::JOB_MODE).await.map_err(|e| failed(format!("can't start {target}: {e}")))
}

#[cfg(not(target_os = "linux"))]
pub(super) async fn go_down(_: Power) -> Result<(), HalError> {
    Err(HalError::Failed("the Debian HAL runs on Linux only".into()))
}

#[cfg(target_os = "linux")]
pub(super) async fn start_install() -> Result<(), HalError> {
    crate::bus::start_unit(install::UNIT, "replace")
        .await
        .map_err(|e| failed(format!("can't start {}: {e}", install::UNIT)))
}

#[cfg(not(target_os = "linux"))]
pub(super) async fn start_install() -> Result<(), HalError> {
    Err(HalError::Failed("the Debian HAL runs on Linux only".into()))
}

/// How often the HAL looks at the install unit's status.
const LOOK_AT_THE_INSTALL_EVERY: Duration = Duration::from_millis(250);

/// The install unit's phases, from its run after the one `before` (its `InvocationID` then): each new
/// phase once, a failure as the stream's last item. Once the disk is ready it stops looking, since
/// the stick, and `systemctl` with it, goes before the box restarts; the stream ends with the HAL.
pub(super) fn follow_install(before: String) -> BoxStream<'static, Result<InstallPhase, HalError>> {
    struct Following {
        before: String,
        started: bool,
        last: Option<InstallPhase>,
        over: bool,
    }
    let following = Following { before, started: false, last: None, over: false };
    futures_util::stream::unfold(following, |mut f| async move {
        if f.over {
            return None;
        }
        loop {
            tokio::time::sleep(LOOK_AT_THE_INSTALL_EVERY).await;
            let (invocation, active, status) = match tools::unit_state(install::UNIT).await {
                Ok(state) => state,
                Err(e) => {
                    f.over = true;
                    return Some((Err(failed(e)), f));
                }
            };
            if invocation.is_empty() || invocation == f.before {
                continue;
            }
            f.started = true;
            match install::seen(&active, &status, f.started) {
                install::Seen::Nothing => {}
                install::Seen::Failed(why) => {
                    f.over = true;
                    return Some((Err(failed(format!("the install failed: {why}"))), f));
                }
                install::Seen::Phase(phase) if Some(phase) != f.last => {
                    f.last = Some(phase);
                    if phase == InstallPhase::RemoveMedia {
                        f.over = true;
                    }
                    return Some((Ok(phase), f));
                }
                install::Seen::Phase(_) => {}
            }
        }
    })
    .chain(futures_util::stream::pending())
    .boxed()
}

/// Writes the upgrade program's request and starts its unit through PID 1: gives the unit's run
/// before it (its `InvocationID`), to follow the new one.
pub(super) async fn start_upgrade(request: &firmware::Request) -> Result<String, HalError> {
    let json = serde_json::to_string(request).map_err(|e| failed(e.to_string()))?;
    std::fs::write(firmware::REQUEST, json).map_err(|e| failed(format!("{}: {e}", firmware::REQUEST)))?;
    let (before, _, _) = tools::unit_state(firmware::UNIT).await.map_err(failed)?;
    start(firmware::UNIT).await?;
    Ok(before)
}

#[cfg(target_os = "linux")]
async fn start(unit: &str) -> Result<(), HalError> {
    crate::bus::start_unit(unit, "replace").await.map_err(|e| failed(format!("can't start {unit}: {e}")))
}

#[cfg(not(target_os = "linux"))]
async fn start(_: &str) -> Result<(), HalError> {
    Err(HalError::Failed("the Debian HAL runs on Linux only".into()))
}

/// How far the upgrade unit's run after `before` has written, each new share once; a failure as
/// the stream's last item. It ends when the unit does, as the box restarts.
pub(super) fn follow_upgrade(before: String) -> BoxStream<'static, Result<UpgradeProgress, HalError>> {
    struct Following {
        before: String,
        last: Option<u32>,
        over: bool,
    }
    let following = Following { before, last: None, over: false };
    futures_util::stream::unfold(following, |mut f| async move {
        if f.over {
            return None;
        }
        loop {
            tokio::time::sleep(LOOK_AT_THE_INSTALL_EVERY).await;
            let (invocation, active, status) = match tools::unit_state(firmware::UNIT).await {
                Ok(state) => state,
                Err(e) => {
                    f.over = true;
                    return Some((Err(failed(e)), f));
                }
            };
            if invocation.is_empty() || invocation == f.before {
                continue;
            }
            match firmware::seen_unit(&active, &status) {
                firmware::Seen::Nothing => {}
                firmware::Seen::Failed(why) => {
                    f.over = true;
                    return Some((Err(failed(format!("the upgrade failed: {why}"))), f));
                }
                firmware::Seen::Done => {
                    f.over = true;
                    if f.last != Some(100) {
                        return Some((Ok(UpgradeProgress { percent: 100 }), f));
                    }
                    return None;
                }
                firmware::Seen::Writing(percent) if Some(percent) != f.last => {
                    f.last = Some(percent);
                    return Some((Ok(UpgradeProgress { percent }), f));
                }
                firmware::Seen::Writing(_) => {}
            }
        }
    })
    .boxed()
}

/// Cancels the upgrade unit's run while it writes: SIGUSR1 to the program, which stops at its next
/// mebibyte and fails, leaving the slot unbootable. The unit refuses a manual stop: killing it could
/// cut `sgdisk` short in the disk's partition table.
pub(super) async fn cancel_upgrade() -> Result<(), HalError> {
    let (_, active, status) = tools::unit_state(firmware::UNIT).await.map_err(failed)?;
    if let Some(why) = firmware::refuse_cancel(&active, &status) {
        return Err(failed(why));
    }
    tools::run("systemctl", &["kill", "--kill-whom=main", "--signal=SIGUSR1", firmware::UNIT]).await.map_err(failed)?;
    tracing::warn!("cancelling the upgrade, as the core asked");
    Ok(())
}
