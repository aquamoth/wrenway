//! The store: the core's database and the only source of truth. The HAL keeps nothing between
//! boots.
//!
//! [`Store`] is the trait the rest of the core uses; [`SqliteStore`] is the implementation, on
//! SQLite with its C library built in. Inside it, the state model is one JSON document, and
//! observations are normal tables.

mod sqlite;

pub use sqlite::SqliteStore;

use wrenway_hal::Lease;

use crate::{
    observations::SeenDevice,
    state::{DeviceId, State},
};

#[derive(Debug, thiserror::Error)]
#[error("the store failed: {0}")]
pub struct StoreError(String);

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError(e.to_string())
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        StoreError(format!("the saved state doesn't read: {e}"))
    }
}

/// Everything the core keeps. Calls are quick and blocking; the engine makes them under a lock.
pub trait Store: Send {
    // ---- the state model ----

    /// The current state: everything anyone set. A fresh store has the empty state.
    fn state(&self) -> Result<State, StoreError>;
    fn save_state(&mut self, state: &State) -> Result<(), StoreError>;

    // ---- observations: devices ----

    /// Every device the HAL has reported, in the order they were first seen.
    fn seen_devices(&self) -> Result<Vec<SeenDevice>, StoreError>;
    fn seen_device(&self, id: &DeviceId) -> Result<Option<SeenDevice>, StoreError>;
    /// Records a lease seen at `at`. A hardware address the store doesn't know is a new device,
    /// first seen then; a known one is the same device, seen again.
    fn record_lease(&mut self, lease: &Lease, at: jiff::Timestamp) -> Result<SeenDevice, StoreError>;
}
