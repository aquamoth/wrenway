use std::sync::Arc;

use futures_util::{Stream, StreamExt};
use serde::Serialize;
use zlink::Reply;

use crate::{Disk, Hal, HalError, InstallPhase, InstallProgress, Transport};

pub(super) struct InstallInterface(pub(super) Arc<dyn Hal>);

/// The disks an install could use.
#[derive(Debug, Serialize, zlink::introspect::Type)]
pub(super) struct Disks {
    disks: Vec<Disk>,
}

#[zlink::interface("org.wrenway.hal.Install", types = [Disk, Transport, InstallProgress, InstallPhase])]
impl InstallInterface {
    /// The disks of the box an install could use, the one it runs from among them. None unless the
    /// box runs live.
    async fn disks(&self) -> Result<Disks, InstallError> {
        Ok(Disks { disks: self.0.disks().await? })
    }

    /// With no carry, upgrade only the inactive slot. Otherwise install onto `disk`, carrying the directory `carry` onto the new /var. Call it with `more`:
    /// it streams each phase, up to remove_media, and ends as the box restarts from its disk, or
    /// with an error when the install fails.
    #[zlink(more)]
    async fn install(
        &self,
        more: bool,
        disk: String,
        carry: Option<String>,
    ) -> impl Stream<Item = Result<Reply<InstallProgress>, InstallError>> + Unpin + use<> {
        // Streamed either way: see `observe`.
        let _ = more;
        match self.0.install(&disk, carry.as_deref()).await {
            Ok(stream) => stream
                .map(|phase| match phase {
                    Ok(phase) => Ok(Reply::new(Some(InstallProgress { phase })).set_continues(Some(true))),
                    Err(e) => Err(e.into()),
                })
                .boxed(),
            Err(e) => futures_util::stream::iter([Err(e.into())]).boxed(),
        }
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
