//! The state model: the typed document of everything anyone set (intent). The store keeps it as
//! one document; after Activate each revision is one of these.
//!
//! What the appliance only observes, such as which devices it has seen, is not here: that is in
//! [`crate::observations`]. A resource's `spec` comes from here, its `status` from observations
//! and derivation.
//!
//! The document is stored as JSON. A field added later needs `#[serde(default)]`, so that a
//! document saved before it still reads.

mod devices;
mod groups;

pub use devices::{DeviceId, DeviceSpec, DeviceSpecPatch};
pub use groups::GroupId;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    /// The devices someone set something for. A device that the HAL reported and nobody touched
    /// has no entry here, and has the default spec (see [`crate::derive::device`]).
    #[serde(default)]
    pub devices: BTreeMap<DeviceId, DeviceSpec>,
}
