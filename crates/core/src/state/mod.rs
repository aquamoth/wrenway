//! The state model: the typed document of everything anyone set (intent). The store keeps it as
//! one document; after Activate each revision is one of these.
//!
//! What the appliance only observes, such as which devices it has seen, is not here: that is in
//! [`crate::observations`]. A resource's `spec` comes from here, its `status` from observations
//! and derivation. The wizard's place ([`WizardPlace`]) is something people set too, but it is
//! kept in a row of its own, since no revision holds it.
//!
//! The document is stored as JSON. A field added later needs `#[serde(default)]`, so that a
//! document saved before it still reads.

mod accounts;
mod devices;
mod groups;
mod setup;
mod wans;

pub use accounts::{Account, AccountId, Role, check_password};
pub use devices::{DeviceId, DeviceSpec, DeviceSpecPatch};
pub use groups::GroupId;
pub use setup::{SetupSpecPatch, Step, WizardPlace};
pub use wans::WanSpecPatch;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    /// The devices someone set something for. A device that the HAL reported and nobody touched
    /// has no entry here, and has the default spec (see [`crate::derive::device`]).
    #[serde(default)]
    pub devices: BTreeMap<DeviceId, DeviceSpec>,
    /// The accounts that can sign in. Empty until the admin password is saved, which creates the
    /// root account; from then on the API needs a session.
    #[serde(default)]
    pub accounts: BTreeMap<AccountId, Account>,
    /// The WAN port the owner set by hand, by the number printed on the box; `None` while the
    /// appliance picks it by itself. A hand choice is intent, so it is kept here, survives a
    /// restart, and no lease on another port moves it.
    #[serde(default)]
    pub wan_port: Option<u32>,
}

impl State {
    /// Whether the admin password is saved: the root account exists.
    pub fn password_saved(&self) -> bool {
        !self.accounts.is_empty()
    }
}
