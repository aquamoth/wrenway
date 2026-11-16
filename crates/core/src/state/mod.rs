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
mod schedules;
mod setup;
mod wans;

pub use accounts::{Account, AccountId, Role, check_password};
pub use devices::{DeviceId, DeviceSpec, DeviceSpecPatch};
pub use groups::{GroupId, GroupSpec, GroupSpecPatch, Reach};
pub use schedules::{BlockSpec, Day, ScheduleId, ScheduleSpec, ScheduleSpecPatch, TimeOfDay};
pub use setup::{SetupSpecPatch, Step, WizardPlace, check_activate, check_wizard_open};
pub use wans::WanSpecPatch;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::refusal::Refusal;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    /// The devices someone set something for. A device that the HAL reported and nobody touched
    /// has no entry here, and has the default spec (see [`crate::derive::device`]).
    #[serde(default)]
    pub devices: BTreeMap<DeviceId, DeviceSpec>,
    /// The access groups someone set something for, such as a new name. A built-in group nobody
    /// changed has no entry here, and has its default spec (see [`GroupId::default_spec`]).
    #[serde(default)]
    pub groups: BTreeMap<GroupId, GroupSpec>,
    /// The accounts that can sign in. Empty until the admin password is saved, which creates the
    /// root account; from then on the API needs a session.
    #[serde(default)]
    pub accounts: BTreeMap<AccountId, Account>,
    /// The WAN port the owner set by hand, by the number printed on the box; `None` while the
    /// appliance picks it by itself. A hand choice is intent, so it is kept here, survives a
    /// restart, and no lease on another port moves it.
    #[serde(default)]
    pub wan_port: Option<u32>,
    /// Whether the appliance is activated: first boot is over, devices are routed as their access
    /// groups say, and the WAN no longer moves by itself (`wan_port` is where it stays, or `None`
    /// for no WAN). Activate sets it once, together with revision 1, so every revision holds it set
    /// and no rollback can undo it; only a factory reset goes back to first boot.
    #[serde(default)]
    pub activated: bool,
    /// The schedules, by id. Their blocks are worked out from these and the time whenever they are
    /// needed (see [`crate::derive::blocks`]), never kept, so a restart or a rollback is right at
    /// once, even in the middle of a block.
    #[serde(default)]
    pub schedules: BTreeMap<ScheduleId, ScheduleSpec>,
}

impl State {
    /// Whether the admin password is saved: the root account exists.
    pub fn password_saved(&self) -> bool {
        !self.accounts.is_empty()
    }
}

/// The longest name a device or an access group can have, in characters.
pub const MAX_NAME: usize = 64;

/// A name as someone typed it, trimmed, or why it can't be one: it needs 1 to [`MAX_NAME`]
/// characters. `whose` says whose name it is, as the refusal begins: "A device's".
fn checked_name(name: &str, whose: &str) -> Result<String, Refusal> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME {
        return Err(Refusal::invalid("invalid_name", format!("{whose} name needs 1 to {MAX_NAME} characters.")));
    }
    Ok(name.to_string())
}
