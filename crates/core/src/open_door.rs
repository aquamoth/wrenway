//! The open door (pure, #451, ADR 0023): while it is open, a device nobody has seen before that gets
//! an address goes straight into the access group it is open to, instead of Untrusted. The web UI
//! opens it while it shows a group's QR code, which is the household's ordinary Wi-Fi code.
//!
//! - **Only a new device comes through** ([`Door::lets_in`]): one given its first address since the door
//!   opened, that nobody placed. One the appliance gave an address before stays where it is. A forgotten
//!   device is new again from its next lease on, though it may be heard long before that: one still
//!   connected as it is forgotten is heard in the same second (#471).
//! - **Its first address is the group's already** ([`Door::serve`]): newcomers are served from the
//!   group's subnet, and RADIUS answers with its VLAN, so a new device needs no second address.
//! - **The rules never open**: a device the appliance hasn't placed has Untrusted's rules, whichever
//!   subnet its address is in.

use std::collections::BTreeSet;

use jiff::{SignedDuration, Timestamp};
use wrenway_hal::{Dhcp, Radius};

use crate::{
    derive,
    observations::{SeenDevice, SeenInfrastructure},
    resources::Author,
    state::{DeviceId, GroupId, State},
};

/// How long a door is open, unless it is closed before.
pub const OPEN_FOR: SignedDuration = SignedDuration::from_mins(5);

/// A door open to one access group. There is one at a time, in memory only: a core that starts has
/// none open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Door {
    /// Which door it is, since the core started: whoever closes it names it, so a page never closes
    /// one opened after its own.
    pub id: u64,
    pub group: GroupId,
    /// Who opened it, and so who lets each device in, as History says.
    pub opened_by: Author,
    /// When it was opened and when it closes by itself, by the HAL's clock.
    pub opened_at: Timestamp,
    pub closes_at: Timestamp,
    /// The devices it let in, oldest first.
    pub let_in: Vec<DeviceId>,
}

impl Door {
    /// Whether it is open at `now`, by the HAL's clock. A clock set back to before it was opened
    /// closes it too: nobody can tell how long it has been open.
    pub fn open_at(&self, now: Timestamp) -> bool {
        self.opened_at <= now && now < self.closes_at
    }

    /// Whether there is anything to open to in `state`: the router is set up, and the group exists.
    pub fn stands_in(&self, state: &State) -> bool {
        state.activated && state.group_ids().contains(&self.group)
    }

    /// Whether `seen` may come through: it had been given no address when the door opened, since it was
    /// first seen or came back once forgotten, and nobody placed it, or reserved an address for it. One it let in already doesn't again: whoever took it out meant it.
    pub fn lets_in(&self, state: &State, seen: &SeenDevice) -> bool {
        self.stands_in(state)
            && seen.first_leased.is_none_or(|at| at >= self.opened_at)
            && !state.devices.contains_key(&seen.id)
            && !state.merged_devices.contains_key(&seen.id)
            && !self.let_in.contains(&seen.id)
            && !derive::forgot_device(state, seen)
            // An address reserved for it says which group it is in (#496).
            && derive::reserved_for(state, seen).is_none()
    }

    /// Makes `dhcp` and `radius` serve a newcomer as one of the group's: its address from the group's
    /// subnet, its VLAN the group's. A device that may come through is still a newcomer until its
    /// lease lets it in, though the HAL saw it on the network first, so it isn't sent to Untrusted in
    /// between. A switch or an access point nobody trusted yet, a newcomer to DHCP otherwise, keeps its
    /// address in Untrusted's subnet.
    pub fn serve(
        &self,
        dhcp: &mut Dhcp,
        radius: &mut Radius,
        state: &State,
        seen: &[SeenDevice],
        items: &[SeenInfrastructure],
    ) {
        let Some(vlan) = derive::group(state, &self.group, None).and_then(|group| group.spec.vlan) else { return };
        if !self.stands_in(state) || derive::group_subnet(state, &self.group).is_none() {
            return;
        }
        let items = derive::known_infrastructure(state, items);
        let coming: BTreeSet<&String> =
            seen.iter().filter(|seen| self.lets_in(state, seen)).flat_map(|seen| &seen.hardware_addresses).collect();
        let placed: BTreeSet<String> = dhcp.groups.iter().flat_map(|group| group.devices.iter().cloned()).collect();
        for group in &mut dhcp.groups {
            group.devices.retain(|address| !coming.contains(address));
            if group.id == GroupId::untrusted().0 {
                let waiting = items.iter().map(|item| &item.hardware_address).filter(|a| !placed.contains(*a));
                group.devices.extend(waiting.cloned());
                group.devices.sort();
                group.devices.dedup();
            }
        }
        dhcp.newcomers = Some(self.group.0.clone());
        radius.devices.retain(|device| !coming.contains(&device.hardware_address));
        radius.default_vlan = Some(vlan);
    }
}
