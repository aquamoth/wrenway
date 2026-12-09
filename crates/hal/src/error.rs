/// Why a call to the HAL didn't work.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HalError {
    /// Nothing answered: no HAL is running yet, or it went away. The core reconnects.
    #[error("the HAL can't be reached: {0}")]
    Unreachable(String),
    /// The HAL answered, and it failed, or it answered something that isn't the contract.
    #[error("the HAL failed: {0}")]
    Failed(String),
}
