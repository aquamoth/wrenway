use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use serde::Serialize;
use zlink::Reply;

use crate::{
    Disk, FileRefusal, Firmware, Hal, HalError, InstallPhase, InstallProgress, OtherSlot, OtherState, Transport,
    UpgradeFile, UpgradeProgress,
};

pub(super) struct InstallInterface(pub(super) Arc<dyn Hal>);

/// The disks an install could use.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct Disks {
    disks: Vec<Disk>,
}

#[zlink::interface(
    "org.wrenway.hal.Install",
    types = [Disk, Transport, InstallProgress, InstallPhase, Firmware, OtherSlot, OtherState, UpgradeFile, FileRefusal, UpgradeProgress]
)]
impl InstallInterface {
    /// The disks of the box an install could use, the one it runs from among them. None unless the
    /// box runs live.
    async fn disks(&self) -> Result<Disks, InstallError> {
        Ok(Disks { disks: self.0.disks().await? })
    }

    /// Installs onto `disk`, carrying the directory `carry` onto the new /var. Call it with `more`:
    /// it streams each phase, up to remove_media, and ends as the box restarts from its disk, or
    /// with an error when the install fails.
    #[zlink(more)]
    async fn install(
        &self,
        more: bool,
        disk: String,
        carry: String,
    ) -> impl Stream<Item = Result<Reply<InstallProgress>, InstallError>> + Unpin + use<> {
        // Streamed either way: see `observe`.
        let _ = more;
        match self.0.install(&disk, &carry).await {
            Ok(stream) => stream
                .map(|phase| match phase {
                    Ok(phase) => Ok(Reply::new(Some(InstallProgress { phase })).set_continues(Some(true))),
                    Err(e) => Err(e.into()),
                })
                .boxed(),
            Err(e) => futures_util::stream::iter([Err(e.into())]).boxed(),
        }
    }

    /// The box's system version and its upgrades now: each slot, and the upgrade files plugged in.
    async fn firmware_now(&self) -> Result<Firmware, InstallError> {
        Ok(self.0.firmware().await?)
    }

    /// Writes the upgrade file `file`, one plugged in or one at an absolute path, into the other slot and restarts into it on trial. Call it with
    /// `more`: it streams how much is written, and ends as the box restarts, or with an error.
    #[zlink(more)]
    async fn upgrade(
        &self,
        more: bool,
        file: String,
    ) -> impl Stream<Item = Result<Reply<UpgradeProgress>, InstallError>> + Unpin + use<> {
        let _ = more;
        match self.0.upgrade(&file).await {
            Ok(stream) => stream
                .map(|progress| match progress {
                    Ok(progress) => Ok(Reply::new(Some(progress)).set_continues(Some(true))),
                    Err(e) => Err(e.into()),
                })
                .boxed(),
            Err(e) => futures_util::stream::iter([Err(e.into())]).boxed(),
        }
    }

    /// Goes back to the version the box ran before. It answers once the box has started going down.
    async fn go_back(&self) -> Result<(), InstallError> {
        Ok(self.0.go_back().await?)
    }

    /// Cancels the upgrade being written: its stream then ends with an error.
    async fn cancel_upgrade(&self) -> Result<(), InstallError> {
        Ok(self.0.cancel_upgrade().await?)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Install")]
pub(super) enum InstallError {
    Failed { message: String },
}

impl From<HalError> for InstallError {
    fn from(e: HalError) -> Self {
        InstallError::Failed { message: e.to_string() }
    }
}
