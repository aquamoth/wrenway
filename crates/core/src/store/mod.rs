//! The store: the core's database and the only source of truth. The HAL keeps nothing between
//! boots but the plugins it unpacked and their data.
//!
//! [`Store`] is the trait the rest of the core uses; [`SqliteStore`] is the implementation, on
//! SQLite with its C library built in. Inside it, the current state is one JSON document, each
//! revision is one row holding a whole state with when, who and a summary, the wizard's place, the
//! sessions and the confirm window are rows of their own, observations are normal tables, and so are
//! the uploaded icons, which a state names by their hash, and what is kept of each plugin.

#[cfg(test)]
pub(crate) mod power_cut;
mod sqlite;

pub use sqlite::{SCHEMA_VERSION, SqliteStore};

use wrenway_hal::Lease;

use crate::{
    name_lists::KeptFilter,
    observations::{LikelyKind, SeenDevice, SeenInfrastructure},
    resources::{Revision, RevisionId, RevisionStatus, SpeedResult},
    snmp::Found,
    state::{AccountId, DeviceId, InfrastructureId, InfrastructureKind, PluginId, PluginVersion, State, WizardPlace},
};

#[derive(Debug, thiserror::Error)]
#[error("the store failed: {0}")]
pub struct StoreError(String);

impl StoreError {
    /// The store holds something it can't: a broken invariant, such as a revision that is gone.
    pub fn new(message: impl Into<String>) -> Self {
        StoreError(message.into())
    }
}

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

/// The confirm window, as the store keeps it while one is open: a risky change was applied and is
/// pending until `deadline`, by the HAL's clock. Every revision after `reverts_to` is in it: a
/// confirm keeps them, and a revert returns to the state of `reverts_to`, the last confirmed one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub reverts_to: RevisionId,
    pub deadline: jiff::Timestamp,
}

impl Window {
    /// Whether it is Activate's: it reverts to the state setup left ([`WindowAfter::Activation`]),
    /// the private revision 0.
    pub fn activates(&self) -> bool {
        self.reverts_to == RevisionId(0)
    }

    /// How long it gives to confirm: Activate's is longer ([`crate::resources::ACTIVATE_WITHIN`]).
    pub fn within(&self) -> jiff::SignedDuration {
        match self.activates() {
            true => crate::resources::ACTIVATE_WITHIN,
            false => crate::resources::CONFIRM_WITHIN,
        }
    }
}

/// What the box heard of a switch or an access point it never read over SNMP (#207): the name and
/// the model its LLDP gave, and the address the device it was heard as before had, if any.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeardItem<'a> {
    pub name: Option<&'a str>,
    pub model: Option<&'a str>,
    pub ip_address: Option<&'a str>,
}

/// What the router keeps of a plugin outside the state, so that no rollback changes it. What is on the
/// disk is the HAL's to say: this is only which version to prefer, and what is left to do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeptPlugin {
    /// The last version that passed its trial here, or was installed.
    pub version: Option<PluginVersion>,
    /// The version whose trial failed: only a newer one is offered.
    pub failed: Option<PluginVersion>,
    /// Remove was asked, and its files and data aren't erased yet.
    pub erase: bool,
    /// The names it last said some access groups are to be refused (#383). It holds until the plugin says
    /// another or is removed, whether it runs or not.
    pub filter: Option<KeptFilter>,
}

/// What saving a revision does to the confirm window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAfter {
    /// Nothing: it stays as it is, open or not.
    Unchanged,
    /// First activation over setup Wi-Fi keeps a private snapshot of the wizard.
    Activation { deadline: jiff::Timestamp },
    /// The revision is pending until `deadline`. With no window open it opens one, which reverts to
    /// the revision before it. With one open it joins it: the window still reverts to the revision
    /// it did, so every change in it reverts together, and its deadline moves to `deadline`.
    Pending { deadline: jiff::Timestamp },
    /// The revision is a revert: it closes the window.
    Closed,
}

/// Everything the core keeps. Calls are quick and blocking; the engine makes them under a lock.
pub trait Store: Send {
    // ---- the state model ----

    /// The current state: everything anyone set. A fresh store has the empty state.
    fn state(&self) -> Result<State, StoreError>;
    fn save_state(&mut self, state: &State) -> Result<(), StoreError>;
    /// The highest number an access group an owner created had in any state saved here
    /// ([`crate::state::GroupId::own`]), 0 while none was ever made: the next one gets a higher one
    /// ([`State::next_own_group`]), so a deleted group's id is never used again, not even after a
    /// rollback, a revert or a restore to before it was made.
    fn last_own_group(&self) -> Result<u32, StoreError>;

    /// The whole store as one SQLite database image, as its file would hold it: everything in it,
    /// the sessions included, read in one go, so it is consistent. What the configuration file holds.
    fn image(&mut self) -> Result<Vec<u8>, StoreError>;

    // ---- revisions: history, from Activate on ----

    /// Saves `state` as the current state and as the next revision, with when, who and a summary
    /// (`made`), and does `window` to the confirm window, in one transaction: the state never becomes
    /// current without its revision, nor a risky one without its window, nor the other way round.
    /// The revision it answers is the state now, whatever `made.same_as_now` says.
    /// Answers the revision, numbered: the first is revision 1. This is how every change that becomes
    /// a revision is saved, Activate's first.
    fn save_revision(
        &mut self,
        state: &State,
        made: &RevisionStatus,
        window: WindowAfter,
    ) -> Result<Revision, StoreError> {
        self.save_revision_removing(state, made, window, &[])
    }
    /// [`Store::save_revision`], and in the same transaction marks each of the `removed` plugins to be
    /// erased ([`KeptPlugin::erase`]): what a change that removes plugins is saved with.
    fn save_revision_removing(
        &mut self,
        state: &State,
        made: &RevisionStatus,
        window: WindowAfter,
        removed: &[PluginId],
    ) -> Result<Revision, StoreError>;
    /// Every revision, oldest first. Empty until Activate.
    fn revisions(&self) -> Result<Vec<Revision>, StoreError>;
    /// The newest revisions, newest first: at most `limit`, and with `before`, only those older than
    /// that one. Each comes with when, who, its summary and whether the appliance is as at
    /// it now, without the state it holds.
    fn latest_revisions(&self, before: Option<RevisionId>, limit: usize) -> Result<Vec<Revision>, StoreError>;
    /// Every revision after `id`, oldest first, each without the state it holds: those in a confirm
    /// window that reverts to `id`.
    fn revisions_after(&self, id: RevisionId) -> Result<Vec<Revision>, StoreError>;
    /// The whole state a revision holds, exactly as it was saved; `None` for a revision there isn't.
    fn revision_state(&self, id: RevisionId) -> Result<Option<State>, StoreError>;

    // ---- the confirm window, a row of its own ----

    /// The confirm window, while one is open.
    fn window(&self) -> Result<Option<Window>, StoreError>;
    /// Closes the window: it was confirmed, and every revision in it stays.
    fn close_window(&mut self) -> Result<(), StoreError>;
    /// Restore the private pre-activation snapshot and drop only unconfirmed history.
    fn undo_activation(&mut self) -> Result<State, StoreError>;
    /// While Activate's confirm window is open, the state as setup left it, which a revert restores
    /// ([`Store::undo_activation`]); `None` at any other time.
    fn setup_snapshot(&self) -> Result<Option<State>, StoreError>;
    /// Moves the open window's deadline.
    fn move_deadline(&mut self, deadline: jiff::Timestamp) -> Result<(), StoreError>;

    // ---- the wizard's place, a row of its own ----

    /// Where the first-boot wizard is. A fresh store is at its first step.
    fn wizard_place(&self) -> Result<WizardPlace, StoreError>;
    fn save_wizard_place(&mut self, place: &WizardPlace) -> Result<(), StoreError>;

    // ---- sessions: who is signed in ----

    /// Keeps a new session of `account`, by its token's hash, started on `device` (`None` when the
    /// appliance couldn't tell which device the request came from).
    fn add_session(
        &mut self,
        token_hash: &str,
        account: &AccountId,
        device: Option<&DeviceId>,
    ) -> Result<(), StoreError>;
    /// Records `user_agent` as the browser someone signed in from on `device` (#224), which tells the
    /// system it likely runs. Answers whether that changed what the store had.
    fn record_browser(&mut self, device: &DeviceId, user_agent: &str) -> Result<bool, StoreError>;
    /// Ends every session started on `device`: their browsers are signed out.
    fn end_sessions_on(&mut self, device: &DeviceId) -> Result<(), StoreError>;
    /// Ends every session of `account`: their browsers are signed out.
    fn end_sessions_of(&mut self, account: &AccountId) -> Result<(), StoreError>;
    /// Ends every session of `account` but the one with this token hash.
    fn end_other_sessions_of(&mut self, account: &AccountId, token_hash: &str) -> Result<(), StoreError>;
    /// The account whose session has this token hash, if there is one.
    fn session_account(&self, token_hash: &str) -> Result<Option<AccountId>, StoreError>;
    /// The device the session with this token hash was started on: `None` when there is no such
    /// session, or the appliance couldn't tell its device.
    fn session_device(&self, token_hash: &str) -> Result<Option<DeviceId>, StoreError>;

    // ---- observations: devices ----

    /// Every device the HAL has reported, in the order they were first seen. A switch or an access
    /// point is no device: one heard or leased as a device is left out once it has answered as one
    /// (any of its hardware addresses is in [`Store::seen_infrastructure`]), here and in every
    /// other read of devices, so it is placed and named as infrastructure alone.
    fn seen_devices(&self) -> Result<Vec<SeenDevice>, StoreError>;
    fn seen_device(&self, id: &DeviceId) -> Result<Option<SeenDevice>, StoreError>;
    /// The device whose latest lease has the IP address `ip_address`, as the HAL reported it. When
    /// several still have it (a device left, and its address went to another), the one that got it
    /// last; `None` when no device's latest lease has it.
    fn seen_device_at(&self, ip_address: &str) -> Result<Option<SeenDevice>, StoreError>;
    /// The latest hostname the device or the switch or access point with the hardware address
    /// `hardware_address` (any case) asked for an address with, if it gave one (#314).
    fn leased_hostname(&self, hardware_address: &str) -> Result<Option<String>, StoreError>;
    /// Records a lease seen at `at`, which is also where a switch or an access point with that
    /// hardware address is now. A hardware address the store doesn't know is a new device, first
    /// seen then; a known one is the same device, seen again. Answers the device as recorded, even
    /// when it answered as a switch or an access point, which reads of devices leave out.
    fn record_lease(&mut self, lease: &Lease, at: jiff::Timestamp) -> Result<SeenDevice, StoreError>;
    /// Records `name` as the one the device with the hardware address `hardware_address` (any case) announced
    /// for itself (#506), and `kind` as what it is, when it told. One the store doesn't know is no device yet, and nothing is recorded. Answers
    /// whether that changed what the store had.
    fn record_announced(
        &mut self,
        hardware_address: &str,
        name: &str,
        kind: Option<LikelyKind>,
    ) -> Result<bool, StoreError>;
    /// Records a hardware address the HAL heard online at `at`, at `ip_address` when it said: one
    /// no device and no switch or access point has is a new device, first seen then, at that
    /// address, with no name. Answers the new device, or `None` when the hardware address is known.
    fn record_heard_device(
        &mut self,
        hardware_address: &str,
        ip_address: Option<&str>,
        at: jiff::Timestamp,
    ) -> Result<Option<SeenDevice>, StoreError>;
    /// Records what answered as a device over SNMP at `at`, at a fixed address. A hardware address
    /// the store doesn't know is a new device, first seen then, at the address it answered at and
    /// named as it named itself; a known one is that device, named so only when nothing named it
    /// yet, since its lease says more. Answers the device, and whether it is new.
    fn record_found_device(&mut self, found: &Found, at: jiff::Timestamp) -> Result<(SeenDevice, bool), StoreError>;
    /// Records device `id` as a new device, heard again at `at` once someone forgot it (#165): under
    /// the same id, the next generation of it ([`SeenDevice::generation`]) is first seen then, with its
    /// hardware addresses and its latest lease. Answers the new device.
    fn record_device_anew(&mut self, id: &DeviceId, at: jiff::Timestamp) -> Result<SeenDevice, StoreError>;

    // ---- observations: switches and access points ----

    /// Every switch and access point found, in the order they were first found.
    fn seen_infrastructure(&self) -> Result<Vec<SeenInfrastructure>, StoreError>;
    fn seen_infrastructure_item(&self, id: &InfrastructureId) -> Result<Option<SeenInfrastructure>, StoreError>;
    /// Records a switch or access point (`kind`) found at `at`, as it answered over SNMP. A
    /// hardware address the store doesn't know as one is a new item, first seen then; a known one
    /// is the same item, found again, with what it answered now (a name or a model it no longer
    /// gives is kept).
    fn record_infrastructure(
        &mut self,
        found: &Found,
        kind: InfrastructureKind,
        at: jiff::Timestamp,
    ) -> Result<SeenInfrastructure, StoreError>;
    /// Records a switch or access point (`kind`) heard on a box port at `at`, not read over SNMP
    /// (#207): by its LLDP, or by tagged frames the box drops. A hardware address the store doesn't
    /// know as one is a new item, first seen then, as `heard` has it, which it answers. A known one
    /// keeps its kind and address, and takes only a name or a model it has none of; `None`.
    fn record_heard_infrastructure(
        &mut self,
        hardware_address: &str,
        kind: InfrastructureKind,
        heard: &HeardItem<'_>,
        at: jiff::Timestamp,
    ) -> Result<Option<SeenInfrastructure>, StoreError>;
    /// Takes the known switch or access point at `hardware_address` for what a driver recognised it
    /// as: its `kind`, its model, and the default name that goes with them, where it gives one.
    /// `false`, and nothing written, for one that is of that model already.
    fn take_infrastructure_for(
        &mut self,
        hardware_address: &str,
        kind: InfrastructureKind,
        model: &str,
        name: Option<&str>,
    ) -> Result<bool, StoreError>;
    /// Removes switch or access point `id`: it was never the home's. Its id isn't given to another.
    fn remove_infrastructure(&mut self, id: &InfrastructureId) -> Result<(), StoreError>;
    /// Records switch or access point `id` as a new one, heard or found again at `at` once someone
    /// forgot it, as [`Store::record_device_anew`] records a device: the next generation of it, under
    /// the same id, with all it last answered, first found then.
    fn record_infrastructure_anew(
        &mut self,
        id: &InfrastructureId,
        at: jiff::Timestamp,
    ) -> Result<SeenInfrastructure, StoreError>;
    /// Records that the switch or access point at `ip_address` asked the appliance's RADIUS server
    /// at `at`, by the HAL's clock: it does RADIUS. The first time is kept; later ones change nothing.
    /// Answers the items found at that address (none when none was found there).
    fn record_radius_request(
        &mut self,
        ip_address: &str,
        at: jiff::Timestamp,
    ) -> Result<Vec<SeenInfrastructure>, StoreError>;
    /// Records that a device connected on the switch or access point `id` at `at`, by the HAL's clock,
    /// while it had never asked the appliance's RADIUS server: the evidence that it doesn't put devices
    /// on their group's VLAN. The first time is kept; later ones change nothing.
    fn record_connected_unasked(&mut self, id: &InfrastructureId, at: jiff::Timestamp) -> Result<(), StoreError>;
    /// Records that the wiring had the way up to the switch or access point `id` pass over an access
    /// point's Wi-Fi (#203): it is an extender, or behind one, so it waits for the owner's trust. It
    /// stays so, whatever the wiring has later.
    fn record_over_wifi(&mut self, id: &InfrastructureId) -> Result<(), StoreError>;
    /// The link the wiring last had to each adopted switch or access point, and to each in the Black
    /// hole, as last kept ([`crate::observations::Readings::held`], #259): what places one offline
    /// when the core starts again.
    fn held_links(&self) -> Result<std::collections::BTreeMap<InfrastructureId, crate::wiring::Link>, StoreError>;
    /// Keeps `held` as those links, in place of every one kept before.
    fn save_held_links(
        &mut self,
        held: &std::collections::BTreeMap<InfrastructureId, crate::wiring::Link>,
    ) -> Result<(), StoreError>;

    // ---- speed tests, apart from the state (#417) ----

    /// What the last speed test of each target measured: `internet`, or a switch's or an access point's id.
    fn speed_results(&self) -> Result<std::collections::BTreeMap<String, SpeedResult>, StoreError>;
    /// Keeps `result` as `target`'s, in place of the one before.
    fn save_speed_result(&mut self, target: &str, result: &SpeedResult) -> Result<(), StoreError>;

    // ---- plugins, apart from the state (#368) ----

    /// What is kept of each plugin outside the state, by id.
    fn kept_plugins(&self) -> Result<std::collections::BTreeMap<PluginId, KeptPlugin>, StoreError>;
    /// Keeps `kept` of plugin `id`, in place of what was kept.
    fn keep_plugin(&mut self, id: &PluginId, kept: &KeptPlugin) -> Result<(), StoreError>;
    /// Keeps nothing of plugin `id` any more: it is erased.
    fn forget_plugin(&mut self, id: &PluginId) -> Result<(), StoreError>;
    /// The serial of the newest plugin index accepted, 0 before the first. No older one is taken.
    fn plugin_index_serial(&self) -> Result<u64, StoreError>;
    fn save_plugin_index_serial(&mut self, serial: u64) -> Result<(), StoreError>;
    /// The number of the next plugins area handed to the HAL: higher than every one before it, and than
    /// `told`, the one the HAL last told. A store that was restored may have forgotten that one.
    fn next_plugin_area(&mut self, told: u64) -> Result<u64, StoreError>;

    // ---- uploaded icons, apart from the state (#225) ----

    /// Keeps the PNG `png` as the uploaded icon `hash` (its SHA-256), uploaded at `at` by the HAL's
    /// clock (`None` when nobody could tell). Answers whether it is new: one kept already stays as
    /// it is, uploaded at `at` from now on.
    fn keep_icon(&mut self, hash: &str, png: &[u8], at: Option<jiff::Timestamp>) -> Result<bool, StoreError>;
    /// The PNG of the uploaded icon `hash`, if it is kept.
    fn icon(&self, hash: &str) -> Result<Option<Vec<u8>>, StoreError>;
    /// The hash of every uploaded icon kept.
    fn icons(&self) -> Result<std::collections::BTreeSet<String>, StoreError>;
    /// Removes every uploaded icon that neither the current state nor any revision names, and answers
    /// their hashes. With `uploaded_before`, only those uploaded before it, by the HAL's clock: one
    /// uploaded since may be named by the next change. One whose upload time nobody could tell is
    /// removed only without `uploaded_before`, as the core starts.
    fn remove_unnamed_icons(&mut self, uploaded_before: Option<jiff::Timestamp>) -> Result<Vec<String>, StoreError>;
}
