//! The box itself: turning it off or restarting it, and following an install onto its disk.

use std::time::Duration;

use futures_util::{StreamExt, stream::BoxStream};
use wrenway_hal::{HalError, InstallPhase};

use super::failed;
use crate::{
    install,
    power::{self, Power},
    tools,
};

/// Turns the box off or restarts it: its target, started through PID 1 ([`power`]).
#[cfg(target_os = "linux")]
pub(super) async fn go_down(power: Power) -> Result<(), HalError> {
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
