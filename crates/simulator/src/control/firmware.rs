//! `org.wrenway.simulator.Firmware`: the simulated box's two slots, the USB sticks holding upgrade
//! files, and the end of a trial.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wrenway_hal::{FileRefusal, Firmware, OtherSlot, OtherState, UpgradeFile};

use crate::world::World;

pub struct FirmwareInterface(pub Arc<World>);

/// The box's firmware, as its HAL tells it now.
#[derive(Debug, Serialize, Deserialize, zlink::introspect::Type)]
pub struct Told {
    pub firmware: Firmware,
}

#[zlink::interface(
    "org.wrenway.simulator.Firmware",
    types = [Firmware, OtherSlot, OtherState, UpgradeFile, FileRefusal]
)]
impl FirmwareInterface {
    /// A USB stick holding one upgrade file is plugged in: `version`, named `name`
    /// (`wrenway-<version>-sim.wwupdate` unless given), and refused for `refused` whatever its
    /// version. A file of the version running is refused as `running`, an older one as `older`.
    async fn plug_stick(
        &self,
        version: String,
        name: Option<String>,
        refused: Option<FileRefusal>,
    ) -> Result<Told, FirmwareError> {
        let firmware = self.0.plug_upgrade(&version, name, refused);
        println!("a stick with an upgrade file is in: {}", serde_json::to_string(&firmware.files).unwrap_or_default());
        Ok(Told { firmware })
    }

    /// Every stick holding upgrade files is pulled.
    async fn unplug_sticks(&self) -> Result<Told, FirmwareError> {
        println!("the sticks with upgrade files are out");
        Ok(Told { firmware: self.0.unplug_upgrades() })
    }

    /// The trial of the version running ends: `passed`, it is kept; otherwise the box restarts, back
    /// on the other slot's version, the one tried failed. Refused (`NoTrial`) while none runs.
    async fn end_trial(&self, passed: bool) -> Result<Told, FirmwareError> {
        let firmware = self.0.end_trial(passed).map_err(|_| FirmwareError::NoTrial)?;
        println!("the trial {}", if passed { "passed: the version is kept" } else { "failed: restarting" });
        Ok(Told { firmware })
    }
}

#[zlink::proxy("org.wrenway.simulator.Firmware")]
pub trait FirmwareProxy {
    async fn plug_stick(
        &mut self,
        version: &str,
        name: Option<&str>,
        refused: Option<FileRefusal>,
    ) -> zlink::Result<Result<Told, FirmwareError>>;
    async fn unplug_sticks(&mut self) -> zlink::Result<Result<Told, FirmwareError>>;
    async fn end_trial(&mut self, passed: bool) -> zlink::Result<Result<Told, FirmwareError>>;
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.simulator.Firmware")]
pub enum FirmwareError {
    /// The version running is on no trial: there is none to end.
    NoTrial,
}
