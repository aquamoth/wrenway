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
mod anomalies;
mod country;
mod devices;
mod firmware;
mod groups;
pub mod icons;
mod infrastructure;
mod lan;
mod plugins;
mod reserved_addresses;
mod schedules;
mod setup;
mod time_zone;
mod wans;
mod wifi;

pub use accounts::{Account, AccountId, Role, check_password};
pub use anomalies::{AnomalyKey, AnomalyKind};
pub use country::{Country, check_country, countries, country_name, suggested_country};
pub use devices::{DeviceId, DeviceSpec, DeviceSpecPatch};
pub use firmware::{FirmwareSpec, FirmwareSpecPatch, Ring};
pub use groups::{GroupId, GroupSpec, GroupSpecPatch, RateLimit};
pub use infrastructure::{
    InfrastructureId, InfrastructureIntent, InfrastructureKind, InfrastructureSpec, InfrastructureSpecPatch, ItemPort,
};
pub use lan::{InfrastructureNetwork, LanSubnet};
pub(crate) use plugins::no_plugin;
pub use plugins::{Plugin, PluginId, PluginSpecPatch, PluginVersion, plugin_id};
pub use reserved_addresses::{ReservedAddressSpec, ReservedAddressSpecPatch, checked_hardware_address};
pub use schedules::{
    BlockChange, BlockSpec, Day, Override, OverrideKind, ScheduleId, ScheduleSpec, ScheduleSpecPatch, TimeOfDay,
};
pub use setup::{SetupSpecPatch, Step, WizardPlace, check_activate, check_wizard_open, steps};
pub use time_zone::{TimeZoneSpec, TimeZoneSpecPatch, check_time_zone, time_zones};
pub use wans::{EndMobileAfter, Internet, WanSpecPatch};
pub use wifi::{MAX_WIFI_NAME, MAX_WIFI_PASSWORD, MIN_WIFI_PASSWORD, WifiSpec, WifiSpecPatch};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::refusal::Refusal;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct State {
    /// The devices someone set something for. A device that the HAL reported and nobody touched
    /// has no entry here, and has the default spec (see [`crate::derive::device`]).
    #[serde(default)]
    pub devices: BTreeMap<DeviceId, DeviceSpec>,
    /// The access groups someone set something for, such as a new name, and every group an owner
    /// created ([`GroupId::is_own`]), which is here from the moment it is made. A built-in group
    /// nobody changed has no entry here, and has its default spec (see [`GroupId::default_spec`]).
    #[serde(default, deserialize_with = "groups::saved_groups")]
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
    /// Whether mobile internet over USB is the home's only internet (#507), so that every port belongs
    /// to the home: `wan_port` is then `None`. Left out of the document while it isn't.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wan_mobile: bool,
    /// Whether the home goes without internet on purpose: every port belongs to the home then too, and
    /// `wan_port` and `wan_mobile` name nothing. Left out of the document while it doesn't.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wan_offline: bool,
    /// When what is open on a phone's mobile internet is ended once the internet cable works again.
    #[serde(default, skip_serializing_if = "EndMobileAfter::is_default")]
    pub end_mobile_after: EndMobileAfter,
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
    /// The overrides of the schedules' blocks (skip, delay, end). One whose block has passed is
    /// simply over: it changes nothing any more, and it is dropped at the next change to the
    /// schedules or their overrides (see [`crate::derive::lasting_overrides`]).
    #[serde(default)]
    pub overrides: Vec<Override>,
    /// The device driving setup: the one the admin password was saved from (the claim, see
    /// [`crate::rules::claim`]). Until Activate it is the one device that is routed, in Home; every
    /// other device stays in the setup group, which reaches only the appliance. `None` before the password is saved, when it was saved from no
    /// device the appliance can tell, and from Activate on, when first boot is over.
    #[serde(default)]
    pub driving_setup: Option<DeviceId>,
    /// The switches and access points someone set something for: a name, an access group, trust.
    /// One that was found and nobody touched has no entry here, and has the default spec: the name
    /// it gave for itself, in Untrusted, not trusted (see [`crate::derive::infrastructure_spec`]).
    #[serde(default)]
    pub infrastructure: BTreeMap<InfrastructureId, InfrastructureIntent>,
    /// The household's Wi-Fi: its name and password. `None` until the appliance has Wi-Fi to
    /// configure, which in this build is the first access point the owner trusts, out of the Black
    /// hole: that change brings it in with a suggestion (see [`WifiSpec::suggested`]). Once it is
    /// here it stays, so the wizard's Wi-Fi step stays too.
    #[serde(default)]
    pub wifi: Option<WifiSpec>,
    /// The LAN subnet, once the appliance has picked it (see [`crate::lan_pick`]): it picks one when
    /// a HAL first connects, and again before Activate when an upstream lease lands in it. It is
    /// intent the appliance sets for itself, kept here so it survives a restart, and from Activate
    /// on every revision holds it, fixed.
    #[serde(default)]
    pub lan: Option<LanSubnet>,
    /// The Infrastructure network's subnet and VLAN, once the appliance has picked them (see
    /// [`crate::group_addressing`]): it picks them with the group subnets and VLANs, saves them as
    /// the state, as it saves the LAN subnet, and keeps them. `None` until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infrastructure_network: Option<InfrastructureNetwork>,
    /// The appliance's time zone, by its IANA name, such as `America/New_York`: the browser's that
    /// saved the admin password, sent with it without asking. `None` until then, when the appliance
    /// tells the time in UTC (see [`State::time_zone`]). The owner may choose another (#475).
    #[serde(default)]
    pub time_zone: Option<String>,
    /// The secret the switches and access points the appliance knows share with its RADIUS server
    /// ([`crate::radius`]): the appliance picks it when a HAL first connects, as it picks the LAN
    /// subnet, and keeps it, so a switch set up by hand with it keeps working. `None` until then.
    #[serde(default)]
    pub radius_secret: Option<String>,
    /// The SNMP community the switches and access points the appliance knows are set up to answer,
    /// read-only, in place of `public` ([`crate::community`], #194): the appliance picks it when a
    /// HAL first connects, as it picks the RADIUS secret, and keeps it. `None` until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snmp_community: Option<String>,
    /// The switches the appliance adopted (#205), by hardware address (lowercase), each with the
    /// admin password it gave it ([`crate::adoption`]): kept as the RADIUS secret is, since the switch
    /// keeps it whatever the appliance does, so a rollback, a revert or a restore to before keeps it
    /// too, and a switch forgotten and found again still has it. Left out of the document while there
    /// are none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub adopted: std::collections::BTreeMap<String, AdoptedSwitch>,
    /// What Try again needs of each switch or access point whose last adoption changed it before it
    /// failed (#258), by hardware address (lowercase): above all the admin password that adoption set
    /// on it, which the device keeps whatever the appliance does, so it is kept as `adopted`'s are,
    /// across a restart. It tells the device as it is now, so a rollback, a revert or a restore keeps
    /// the one there is now ([`crate::adoption::kept_from`]). Gone once the device is adopted, or
    /// found back at its factory settings. Left out of the document while there are none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub retries: std::collections::BTreeMap<String, AdoptionRetry>,
    /// The last upgrade of each adopted switch or access point that failed (#416), by hardware address
    /// (lowercase): kept from just before the device begins to install it, so a restart of the router in
    /// the middle of it tells too, until one works. As `retries`, it tells the device as it is now, so a
    /// rollback, a revert or a restore keeps the one there is now. Left out of the document while there
    /// are none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub failed_upgrades: std::collections::BTreeMap<String, FailedUpgrade>,
    /// The anomalies the owner accepted as the household's proper configuration, which closes them
    /// (see [`AnomalyKey`]). Left out of the document while there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_anomalies: Vec<AnomalyKey>,
    /// The devices someone forgot (#163), each with the generation of it that was forgotten (see
    /// [`crate::observations::SeenDevice::generation`]). While the store's device is that
    /// generation, the appliance lists it nowhere and places it nowhere, though the store keeps what
    /// it observed of it, so that a rollback to before brings it back as it was. Once a forgotten
    /// device is heard again, it is a new device: the next generation, under the same id (#165),
    /// with nothing set for it, which this no longer hides; and a rollback to before the Forget
    /// still brings back what was set for it then. Left out of the document while there are none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub forgotten_devices: BTreeMap<DeviceId, u32>,
    /// The switches and access points someone forgot, as [`State::forgotten_devices`] are: one
    /// heard again, or found again, is a new one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub forgotten_infrastructure: BTreeMap<InfrastructureId, u32>,
    /// The devices the owner said are one machine with another (#287): each one merged, by its id,
    /// with the id of the device it was merged into, the one the appliance knew first, which keeps
    /// what was set for it. What was set for the merged one is gone, and it is listed nowhere of its
    /// own: its hardware addresses are the other's (see [`crate::derive::known_devices`]). The store
    /// keeps what it observed of it, so a rollback to before the merge has both as they were, and
    /// splitting its hardware address off has it back as a device with nothing set for it. Always
    /// one step: a device merged into is never merged into another itself. Left out of the
    /// document while there are none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub merged_devices: BTreeMap<DeviceId, DeviceId>,
    /// The addresses reserved for a device each (#496), by its hardware address (lowercase): the DHCP
    /// server gives each to its device alone. Each is in the subnet of an access group, which a device
    /// nobody placed is in once it is seen (see [`crate::derive::device_spec`]). Left out of the
    /// document while there are none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reserved_addresses: BTreeMap<String, ReservedAddressSpec>,
    /// The plugins the owner installed, by id, each with the settings they changed. Which version of
    /// each runs is no part of it (see [`Plugin`]). Left out of the document while there are none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugins: BTreeMap<PluginId, Plugin>,
    /// Which releases of Wrenway the router follows, and whether and when it and its plugins
    /// update by themselves. Left out of the document while nobody changed it.
    #[serde(default, skip_serializing_if = "FirmwareSpec::is_default")]
    pub firmware: FirmwareSpec,
}

impl State {
    /// Whether the admin password is saved: the root account exists.
    pub fn password_saved(&self) -> bool {
        !self.accounts.is_empty()
    }

    /// Every access group there is, in the order they are offered: the one place that says which
    /// groups exist, which a device, a schedule or a switch may name and clients list. Home first,
    /// then the groups owners created, in the order they were made, then Visitors, Untrusted and the
    /// Black hole.
    pub fn group_ids(&self) -> Vec<GroupId> {
        let [home, rest @ ..] = GroupId::built_in();
        let mut own: Vec<GroupId> = self.groups.keys().filter(|id| id.is_own()).cloned().collect();
        own.sort_by_key(GroupId::own_number);
        std::iter::once(home).chain(own).chain(rest).collect()
    }

    /// The number the next access group an owner creates gets ([`GroupId::own`]): one more than the
    /// highest any group had, here or in `made_before`, the highest the store ever saw
    /// ([`crate::store::Store::last_own_group`]), so a deleted group's id is never used again, not
    /// even after a rollback to before it was made.
    pub fn next_own_group(&self, made_before: u32) -> u32 {
        self.groups.keys().filter_map(GroupId::own_number).chain([made_before]).max().unwrap_or(0) + 1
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

/// One thing a change did to a device or an access group, as a revision's summary says it. One
/// change can do several things at once (a client may send a new name and a pause together), so
/// each has two wordings: `first`, in full, naming the item, for when it comes first ("Paused
/// device \"tablet\""), and `then`, about "it", for when it follows another ("paused it").
struct Done {
    first: String,
    then: String,
}

impl Done {
    /// `item` got a new name. `item` is the item as a summary names it: `device "tablet"`.
    fn renamed(item: &str, name: &str) -> Done {
        Done { first: format!("Renamed {item} to \"{name}\""), then: format!("renamed it \"{name}\"") }
    }

    /// `item` was paused, or resumed.
    fn paused(item: &str, paused: bool) -> Done {
        match paused {
            true => Done { first: format!("Paused {item}"), then: "paused it".into() },
            false => Done { first: format!("Resumed {item}"), then: "resumed it".into() },
        }
    }

    /// `item`'s management access was turned on, or off.
    fn management(item: &str, on: bool) -> Done {
        let word = if on { "on" } else { "off" };
        Done {
            first: format!("Turned {word} management access for {item}"),
            then: format!("turned {word} its management access"),
        }
    }

    /// `item`'s devices may reach the internet, or no longer.
    fn internet(item: &str, on: bool) -> Done {
        let word = if on { "on" } else { "off" };
        Done { first: format!("Turned {word} the internet for {item}"), then: format!("turned {word} its internet") }
    }

    /// `item`'s devices may open connections to those of `groups`, by name, or no longer.
    fn connects(item: &str, groups: &str, on: bool) -> Done {
        match on {
            true => {
                Done { first: format!("Let {item} connect to {groups}"), then: format!("let it connect to {groups}") }
            }
            false => Done {
                first: format!("Stopped {item} connecting to {groups}"),
                then: format!("stopped it connecting to {groups}"),
            },
        }
    }

    /// Which sites `item`'s devices use is counted from now on, or no longer.
    fn time_per_site(item: &str, on: bool) -> Done {
        let word = if on { "on" } else { "off" };
        Done {
            first: format!("Turned {word} time per site for {item}"),
            then: format!("turned {word} its time per site"),
        }
    }

    /// `item`'s `what` (its download or upload limit) is this much for each of its devices, or gone.
    fn speed_limit(item: &str, what: &str, kbps: Option<u32>) -> Done {
        match kbps {
            Some(kbps) => Done::set(item, what, &format!("{} Mbit/s", f64::from(kbps) / 1000.0)),
            None => Done { first: format!("Removed the {what} of {item}"), then: format!("removed its {what}") },
        }
    }

    /// `item`'s `what` (such as its subnet) was set to `value`.
    fn set(item: &str, what: &str, value: &str) -> Done {
        Done {
            first: format!("Changed the {what} of {item} to {value}"),
            then: format!("changed its {what} to {value}"),
        }
    }

    /// The summary of everything one change did, in order, or `None` when it did nothing. A change
    /// that did three things reads: `Renamed device "tablet" to "Kitchen tablet", moved it to Home
    /// and paused it`.
    fn summary(done: &[Done]) -> Option<String> {
        let (first, rest) = done.split_first()?;
        let mut text = first.first.clone();
        for (n, next) in rest.iter().enumerate() {
            text += if n + 1 == rest.len() { " and " } else { ", " };
            text += &next.then;
        }
        Some(text)
    }
}

/// A switch or access point the appliance adopted, as the state keeps it (#205).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptedSwitch {
    /// The admin password the appliance gave it: the owner signs in to its own settings page with
    /// it, as its model's user (`admin` on a GS1900, `root` on OpenWrt).
    pub admin_password: String,
    /// The SHA-256 fingerprint of the identity key (TLS certificate or SSH host key) it showed
    /// while it was adopted (#218): every later connection must show it, or nothing is sent. None
    /// for one adopted before it was kept, or over an unpinned channel.
    #[serde(default, alias = "certificate", skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
}

/// What Try again needs of a switch or access point whose last adoption changed it before it failed
/// (#258), as the state keeps it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptionRetry {
    /// Whether Try again is offered: not once one found it lost, unrecognised, or at a step that may
    /// have run and can be neither read back nor run again. The factory reset is the way out then.
    pub offered: bool,
    /// The step the last adoption failed at, by id: every step up to it may have run.
    pub failed_at: String,
    /// Why it failed, and what to do, as the sheet tells it.
    pub why: String,
    /// Where it was reached: where the last adoption started (through the relay to a factory
    /// address), and where it answered on the Infrastructure network, once it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub places: Vec<RetryPlace>,
    /// The admin password the last adoption set on it, or was setting when it failed. Kept before
    /// any step that changes the device runs (#309), so no password set on it is ever forgotten.
    pub admin_password: String,
    /// The password on its label the last adoption signed in with, for a model that asks for one:
    /// the one it has should the router's never have reached it, until it is adopted (#309).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_password: Option<String>,
    /// The last adoption sent it `admin_password`, and its driver didn't put it back at its factory
    /// settings since: it has that password, or still its factory one, and the owner is shown it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_have_password: bool,
    /// The identity key (TLS certificate or SSH host key) it showed, pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    /// What the router last saw of it while it waited for it on the Infrastructure network.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<String>,
}

/// An upgrade of an adopted switch or access point that didn't work (#416).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FailedUpgrade {
    /// The version it was to run.
    pub version: String,
    /// Why it failed; `None` for one the router restarted in the middle of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl FailedUpgrade {
    /// Why it failed, for people.
    pub fn why(&self) -> &str {
        self.why.as_deref().unwrap_or("the router restarted meanwhile")
    }
}

/// Where an adoption reached a device: at `address`, through the HAL's relay to its factory address
/// when `factory` says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPlace {
    pub address: std::net::Ipv4Addr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub factory: Option<wrenway_adoption::FactoryProbe>,
}

impl std::fmt::Debug for AdoptionRetry {
    /// Never the password, should the state ever be written out.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdoptionRetry")
            .field("offered", &self.offered)
            .field("failed_at", &self.failed_at)
            .field("places", &self.places)
            .field("last_seen", &self.last_seen)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for AdoptedSwitch {
    /// Never the password, should the state ever be written out.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdoptedSwitch").finish_non_exhaustive()
    }
}
