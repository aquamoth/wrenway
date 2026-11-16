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
pub use groups::{GroupId, GroupSpec, GroupSpecPatch, Reach};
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

/// A revision's summary of a change to one device or access group, from what it did, in order:
/// `None` when it did nothing. Each thing done comes as two wordings, `(first, then)`: in full when
/// it comes first, naming the item ("Paused device \"tablet\""), and after that as what was done to
/// "it" ("paused it"). So a change that did three things reads: `Renamed device "tablet" to "Kitchen
/// tablet", moved it to Home and paused it`.
fn summary(did: &[(String, String)]) -> Option<String> {
    let ((first, _), rest) = did.split_first()?;
    let mut text = first.clone();
    for (n, (_, then)) in rest.iter().enumerate() {
        text += if n + 1 == rest.len() { " and " } else { ", " };
        text += then;
    }
    Some(text)
}

/// What a pause or a resume did, as [`summary`] takes it: `whose` is the item, as in `device "tablet"`.
fn paused_or_resumed(paused: bool, whose: &str) -> (String, String) {
    match paused {
        true => (format!("Paused {whose}"), "paused it".into()),
        false => (format!("Resumed {whose}"), "resumed it".into()),
    }
}
