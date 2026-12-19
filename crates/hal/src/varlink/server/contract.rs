use std::sync::Arc;

use crate::{CardProblem, Hal, HalError, Handshake};

pub(super) struct ContractInterface(pub(super) Arc<dyn Hal>);

#[zlink::interface("org.wrenway.hal.Contract", types = [CardProblem])]
impl ContractInterface {
    /// The first call when the core connects: the contract version and what the HAL is.
    async fn handshake(&self) -> Result<Handshake, ContractError> {
        self.0.handshake().await.map_err(Into::into)
    }
}

#[derive(Debug, zlink::ReplyError, zlink::introspect::ReplyError)]
#[zlink(interface = "org.wrenway.hal.Contract")]
pub(super) enum ContractError {
    Failed { message: String },
}

impl From<HalError> for ContractError {
    fn from(e: HalError) -> Self {
        ContractError::Failed { message: e.to_string() }
    }
}
