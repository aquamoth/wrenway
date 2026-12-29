//! The addresses reserved for a device each (#496): whose each is, and whether it is the one its
//! device gets.
//!
//! A reserved address is one of its access group's subnet, so it says the group too: a device nobody
//! placed, with a reserved address, is in that group from the moment the appliance first sees it
//! ([`reserved_for`], which a device's default spec goes by). A device someone placed is where they put
//! it: in another group its reserved address is out of use until it is back.

use std::net::Ipv4Addr;

use wrenway_hal::{DhcpGroup, DhcpReservation};

use super::group_subnet;
use crate::{
    observations::{SeenDevice, SeenInfrastructure},
    resources::{ReservedAddress, ReservedAddressStatus},
    state::{DeviceSpec, GroupId, ReservedAddressSpec, State},
};

/// The access group whose subnet `address` is in.
pub fn group_at(state: &State, address: Ipv4Addr) -> Option<GroupId> {
    state.group_ids().into_iter().find(|id| group_subnet(state, id).is_some_and(|subnet| subnet.contains(address)))
}

/// Every reserved address as clients see it, lowest address first.
pub fn reserved_addresses(state: &State, seen: &[SeenDevice]) -> Vec<ReservedAddress> {
    let seen = super::known_devices(state, seen);
    let mut all: Vec<ReservedAddress> = state
        .reserved_addresses
        .iter()
        .map(|(hardware_address, spec)| {
            let group = group_at(state, spec.ip_address);
            let device = seen.iter().find(|device| device.hardware_addresses.contains(hardware_address));
            let in_use = match device {
                Some(device) => group.is_some() && group == Some(super::device_spec(state, device).group),
                None => group.is_some(),
            };
            ReservedAddress {
                id: hardware_address.clone(),
                spec: spec.clone(),
                status: ReservedAddressStatus { group, device: device.map(|device| device.id.clone()), in_use },
            }
        })
        .collect();
    all.sort_by_key(|reserved| reserved.spec.ip_address);
    all
}

/// The address reserved for `seen`, at any of its hardware addresses, the first there is.
pub fn reserved_for<'a>(state: &'a State, seen: &SeenDevice) -> Option<&'a ReservedAddressSpec> {
    seen.hardware_addresses.iter().find_map(|address| state.reserved_addresses.get(address))
}

/// `state` with each device of `seen` that `which` picks and that is in its group, under its name,
/// only since an address is reserved for it, placed there for good: so that it stays when the address no
/// longer is.
pub fn placed_for_good(state: &State, seen: &[SeenDevice], which: impl Fn(&SeenDevice, &DeviceSpec) -> bool) -> State {
    let mut placed = state.clone();
    for device in super::known_devices(state, seen).iter() {
        let spec = super::device_spec(state, device);
        if !state.devices.contains_key(&device.id) && reserved_for(state, device).is_some() && which(device, &spec) {
            placed.devices.insert(device.id.clone(), spec);
        }
    }
    placed
}

/// Puts into `groups`, the DHCP area's, each hardware address with a reserved address that the
/// appliance has never seen, in the group whose subnet the address is in: so it gets the address, and on
/// a switch or an access point that asks RADIUS the group's VLAN, from its very first request. Then
/// gives every reserved address: for its device while that is served from the subnet the address is in,
/// and for nobody while it isn't, so that the address is free when the device is back.
pub(super) fn serve(
    state: &State,
    seen: &[SeenDevice],
    items: &[SeenInfrastructure],
    groups: &mut [DhcpGroup],
) -> Vec<DhcpReservation> {
    let mut reserved = Vec::new();
    for (hardware_address, spec) in &state.reserved_addresses {
        let known = seen.iter().any(|device| device.hardware_addresses.contains(hardware_address))
            || items.iter().any(|item| item.hardware_address == *hardware_address);
        let Some(id) = group_at(state, spec.ip_address) else { continue };
        let Some(group) = groups.iter_mut().find(|group| group.id == id.0) else { continue };
        if !known {
            group.devices.push(hardware_address.clone());
            group.devices.sort();
        }
        reserved.push(DhcpReservation {
            hardware_address: group.devices.contains(hardware_address).then(|| hardware_address.clone()),
            ip_address: spec.ip_address.to_string(),
        });
    }
    reserved
}
