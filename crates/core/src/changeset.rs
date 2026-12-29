//! Changesets: every change people make to the state, as operations, each defined once here, and
//! several of them made together. Pure logic, no I/O, like the rules, but for draws of the OS's
//! random generator: the Wi-Fi that the first trusted access point brings in is a fresh suggestion
//! ([`WifiSpec::suggested`]), and a new access group's subnet is picked at random
//! ([`group_addressing::pick`]), so a preview shows one and applying saves another.
//!
//! The writes people make every day are each an [`Operation`]: a change to a device, an access group
//! created, changed or deleted, an address reserved or released, a change to the WAN, a schedule created, changed or deleted, an
//! override of one of its blocks, a change to a switch, an access point or the Wi-Fi, a plugin
//! installed, changed or removed, and a change to what the router updates to. A single
//! write (such as `PATCH /devices/{id}`) is a changeset with one operation, and it is worked out by
//! the same [`Operation::apply`]; a changeset (`POST /changesets`) makes several in order, all
//! or none ([`apply_all`]), and they are saved as one revision. So there is one definition of what
//! each operation does, whichever way it arrives.
//!
//! Three changes that become revisions are not operations. Activate and a rollback are actions of
//! their own, each with its own path. A new password is left out because a preview hands its
//! changeset back as it was sent, which would send the password back in plain text, and because
//! working out its hash takes tens of milliseconds and memory that only a real change should cost.
//! The Wi-Fi's password is no such secret: any signed-in session reads it, to share it, so a change
//! to the Wi-Fi is an operation like any other.

use jiff::Zoned;
use serde::{Deserialize, Serialize};

use crate::{
    derive, group_addressing,
    observations::{Checks, Online, Ports, Readings, SeenDevice, SeenInfrastructure},
    refusal::Refusal,
    resources::{AnomalySpecPatch, Difference, RevisionId, Wan, WanId},
    state::{
        AnomalyKey, AnomalyKind, DeviceId, DeviceSpecPatch, FirmwareSpecPatch, GroupId, GroupSpec, GroupSpecPatch,
        InfrastructureId, InfrastructureIntent, InfrastructureSpecPatch, ItemPort, Override, OverrideKind, Plugin,
        PluginId, PluginSpecPatch, ReservedAddressSpecPatch, ScheduleId, ScheduleSpec, ScheduleSpecPatch, State,
        TimeZoneSpecPatch, WanSpecPatch, WifiSpec, WifiSpecPatch, checked_hardware_address, no_plugin,
    },
};

/// One change in a changeset: what one single write does, with what it names (the path's id) and
/// what it sends (its body).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    /// Change a device, as `PATCH /devices/{id}` does.
    UpdateDevice {
        #[schema(value_type = String, example = "1")]
        id: DeviceId,
        spec: DeviceSpecPatch,
    },
    /// Forget a device, as `DELETE /devices/{id}` does: everything set for it goes, and it is listed
    /// nowhere; heard again, it is a new device, in Untrusted.
    ForgetDevice {
        #[schema(value_type = String, example = "1")]
        id: DeviceId,
    },
    /// Say device `id` and device `with` are one machine, as `POST /devices/{id}/merge` does (#287):
    /// the one the appliance knew first keeps its name, access group, icon and everything else set
    /// for it, and takes the other's hardware addresses; what was set for the other goes, and it is
    /// listed nowhere of its own.
    MergeDevices {
        #[schema(value_type = String, example = "1")]
        id: DeviceId,
        #[schema(value_type = String, example = "2")]
        with: DeviceId,
    },
    /// Split a hardware address off device `id`, as `POST /devices/{id}/split` does (#287): it is
    /// not part of this machine, so it is a device of its own again, with nothing set for it: in
    /// Home before Activate, in Untrusted from Activate on.
    SplitDevice {
        #[schema(value_type = String, example = "1")]
        id: DeviceId,
        #[schema(example = "02:00:00:00:00:05")]
        hardware_address: String,
    },
    /// Create an access group of the owner's own, as `POST /groups` does: `spec` needs a name, and
    /// may set anything else a change to a group may. It gets the next id of the appliance's own (a
    /// number never used before), and a group subnet and VLAN picked for it unless `spec` gives them.
    /// Home may connect to it from the start.
    CreateGroup { spec: GroupSpecPatch },
    /// Change an access group, as `PATCH /groups/{id}` does.
    UpdateGroup {
        #[schema(value_type = String, example = "home")]
        id: GroupId,
        spec: GroupSpecPatch,
    },
    /// Delete an access group an owner created, as `DELETE /groups/{id}` does: its devices move to
    /// `devices_to` (Untrusted unless given), and its schedules lose it, a schedule that covered no
    /// other group going with it.
    DeleteGroup {
        #[schema(value_type = String, example = "1")]
        id: GroupId,
        /// The access group its devices move to: Untrusted unless given.
        #[serde(default = "GroupId::untrusted")]
        #[schema(value_type = String, example = "untrusted")]
        devices_to: GroupId,
    },
    /// Change a WAN, as `PATCH /wans/{id}` does.
    UpdateWan {
        #[schema(value_type = String, example = "1")]
        id: WanId,
        spec: WanSpecPatch,
    },
    /// Reserve an address for a device, or change the one reserved for it, by its hardware address
    /// (`PUT /reserved-addresses/{id}`).
    ReserveAddress {
        #[schema(example = "02:00:00:00:00:01")]
        id: String,
        spec: ReservedAddressSpecPatch,
    },
    /// Reserve an address for a device no longer (`DELETE /reserved-addresses/{id}`).
    ReleaseAddress {
        #[schema(example = "02:00:00:00:00:01")]
        id: String,
    },
    /// Create a schedule, as `POST /schedules` does. It gets the next id of the appliance's own.
    CreateSchedule { spec: ScheduleSpec },
    /// Change a schedule, as `PATCH /schedules/{id}` does.
    UpdateSchedule {
        #[schema(value_type = String, example = "1")]
        id: ScheduleId,
        spec: ScheduleSpecPatch,
    },
    /// Delete a schedule, as `DELETE /schedules/{id}` does.
    DeleteSchedule {
        #[schema(value_type = String, example = "1")]
        id: ScheduleId,
    },
    /// Make an override of one block of a schedule, as `POST /schedules/{id}/overrides` does.
    OverrideBlock {
        #[schema(value_type = String, example = "1")]
        id: ScheduleId,
        kind: OverrideKind,
        /// The block, by its `scheduled_start`: RFC 3339, with any offset.
        #[schema(value_type = String, format = DateTime, example = "2030-01-07T21:00:00-05:00")]
        block: jiff::Timestamp,
    },
    /// Change a switch or an access point, as `PATCH /infrastructure/{id}` does.
    UpdateInfrastructure {
        #[schema(value_type = String, example = "1")]
        id: InfrastructureId,
        spec: InfrastructureSpecPatch,
    },
    /// Change the household's Wi-Fi, as `PATCH /wifi` does.
    UpdateWifi { spec: WifiSpecPatch },
    /// Accept a limitation, which closes it, or take that back, as `PATCH /anomalies/{id}` does.
    UpdateAnomaly {
        #[schema(example = "shared_port:1:3")]
        id: String,
        spec: AnomalySpecPatch,
    },
    /// Install a plugin on offer, as `POST /plugins/{id}/install` does: only the root account may.
    InstallPlugin {
        #[schema(value_type = String, example = "example")]
        id: PluginId,
    },
    /// Change a plugin's settings, as `PATCH /plugins/{id}` does.
    UpdatePlugin {
        #[schema(value_type = String, example = "example")]
        id: PluginId,
        spec: PluginSpecPatch,
    },
    /// Remove a plugin, as `DELETE /plugins/{id}` does: its data is erased once no confirm window is
    /// open. One installed again in the same changeset keeps it. Only the root account may.
    RemovePlugin {
        #[schema(value_type = String, example = "example")]
        id: PluginId,
    },
    /// Change which releases the router follows and whether and when it updates itself, as `PATCH
    /// /system/firmware` does: only the root account may.
    UpdateFirmware { spec: FirmwareSpecPatch },
    /// Change the time zone the appliance tells the time of day in, as `PATCH /system/time-zone` does:
    /// only the root account may.
    UpdateTimeZone { spec: TimeZoneSpecPatch },
}

/// What an operation reads besides the state: what the appliance observes, and the time.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context<'a> {
    /// Every device the HAL has reported: a device that nobody changed has its default spec.
    pub seen: &'a [SeenDevice],
    /// The box's ports and what each sees upstream; `None` while no HAL is connected.
    pub ports: Option<&'a Ports>,
    /// The HAL's clock, in the appliance's time zone; `None` while nobody can tell the time.
    pub now: Option<&'a Zoned>,
    /// Every switch and access point found: one that nobody changed has its default spec.
    pub infrastructure: &'a [SeenInfrastructure],
    /// How the appliance's latest check of each switch and access point went, which clients see
    /// with it.
    pub checks: Option<&'a Checks>,
    /// What each switch and access point told of its wiring over SNMP lately.
    pub readings: Option<&'a Readings>,
    /// When each device was handed over to the subnet it is served from, as the engine keeps it
    /// ([`derive::HandedOver`]); `None`: none is known.
    pub handed_over: Option<&'a derive::HandedOver>,
    /// The highest number an access group an owner created ever had in the store
    /// ([`crate::store::Store::last_own_group`]): a new one gets a higher one.
    pub last_own_group: u32,
    /// The uploaded images the store keeps, by hash (#225), which a spec may name as its icon;
    /// `None`: none.
    pub icons: Option<&'a std::collections::BTreeSet<String>>,
    /// The registered adoption drivers' model catalog, for model-specific hand-setup and LLDP facts.
    pub catalog: Option<&'a crate::adoption::Catalog>,
    /// What is on offer and on the disk of plugins; `None`: nothing.
    pub plugins: Option<&'a crate::plugins::Known>,
}

/// A change worked out: the whole state with it made, and what it did, as a revision's summary
/// says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub state: State,
    pub summary: String,
}

impl Operation {
    /// Whether what it does depends on the time: a schedule's blocks, and which overrides last, are
    /// told by the HAL's clock, and the last reading may be from the last alarm, hours ago. So once
    /// such a change is saved, the clock is read afresh to work out what follows; any other needs no
    /// HAL to be made.
    pub fn reads_the_time(&self) -> bool {
        matches!(
            self,
            Operation::CreateSchedule { .. }
                | Operation::UpdateSchedule { .. }
                | Operation::DeleteSchedule { .. }
                | Operation::OverrideBlock { .. }
                // It may delete schedules with it.
                | Operation::DeleteGroup { .. }
        )
    }

    /// Whether it is worked out at the time it is made, so the clock is read afresh before: an
    /// override names a block, and whether that block runs now decides what the override does.
    pub fn worked_out_now(&self) -> bool {
        matches!(self, Operation::OverrideBlock { .. })
    }

    /// `state` with this operation made, or why it can't be made. `None` when it changes nothing,
    /// such as a rename to the name a device has: then nothing is saved.
    pub fn apply(&self, state: &State, context: &Context) -> Result<Option<Made>, Refusal> {
        let mut after = state.clone();
        let summary = match self {
            Operation::UpdateDevice { id, spec: patch } => {
                let seen = known_device(state, context, id)?;
                let current = derive::device_spec(state, seen);
                let spec = patch.apply_to(&current, &state.group_ids())?;
                // A name given to a device still on its default spec is saved, even when it is the
                // name it shows, so that it stays when the device's hostname changes.
                let named = patch.name.is_some() && !state.devices.contains_key(id);
                if spec == current && !named {
                    return Ok(None);
                }
                let group = group_name(state, &spec.group);
                let summary = spec.summary_since(&current, &group);
                after.devices.insert(id.clone(), spec);
                summary
            }
            Operation::CreateGroup { spec: patch } => {
                let id = GroupId::own(state.next_own_group(context.last_own_group));
                let spec = patch.created(&id)?;
                name_free(state, &id, &spec.name)?;
                known_reach(state, &spec)?;
                let leases = context.ports.map(|ports| ports.leases.clone()).unwrap_or_default();
                if let Some(refusal) = group_addressing::clash(state, &id, &spec, &leases) {
                    return Err(refusal);
                }
                let summary = format!("Created access group \"{}\"", spec.name);
                after.groups.insert(id.clone(), spec);
                // Home may connect to every group until the owner says otherwise (#454).
                if let Some(home) = derive::group(state, &GroupId::home(), None) {
                    let home = after.groups.entry(home.id).or_insert(home.spec);
                    home.reaches.insert(id.clone());
                }
                // Its subnet and VLAN, unless it was given them, are picked as for any group, here, so
                // that they are in its revision.
                let picked = group_addressing::pick(&after, &leases, crate::random::below);
                if let Some(addressing) = picked.get(&id) {
                    let spec = after.groups.get_mut(&id).expect("just made");
                    spec.subnet = spec.subnet.or(Some(addressing.subnet));
                    spec.vlan = spec.vlan.or(Some(addressing.vlan));
                }
                summary
            }
            Operation::DeleteGroup { id, devices_to } => {
                let group = derive::group(state, id, None).ok_or_else(|| no_group(id))?;
                if !id.is_own() {
                    let message = format!("{} is built in: it can't be deleted.", group.spec.name);
                    return Err(Refusal::invalid("built_in", message));
                }
                let to = match derive::group(state, devices_to, None) {
                    Some(to) if to.id != *id => to,
                    Some(_) => {
                        let message =
                            format!("Its devices can't stay in {}: pick another group for them.", group.spec.name);
                        return Err(Refusal::invalid("same_group", message));
                    }
                    None => {
                        return Err(Refusal::invalid(
                            "no_such_group",
                            format!("There is no access group {devices_to}."),
                        ));
                    }
                };
                // A device in it only by its reserved address moves with the others.
                after = derive::placed_for_good(state, context.seen, |_, spec| spec.group == *id);
                after.groups.remove(id);
                for spec in after.groups.values_mut() {
                    spec.reaches.remove(id);
                }
                let mut moved = 0;
                for spec in after.devices.values_mut().filter(|spec| spec.group == *id) {
                    spec.group = devices_to.clone();
                    moved += 1;
                }
                // Its schedules lose it; one that covered no other group goes, with its overrides.
                let mut gone = Vec::new();
                after.schedules.retain(|_, schedule| {
                    schedule.groups.retain(|group| group != id);
                    let keep = !schedule.groups.is_empty();
                    if !keep {
                        gone.push(format!("schedule \"{}\"", schedule.name));
                    }
                    keep
                });
                after.overrides = derive::lasting_overrides(&after, context.now);
                let mut done = vec![format!("Deleted access group \"{}\"", group.spec.name)];
                if moved > 0 {
                    let devices = if moved == 1 { "its device".to_string() } else { format!("its {moved} devices") };
                    done.push(format!("moved {devices} to {}", to.spec.name));
                }
                // The addresses reserved in its subnet go with the subnet.
                let mut released = Vec::new();
                after.reserved_addresses.retain(|_, reserved| {
                    let keep = !group.spec.subnet.is_some_and(|subnet| subnet.contains(reserved.ip_address));
                    if !keep {
                        released.push(reserved.ip_address.to_string());
                    }
                    keep
                });
                if !released.is_empty() {
                    done.push(format!("removed the reserved {}", addresses(&released)));
                }
                if !gone.is_empty() {
                    done.push(format!("deleted {}, which covered only it", gone.join(" and ")));
                }
                listed(&done)
            }
            Operation::UpdateGroup { id, spec: patch } => {
                let current = derive::group(state, id, None).ok_or_else(|| no_group(id))?;
                let spec = patch.apply_to(id, &current.spec)?;
                if spec == current.spec {
                    return Ok(None);
                }
                if spec.name != current.spec.name {
                    name_free(state, id, &spec.name)?;
                }
                let leases = context.ports.map(|ports| ports.leases.clone()).unwrap_or_default();
                if let Some(refusal) = group_addressing::clash(state, id, &spec, &leases) {
                    return Err(refusal);
                }
                known_reach(state, &spec)?;
                let summary = spec.summary_since(&current.spec, |group| group_name(state, group));
                // Before Activate, Home's subnet is the LAN subnet, and takes it along (#203).
                if spec.subnet != current.spec.subnet && group_addressing::moves_the_lan(state, id) {
                    after.lan = spec.subnet;
                }
                // The addresses reserved in it go along, each with the same host part.
                if let (Some(from), Some(to)) =
                    (current.spec.subnet, spec.subnet.filter(|s| current.spec.subnet != Some(*s)))
                {
                    for reserved in after.reserved_addresses.values_mut().filter(|r| from.contains(r.ip_address)) {
                        reserved.ip_address = to
                            .same_host(reserved.ip_address, &from)
                            .ok_or_else(|| no_room_for_reserved(&to, reserved.ip_address))?;
                    }
                }
                after.groups.insert(id.clone(), spec);
                summary
            }
            Operation::ReserveAddress { id, spec: patch } => {
                let hardware_address = checked_hardware_address(id)?;
                let current = state.reserved_addresses.get(&hardware_address);
                let spec = patch.apply_to(current)?;
                if current == Some(&spec) {
                    return Ok(None);
                }
                let whose = may_reserve(state, context, &hardware_address, &spec)?;
                let summary = match current {
                    Some(current) if current.ip_address == spec.ip_address => {
                        format!("Named the device {} is reserved for {whose}", spec.ip_address)
                    }
                    Some(current) => {
                        format!(
                            "Changed the address reserved for {whose} from {} to {}",
                            current.ip_address, spec.ip_address
                        )
                    }
                    None => format!("Reserved {} for {whose}", spec.ip_address),
                };
                after.reserved_addresses.insert(hardware_address, spec);
                summary
            }
            Operation::ReleaseAddress { id } => {
                let hardware_address = checked_hardware_address(id).map_err(|_| no_reserved_address(id))?;
                let spec =
                    state.reserved_addresses.get(&hardware_address).ok_or_else(|| no_reserved_address(id))?.clone();
                let whose = whose_address(state, context, &hardware_address, &spec);
                // Its device stays where it is.
                after = derive::placed_for_good(state, context.seen, |device, _| {
                    device.hardware_addresses.contains(&hardware_address)
                });
                after.reserved_addresses.remove(&hardware_address);
                format!("Removed the address {} reserved for {whose}", spec.ip_address)
            }
            Operation::UpdateWan { id, spec: patch } => {
                find_wan(derive::wans(state, context.ports), id)?;
                let by_hand = patch.apply_to(state.wan_port, context.ports.map(|p| p.all.as_slice()))?;
                // Nothing to save when it is already the choice. The port the appliance picked by
                // itself is saved when it is chosen by hand, so it no longer moves.
                if by_hand == state.wan_port {
                    return Ok(None);
                }
                after.wan_port = by_hand;
                match find_wan(derive::wans(&after, context.ports), id)?.spec.port {
                    Some(port) => format!("Set the WAN to port {port}"),
                    None => "Set no WAN".into(),
                }
            }
            Operation::CreateSchedule { spec } => {
                let spec = spec.checked(&state.group_ids())?;
                let summary = format!("Created schedule \"{}\"", spec.name);
                after.schedules.insert(ScheduleId::next(state.schedules.keys()), spec);
                summary
            }
            Operation::UpdateSchedule { id, spec: patch } => {
                let current = state.schedules.get(id).ok_or_else(|| no_schedule(id))?;
                let spec = patch.apply_to(current, &state.group_ids())?;
                if spec == *current {
                    return Ok(None);
                }
                let summary = spec.summary_since(current, |group| group_name(state, group));
                after.schedules.insert(id.clone(), spec);
                // An override of a block the schedule no longer has is over.
                after.overrides = derive::lasting_overrides(&after, context.now);
                summary
            }
            Operation::DeleteSchedule { id } => {
                let spec = after.schedules.remove(id).ok_or_else(|| no_schedule(id))?;
                // Its overrides go with it, so a schedule made later under its id has none of them.
                after.overrides = derive::lasting_overrides(&after, context.now);
                format!("Deleted schedule \"{}\"", spec.name)
            }
            Operation::OverrideBlock { id, kind, block } => {
                if !state.schedules.contains_key(id) {
                    return Err(no_schedule(id));
                }
                let Some((overridden, summary)) = derive::with_override(state, id, *kind, *block, context.now)? else {
                    return Ok(None);
                };
                after = overridden;
                summary
            }
            Operation::ForgetDevice { id } => {
                let seen = known_device(state, context, id)?;
                let name = derive::device_spec(state, seen).name;
                // The addresses reserved for it, at any of its hardware addresses, go with it.
                let mut released = Vec::new();
                let machine = derive::known_device(state, context.seen, id);
                for address in machine.iter().flat_map(|machine| &machine.hardware_addresses) {
                    released.extend(after.reserved_addresses.remove(address).map(|r| r.ip_address.to_string()));
                }
                after.devices.remove(id);
                // This generation of it: heard again, it is the next, a new device under the same id.
                after.forgotten_devices.insert(id.clone(), seen.generation);
                // Before Activate it may be the device driving setup: then nobody does.
                if after.driving_setup.as_ref() == Some(id) {
                    after.driving_setup = None;
                }
                // The devices merged into it are the machine too (#287): each is forgotten with it, so
                // heard again, each is a new device of its own.
                for part in parts_of(state, id) {
                    after.merged_devices.remove(&part);
                    if let Some(seen) = context.seen.iter().find(|seen| seen.id == part) {
                        after.forgotten_devices.insert(part, seen.generation);
                    }
                }
                match released.is_empty() {
                    true => format!("Forgot device \"{name}\""),
                    false => format!("Forgot device \"{name}\" and removed its reserved {}", addresses(&released)),
                }
            }
            Operation::MergeDevices { id, with } => {
                if id == with {
                    return Err(Refusal::invalid("same_device", format!("Device {id} is one machine already.")));
                }
                let (one, other) = (known_device(state, context, id)?, known_device(state, context, with)?);
                // The one the appliance knew first keeps what was set for it, whichever sheet it came from.
                let kept = derive::knew_first(one, other);
                let merged = if kept.id == one.id { other } else { one };
                let (kept_name, merged_name) =
                    (derive::device_spec(state, kept).name, derive::device_spec(state, merged).name);
                after.devices.remove(&merged.id);
                // One step: what was merged into it is merged into the one it is merged into.
                for machine in after.merged_devices.values_mut().filter(|machine| **machine == merged.id) {
                    *machine = kept.id.clone();
                }
                after.merged_devices.insert(merged.id.clone(), kept.id.clone());
                if after.driving_setup.as_ref() == Some(&merged.id) {
                    after.driving_setup = Some(kept.id.clone());
                }
                format!("Merged device \"{merged_name}\" into device \"{kept_name}\"")
            }
            Operation::SplitDevice { id, hardware_address } => {
                let machine = known_device(state, context, id)?;
                let name = derive::device_spec(state, machine).name;
                let address = hardware_address.trim().to_ascii_lowercase();
                let holds =
                    |seen: &&SeenDevice| seen.hardware_addresses.iter().any(|a| a.eq_ignore_ascii_case(&address));
                let part = context.seen.iter().filter(|seen| !derive::forgot_device(state, seen)).find(holds);
                let part = match part {
                    Some(part) if state.merged_devices.get(&part.id) == Some(id) => part,
                    Some(part) if part.id == *id => {
                        return Err(Refusal::invalid(
                            "own_hardware_address",
                            format!(
                                "{address} is the hardware address the router first knew \"{name}\" by: it can't be split off."
                            ),
                        ));
                    }
                    _ => {
                        return Err(Refusal::invalid(
                            "no_such_hardware_address",
                            format!("\"{name}\" has no hardware address {address}."),
                        ));
                    }
                };
                after.merged_devices.remove(&part.id);
                // Nothing set for it: a device of its own, as one heard for the first time.
                after.devices.remove(&part.id);
                format!("Split {address} off device \"{name}\"")
            }
            Operation::UpdateInfrastructure { id, spec: patch } => {
                if let Some(refusal) = not_set_up_by_hand(id) {
                    return Err(refusal);
                }
                let seen = known_infrastructure(state, context, id)?;
                let current = derive::infrastructure_spec(state, seen);
                let spec = patch.apply_to(&current)?;
                // Un-adopted or taken up again (#364): only one the appliance keeps a password for.
                if patch.adopted.is_some() && !state.adopted.contains_key(&seen.hardware_address.to_ascii_lowercase()) {
                    return Err(not_adopted(&current));
                }
                if spec.poe_off != current.poe_off {
                    let empty = crate::adoption::Catalog::empty();
                    let catalog = context.catalog.unwrap_or(&empty);
                    if !derive::sets_poe(state, seen, catalog) {
                        return Err(poe_not_set(&current));
                    }
                    let reading = context.readings.and_then(|r| r.get(id));
                    let has_poe = |port: &u32| reading.is_some_and(|r| r.poe.contains_key(port));
                    if let Some(port) = spec.poe_off.difference(&current.poe_off).find(|port| !has_poe(port)) {
                        return Err(no_poe(&current, *port));
                    }
                }
                // A name given to one still on its default spec is saved, as a device's is, so that it
                // stays when it names itself otherwise.
                let named = patch.name.is_some() && !state.infrastructure.contains_key(id);
                if spec == current && !named {
                    return Ok(None);
                }
                // Trust goes outward, one hop at a time (#175): not behind one nobody trusted yet.
                if spec.trusted && !current.trusted {
                    let readings = context.readings.cloned().unwrap_or_default();
                    let empty = crate::adoption::Catalog::empty();
                    let catalog = context.catalog.unwrap_or(&empty);
                    let wiring =
                        derive::wiring(state, context.seen, context.infrastructure, context.ports, &readings, catalog);
                    if let Some(blocker) = derive::waits_behind(state, context.infrastructure, &wiring, id) {
                        return Err(behind_untrusted(&spec, &derive::infrastructure_spec(state, blocker)));
                    }
                }
                let summary = spec.summary_since(&current, &group_name(state, &GroupId::black_hole()));
                // Untrusted by the owner, one reached by cable stays so: heard again, or after a restart
                // (#208). One that waits for its first Trust (#487) isn't one the owner untrusted.
                let was_untrusted = state.infrastructure.get(id).is_some_and(|intent| intent.untrusted);
                let untrusted = !spec.trusted && !seen.over_wifi && (current.trusted || was_untrusted);
                after.infrastructure.insert(id.clone(), InfrastructureIntent { untrusted, ..spec.intent() });
                // The first access point trusted, out of the Black hole, gives the appliance Wi-Fi to
                // configure: it comes in with a suggestion, saved once, so every client shows the same.
                if after.wifi.is_none() && !derive::wifi_access_points(&after, context.infrastructure).is_empty() {
                    after.wifi = Some(WifiSpec::suggested());
                }
                summary
            }
            Operation::UpdateWifi { spec: patch } => {
                let current = state.wifi.as_ref().ok_or_else(no_wifi)?;
                let spec = patch.apply_to(current)?;
                if spec == *current {
                    return Ok(None);
                }
                let summary = spec.summary_since(current);
                after.wifi = Some(spec);
                summary
            }
            Operation::UpdateAnomaly { id, spec: patch } => {
                let readings = context.readings.cloned().unwrap_or_default();
                let empty = crate::adoption::Catalog::empty();
                let catalog = context.catalog.unwrap_or(&empty);
                let wiring =
                    derive::wiring(state, context.seen, context.infrastructure, context.ports, &readings, catalog);
                let plan = derive::plan(state, context.infrastructure, &wiring, catalog, &Default::default(), None);
                let anomaly = plan.anomalies.iter().find(|a| a.key.id() == *id).ok_or_else(|| no_anomaly(id))?;
                let what = anomaly_said(state, context, &anomaly.key);
                match patch.accepted {
                    Some(true) if anomaly.key.kind.keep().is_none() => {
                        return Err(Refusal::invalid(
                            "not_acceptable",
                            format!("The anomaly {id} is a fault, which can't be accepted: it clears once fixed."),
                        ));
                    }
                    Some(true) if !anomaly.accepted => {
                        after.accepted_anomalies.push(anomaly.key.clone());
                        format!("Accepted that {what}")
                    }
                    Some(false) if anomaly.accepted => {
                        after.accepted_anomalies.retain(|key| *key != anomaly.key);
                        format!("Took back accepting that {what}")
                    }
                    _ => return Ok(None),
                }
            }
            Operation::InstallPlugin { id } => {
                if state.plugins.contains_key(id) {
                    return Ok(None);
                }
                let known = context.plugins.ok_or_else(|| no_plugin(id.as_str()))?;
                known.may_install(state, id)?;
                after.plugins.insert(id.clone(), Plugin::default());
                format!("Installed plugin \"{}\"", plugin_name(state, context, id))
            }
            Operation::UpdatePlugin { id, spec: patch } => {
                let current = state.plugins.get(id).ok_or_else(|| not_installed(state, context, id))?;
                let known = derive_plugin(state, context, id).ok_or_else(|| no_plugin(id.as_str()))?;
                let declared = context.plugins.map(|known| derive::declared_of(known, id)).unwrap_or_default();
                let name = &known.status.name;
                let (plugin, changed) = crate::plugins::with_settings(state, current, name, &declared, patch)?;
                if plugin == *current {
                    return Ok(None);
                }
                after.plugins.insert(id.clone(), plugin);
                let labels: Vec<String> = changed.iter().map(|label| format!("\"{label}\"")).collect();
                format!("Changed {} of plugin \"{}\"", listed(&labels), name)
            }
            Operation::RemovePlugin { id } => {
                if after.plugins.remove(id).is_none() {
                    return Err(not_installed(state, context, id));
                }
                format!("Removed plugin \"{}\"", plugin_name(state, context, id))
            }
            Operation::UpdateFirmware { spec: patch } => {
                let spec = patch.apply_to(&state.firmware);
                if spec == state.firmware {
                    return Ok(None);
                }
                let summary = spec.summary_since(&state.firmware);
                after.firmware = spec;
                summary
            }
            Operation::UpdateTimeZone { spec: TimeZoneSpecPatch { name } } => {
                crate::state::check_time_zone(name)?;
                if state.time_zone.as_ref() == Some(name) {
                    return Ok(None);
                }
                after.time_zone = Some(name.clone());
                format!("Changed the time zone to {name}")
            }
        };
        // Whichever operation names an uploaded image, the store must keep it.
        crate::state::icons::check_kept(state, &after, context.icons)?;
        Ok(Some(Made { state: after, summary }))
    }
}

/// `state` with every one of `operations` made, in order, each on the state the one before it
/// left: all of them, or none, with the refusal of the first that can't be made, saying which one
/// it is. The summary says what each did, in order. `None` when together they change nothing.
pub fn apply_all(state: &State, operations: &[Operation], context: &Context) -> Result<Option<Made>, Refusal> {
    let mut after = state.clone();
    let mut summaries = Vec::new();
    for (n, operation) in operations.iter().enumerate() {
        let made =
            operation.apply(&after, context).map_err(|refusal| refusal.within(&format!("Operation {}", n + 1)))?;
        if let Some(Made { state, summary }) = made {
            after = state;
            summaries.push(summary);
        }
    }
    Ok((after != *state).then(|| Made { state: after, summary: summaries.join("; ") }))
}

/// Every device, access group, WAN, schedule, switch and access point, the Wi-Fi, and every link and
/// anomaly, that differs from `before` to `after`, as clients would see it then: what people set, and what the
/// appliance works out from it at `context.now`, with what it observes (`online`) as it is now. In the
/// order the API lists them: devices, access groups, WANs, schedules, reserved addresses, switches and access points, the
/// Wi-Fi, the links, the anomalies, the plugins, what the router updates to.
pub fn diff(before: &State, after: &State, context: &Context, online: &Online) -> Vec<Difference> {
    let Context { seen, ports, now, infrastructure, checks, readings, handed_over, catalog, .. } = *context;
    let empty = crate::adoption::Catalog::empty();
    let catalog = catalog.unwrap_or(&empty);
    let handed = handed_over.cloned().unwrap_or_default();
    let readings = readings.cloned().unwrap_or_default();
    let wired = |state| derive::wiring(state, seen, infrastructure, ports, &readings, catalog);
    let (wiring_before, wiring_after) = (wired(before), wired(after));
    // A device goes when it is forgotten, so each id in either is compared.
    let devices = come_and_go(
        derive::devices(before, seen, online, &wiring_before, &handed, now),
        derive::devices(after, seen, online, &wiring_after, &handed, now),
        |d| &d.id,
    );
    // A group comes and goes too: one the owner created, or deleted.
    let groups = come_and_go(derive::groups(before, now), derive::groups(after, now), |g| &g.id);
    let wans = changed(derive::wans(before, ports), derive::wans(after, ports), |w| &w.id);
    let mut diff: Vec<Difference> = devices
        .map(|(id, before, after)| Difference::Devices { id, before, after })
        .chain(groups.map(|(id, before, after)| Difference::Groups { id, before, after }))
        .chain(wans.map(|(before, after)| Difference::Wans { id: after.id.clone(), before, after }))
        .collect();
    // Schedules come and go, so each id in either state is compared.
    let mut schedules: Vec<&ScheduleId> = before.schedules.keys().chain(after.schedules.keys()).collect();
    schedules.sort_by_key(|id| id.order());
    schedules.dedup();
    diff.extend(schedules.into_iter().filter_map(|id| {
        let (before, after) = (derive::schedule(before, id, now), derive::schedule(after, id, now));
        (before != after).then(|| Difference::Schedules { id: id.clone(), before, after })
    }));
    let reserved =
        come_and_go(derive::reserved_addresses(before, seen), derive::reserved_addresses(after, seen), |reserved| {
            &reserved.id
        });
    diff.extend(reserved.map(|(id, before, after)| Difference::ReservedAddresses { id, before, after }));
    let checks = checks.cloned().unwrap_or_default();
    // An item goes when it is forgotten, and an inferred switch comes and goes with the wiring.
    let infrastructure = come_and_go(
        derive::infrastructure(before, infrastructure, &checks, online, &wiring_before, ports.is_some(), catalog),
        derive::infrastructure(after, infrastructure, &checks, online, &wiring_after, ports.is_some(), catalog),
        |item| &item.id,
    );
    diff.extend(infrastructure.map(|(id, before, after)| Difference::Infrastructure { id, before, after }));
    let wifi = (derive::wifi(before, context.infrastructure), derive::wifi(after, context.infrastructure));
    if wifi.0 != wifi.1 {
        diff.push(Difference::Wifi { before: wifi.0, after: wifi.1 });
    }
    // Links and anomalies come and go, so each id in either is compared.
    let links = come_and_go(derive::links(&wiring_before), derive::links(&wiring_after), |link| &link.id);
    diff.extend(links.map(|(id, before, after)| Difference::Links { id, before, after }));
    let anomalies = |state, wiring| {
        derive::anomalies(&derive::plan(state, context.infrastructure, wiring, catalog, &Default::default(), None))
    };
    let anomalies =
        come_and_go(anomalies(before, &wiring_before), anomalies(after, &wiring_after), |anomaly| &anomaly.id);
    diff.extend(anomalies.map(|(id, before, after)| Difference::Anomalies { id, before, after }));
    // A plugin comes and goes, but for one on offer, which is listed either way.
    if let Some(known) = context.plugins {
        let plugins = |state| derive::plugins(state, &known.kept, &known.live);
        let plugins = come_and_go(plugins(before), plugins(after), |plugin| &plugin.id);
        diff.extend(plugins.map(|(id, before, after)| Difference::Plugins { id, before, after }));
    }
    if before.firmware != after.firmware {
        diff.push(Difference::Firmware { before: before.firmware.clone(), after: after.firmware.clone() });
    }
    if before.time_zone != after.time_zone {
        diff.push(Difference::TimeZone { before: before.time_zone_spec(), after: after.time_zone_spec() });
    }
    diff
}

/// Each item, by its id (`id`), in `before` or `after` or both, that differs from one to the other: as
/// it was (`None` where it came with the change) and as it is (`None` where it went), in the order
/// they are listed.
fn come_and_go<T: Clone + PartialEq, K: Clone + PartialEq>(
    before: Vec<T>,
    after: Vec<T>,
    id: impl Fn(&T) -> &K,
) -> impl Iterator<Item = (K, Option<T>, Option<T>)> {
    let mut ids: Vec<K> = Vec::new();
    for item in before.iter().chain(&after) {
        if !ids.contains(id(item)) {
            ids.push(id(item).clone());
        }
    }
    ids.into_iter().filter_map(move |key| {
        let find = |items: &[T]| items.iter().find(|item| *id(item) == key).cloned();
        let (was, now) = (find(&before), find(&after));
        (was != now).then_some((key, was, now))
    })
}

/// Each item of `after` that differs from the item with its id (`id`) in `before`, with that one.
/// Items are paired by id, never by their place in the lists, so an item that came or went with the
/// change (which has nothing to compare with) shifts no other.
fn changed<T: PartialEq, K: PartialEq>(
    mut before: Vec<T>,
    after: Vec<T>,
    id: impl Fn(&T) -> &K,
) -> impl Iterator<Item = (T, T)> {
    after.into_iter().filter_map(move |after| {
        let was = before.swap_remove(before.iter().position(|item| id(item) == id(&after))?);
        (was != after).then_some((was, after))
    })
}

/// Refused, with 409 `changed_since_preview`, when anything `operations` touch is not as people set
/// it at `base` (the revision they were previewed against, whose state is `previewed`) any more in
/// `current`. What an operation touches is what it names: a device, an access group, the WAN, or a
/// schedule with its overrides; a schedule it creates touches the ids the schedules take, so that two
/// clients who each previewed a new schedule can't both have it made under the id they were shown, and
/// the same for a new access group.
/// Anything else may have changed meanwhile: then the changeset is applied, on what is there now.
pub fn check_unchanged(
    operations: &[Operation],
    base: RevisionId,
    previewed: &State,
    current: &State,
) -> Result<(), Refusal> {
    let mut changed: Vec<Touched> = Vec::new();
    for item in operations.iter().flat_map(Operation::touches) {
        if !item.same_in(previewed, current) && !changed.contains(&item) {
            changed.push(item);
        }
    }
    let Some((first, rest)) = changed.split_first() else { return Ok(()) };
    let mut names = first.name();
    // The first name begins the sentence: "Device 1 changed …".
    names[..1].make_ascii_uppercase();
    for (n, item) in rest.iter().enumerate() {
        names += if n + 1 == rest.len() { " and " } else { ", " };
        names += &item.name();
    }
    let message =
        format!("{names} changed since this changeset was previewed at revision {}: preview it again.", base.0);
    Err(Refusal::conflict("changed_since_preview", message))
}

/// What an operation touches, as people set it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Touched {
    Device(DeviceId),
    Group(GroupId),
    /// The ids the access groups owners create take: a new one gets the next one.
    GroupIds,
    /// The address reserved for a hardware address.
    ReservedAddress(String),
    Wan,
    Schedule(ScheduleId),
    /// The ids the schedules take: a new schedule gets the next one.
    ScheduleIds,
    Infrastructure(InfrastructureId),
    Wifi,
    /// The anomalies the owner accepted.
    Anomalies,
    Plugin(PluginId),
    /// Which releases the router follows, and whether and when it updates itself.
    Firmware,
    TimeZone,
}

impl Operation {
    fn touches(&self) -> Vec<Touched> {
        let touched = match self {
            Operation::UpdateDevice { id, .. } | Operation::ForgetDevice { id } | Operation::SplitDevice { id, .. } => {
                Touched::Device(id.clone())
            }
            Operation::MergeDevices { id, with } => {
                return vec![Touched::Device(id.clone()), Touched::Device(with.clone())];
            }
            Operation::UpdateGroup { id, .. } | Operation::DeleteGroup { id, .. } => Touched::Group(id.clone()),
            Operation::CreateGroup { .. } => Touched::GroupIds,
            Operation::ReserveAddress { id, .. } | Operation::ReleaseAddress { id } => {
                Touched::ReservedAddress(checked_hardware_address(id).unwrap_or_else(|_| id.clone()))
            }
            Operation::UpdateWan { .. } => Touched::Wan,
            Operation::CreateSchedule { .. } => Touched::ScheduleIds,
            Operation::UpdateSchedule { id, .. }
            | Operation::DeleteSchedule { id }
            | Operation::OverrideBlock { id, .. } => Touched::Schedule(id.clone()),
            Operation::UpdateInfrastructure { id, .. } => Touched::Infrastructure(id.clone()),
            Operation::UpdateWifi { .. } => Touched::Wifi,
            Operation::UpdateAnomaly { .. } => Touched::Anomalies,
            Operation::InstallPlugin { id } | Operation::UpdatePlugin { id, .. } | Operation::RemovePlugin { id } => {
                Touched::Plugin(id.clone())
            }
            Operation::UpdateFirmware { .. } => Touched::Firmware,
            Operation::UpdateTimeZone { .. } => Touched::TimeZone,
        };
        vec![touched]
    }
}

impl Touched {
    /// Whether people set this item the same in `a` as in `b`.
    fn same_in(&self, a: &State, b: &State) -> bool {
        let overrides = |state: &State, id: &ScheduleId| -> Vec<Override> {
            state.overrides.iter().filter(|o| o.schedule == *id).cloned().collect()
        };
        match self {
            Touched::Device(id) => {
                a.devices.get(id) == b.devices.get(id)
                    && a.forgotten_devices.get(id) == b.forgotten_devices.get(id)
                    && a.merged_devices.get(id) == b.merged_devices.get(id)
                    && parts_of(a, id) == parts_of(b, id)
            }
            Touched::Group(id) => a.groups.get(id) == b.groups.get(id),
            Touched::GroupIds => a.next_own_group(0) == b.next_own_group(0),
            Touched::ReservedAddress(id) => a.reserved_addresses.get(id) == b.reserved_addresses.get(id),
            Touched::Wan => a.wan_port == b.wan_port,
            Touched::Schedule(id) => a.schedules.get(id) == b.schedules.get(id) && overrides(a, id) == overrides(b, id),
            Touched::ScheduleIds => ScheduleId::next(a.schedules.keys()) == ScheduleId::next(b.schedules.keys()),
            Touched::Infrastructure(id) => {
                a.infrastructure.get(id) == b.infrastructure.get(id)
                    && a.forgotten_infrastructure.get(id) == b.forgotten_infrastructure.get(id)
            }
            Touched::Wifi => a.wifi == b.wifi,
            Touched::Anomalies => a.accepted_anomalies == b.accepted_anomalies,
            Touched::Plugin(id) => a.plugins.get(id) == b.plugins.get(id),
            Touched::Firmware => a.firmware == b.firmware,
            Touched::TimeZone => a.time_zone == b.time_zone,
        }
    }

    /// The item, as a refusal names it.
    fn name(&self) -> String {
        match self {
            Touched::Device(id) => format!("device {id}"),
            Touched::Group(id) => format!("access group {id}"),
            Touched::GroupIds => "the access groups".into(),
            Touched::ReservedAddress(id) => format!("the address reserved for {id}"),
            Touched::Wan => "the WAN".into(),
            Touched::Schedule(id) => format!("schedule {id}"),
            Touched::ScheduleIds => "the schedules".into(),
            Touched::Infrastructure(id) => format!("switch or access point {id}"),
            Touched::Wifi => "the Wi-Fi".into(),
            Touched::Anomalies => "the anomalies".into(),
            Touched::Plugin(id) => format!("plugin {id}"),
            Touched::Firmware => "the router's updates".into(),
            Touched::TimeZone => "the time zone".into(),
        }
    }
}

/// These addresses, as a summary names them after "the reserved": `address 192.168.42.20`.
fn addresses(addresses: &[String]) -> String {
    format!("{} {}", if addresses.len() == 1 { "address" } else { "addresses" }, listed(addresses))
}

/// Whose `spec`, reserved for `hardware_address`, is, as a summary names it: the device's name, or for
/// one the appliance has never seen the name given with it, or else the hardware address.
fn whose_address(
    state: &State,
    context: &Context,
    hardware_address: &str,
    spec: &crate::state::ReservedAddressSpec,
) -> String {
    let known = derive::known_devices(state, context.seen);
    let device = known.iter().find(|seen| seen.hardware_addresses.iter().any(|a| a == hardware_address));
    let name = device.map(|device| derive::device_spec(state, device).name).or_else(|| spec.name.clone());
    name.map_or_else(|| hardware_address.to_string(), |name| format!("\"{name}\""))
}

/// Whether `spec` may be reserved for `hardware_address`, and whose it is ([`whose_address`]): from
/// Activate on, for a device, which is no switch or access point, an address that an access group's
/// subnet hands out, the one the device is in, which nobody else has reserved.
fn may_reserve(
    state: &State,
    context: &Context,
    hardware_address: &str,
    spec: &crate::state::ReservedAddressSpec,
) -> Result<String, Refusal> {
    if !state.activated {
        return Err(Refusal::conflict("not_activated", "Finish setting up the router first."));
    }
    let items = derive::known_infrastructure(state, context.infrastructure);
    if let Some(item) = items.iter().find(|item| item.hardware_address == hardware_address) {
        let name = derive::infrastructure_spec(state, item).name;
        let message = format!("\"{name}\" is a switch or an access point: only a device can have a reserved address.");
        return Err(Refusal::invalid("not_a_device", message));
    }
    let address = spec.ip_address;
    let Some(group) = derive::group_at(state, address) else {
        let message = format!("{address} is in no access group's subnet.");
        return Err(Refusal::invalid("no_such_subnet", message));
    };
    let name = group_name(state, &group);
    if let Some(subnet) = derive::group_subnet(state, &group).filter(|subnet| !subnet.hands_out(address)) {
        let message = match subnet.address() == address {
            true => format!("{address} is the router's own address in {name}."),
            false => format!("{address} can't be a device's address in {subnet}."),
        };
        return Err(Refusal::invalid("address_not_free", message));
    }
    let taken = state.reserved_addresses.iter().find(|(id, r)| r.ip_address == address && *id != hardware_address);
    if let Some((id, reserved)) = taken {
        let whose = whose_address(state, context, id, reserved);
        return Err(Refusal::invalid("address_reserved", format!("{address} is reserved for {whose} already.")));
    }
    let whose = whose_address(state, context, hardware_address, spec);
    let known = derive::known_devices(state, context.seen);
    if let Some(device) = known.iter().find(|seen| seen.hardware_addresses.iter().any(|a| a == hardware_address)) {
        let is_in = derive::device_spec(state, device).group;
        if is_in != group {
            let is_in = group_name(state, &is_in);
            let message = format!("{address} is an address in {name}, and {whose} is in {is_in}.");
            return Err(Refusal::invalid("other_group", message));
        }
    }
    Ok(whose)
}

fn no_room_for_reserved(subnet: &crate::state::LanSubnet, address: std::net::Ipv4Addr) -> Refusal {
    let message = format!("{subnet} has no room for the reserved address {address}: remove or change that one first.");
    Refusal::invalid("no_room_for_reserved", message)
}

pub(crate) fn no_reserved_address(id: &str) -> Refusal {
    Refusal::not_found("no_such_reserved_address", format!("No address is reserved for {id}."))
}

/// `parts` as one sentence: `a`, `a and b`, `a, b and c`.
fn listed(parts: &[String]) -> String {
    match parts.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why `spec` can't name the groups it may connect to: each must be a group of `state`'s, and not the
/// Black hole, which nobody reaches.
fn known_reach(state: &State, spec: &GroupSpec) -> Result<(), Refusal> {
    if spec.reaches.contains(&GroupId::black_hole()) {
        let name = group_name(state, &GroupId::black_hole());
        return Err(Refusal::invalid("black_hole", format!("Nothing reaches {name}: no group can connect to it.")));
    }
    let groups = state.group_ids();
    match spec.reaches.iter().find(|group| !groups.contains(group)) {
        Some(group) => Err(Refusal::invalid("no_such_group", format!("There is no access group {group}."))),
        None => Ok(()),
    }
}

/// Refused, with 422 `name_taken`, when another access group than `id` is called `name` already,
/// whatever the case of its letters: every group's name is its own.
fn name_free(state: &State, id: &GroupId, name: &str) -> Result<(), Refusal> {
    let taken = derive::groups(state, None)
        .into_iter()
        .any(|g| g.id != *id && g.spec.name.to_lowercase() == name.to_lowercase());
    match taken {
        true => Err(Refusal::invalid("name_taken", format!("There is an access group called \"{name}\" already."))),
        false => Ok(()),
    }
}

/// An access group's name, by its id, as a summary names it: the id when there is no such group.
pub(crate) fn group_name(state: &State, id: &GroupId) -> String {
    derive::group(state, id, None).map_or_else(|| id.to_string(), |group| group.spec.name)
}

pub(crate) fn find_wan(wans: Vec<Wan>, id: &WanId) -> Result<Wan, Refusal> {
    wans.into_iter()
        .find(|w| w.id == *id)
        .ok_or_else(|| Refusal::not_found("no_such_wan", format!("There is no WAN {}.", id.0)))
}

/// Device `id` as the appliance has seen it, unless someone forgot it in `state`.
/// Device `id` as it was seen, unless someone forgot it in `state`, or merged it into another
/// (#287): then it is part of that one, and nothing is done to it by its own id.
fn known_device<'a>(state: &State, context: &Context<'a>, id: &DeviceId) -> Result<&'a SeenDevice, Refusal> {
    let seen = context.seen.iter().find(|seen| seen.id == *id && !derive::forgot_device(state, seen));
    seen.filter(|_| !state.merged_devices.contains_key(id)).ok_or_else(|| no_device(id))
}

/// The devices merged into device `id` in `state` (#287), in the order of their ids.
fn parts_of(state: &State, id: &DeviceId) -> Vec<DeviceId> {
    state.merged_devices.iter().filter(|(_, machine)| *machine == id).map(|(part, _)| part.clone()).collect()
}

/// Switch or access point `id` as it was found, unless someone forgot it in `state`.
fn known_infrastructure<'a>(
    state: &State,
    context: &Context<'a>,
    id: &InfrastructureId,
) -> Result<&'a SeenInfrastructure, Refusal> {
    let seen = context.infrastructure.iter().find(|seen| seen.id == *id && !derive::forgot_infrastructure(state, seen));
    seen.ok_or_else(|| no_infrastructure(id))
}

pub(crate) fn no_device(id: &DeviceId) -> Refusal {
    Refusal::not_found("no_such_device", format!("There is no device {id}."))
}

pub(crate) fn no_group(id: &GroupId) -> Refusal {
    Refusal::not_found("no_such_group", format!("There is no access group {id}."))
}

pub(crate) fn no_schedule(id: &ScheduleId) -> Refusal {
    Refusal::not_found("no_such_schedule", format!("There is no schedule {id}."))
}

/// Refused, with 422 `not_set_up_by_hand`, for the appliance and an inferred switch, which the
/// appliance works out by itself: only a switch or an access point found is set up by hand,
/// so only one can be changed, checked or forgotten.
pub(crate) fn not_set_up_by_hand(id: &InfrastructureId) -> Option<Refusal> {
    (id.0 == crate::wiring::APPLIANCE || id.0.starts_with("inferred-")).then(|| {
        Refusal::invalid(
            "not_set_up_by_hand",
            "Only a switch or an access point set up by hand can be changed, checked or forgotten.",
        )
    })
}

pub(crate) fn no_infrastructure(id: &InfrastructureId) -> Refusal {
    Refusal::not_found("no_such_infrastructure", format!("There is no item of infrastructure {id}."))
}

/// Why a switch or an access point nobody trusted isn't checked: it is trusted first (it is the
/// household's), then set up by hand, and then the check confirms that setup.
pub(crate) fn not_trusted(spec: &crate::state::InfrastructureSpec) -> Refusal {
    Refusal::invalid(
        "not_trusted",
        format!("\"{}\" isn't trusted yet: trust it first, then check its settings.", spec.name),
    )
}

/// Trusting `spec`'s item, which is behind `blocker`, nobody trusted yet: trust goes outward from the
/// box, one hop at a time (#175).
pub(crate) fn behind_untrusted(
    spec: &crate::state::InfrastructureSpec,
    blocker: &crate::state::InfrastructureSpec,
) -> Refusal {
    Refusal::invalid(
        "behind_untrusted",
        format!(
            "\"{}\" is behind \"{}\", which isn't trusted yet: trust \"{}\" first.",
            spec.name, blocker.name, blocker.name
        ),
    )
}

/// Refused, with 422 `poe_not_set`, for a switch whose PoE the router doesn't set (#237): one not
/// adopted, or whose driver doesn't set PoE.
fn poe_not_set(spec: &crate::state::InfrastructureSpec) -> Refusal {
    Refusal::invalid("poe_not_set", format!("The router doesn't set PoE on \"{}\".", spec.name))
}

/// Refused, with 422 `not_adopted`, for one the appliance never adopted, un-adopted or taken up again
/// (#364).
fn not_adopted(spec: &crate::state::InfrastructureSpec) -> Refusal {
    Refusal::invalid("not_adopted", format!("The router hasn't adopted \"{}\".", spec.name))
}

/// Refused, with 422 `no_poe`, for PoE turned off on a port its switch tells no PoE of (#237).
fn no_poe(spec: &crate::state::InfrastructureSpec, port: u32) -> Refusal {
    Refusal::invalid("no_poe", format!("Port {port} of \"{}\" has no PoE.", spec.name))
}

pub(crate) fn no_link(id: &str) -> Refusal {
    Refusal::not_found("no_such_link", format!("There is no link {id}."))
}

pub(crate) fn no_anomaly(id: &str) -> Refusal {
    Refusal::not_found("no_such_anomaly", format!("There is no anomaly {id}."))
}

/// What an anomaly says, as a summary names it after "Accepted that": `several devices share port 3
/// of switch "hall-switch"`.
fn anomaly_said(state: &State, context: &Context, key: &AnomalyKey) -> String {
    let on = end_name(state, context, &key.on);
    match key.kind {
        AnomalyKind::NoGroupVlan => format!("{on} doesn't put devices on their group's VLAN"),
        AnomalyKind::SharedPort => format!("several devices share {on}"),
        AnomalyKind::SlowCable => format!("the cable on {on} runs slower than both its ends can"),
        AnomalyKind::VlanSettings => format!("{on} isn't set up as the steps say"),
        AnomalyKind::BlackHoleLink => format!("{on} still carries what is in the Black hole"),
        AnomalyKind::DroppedVlan => format!("{on} sends tagged what the router drops"),
        AnomalyKind::ManagementVlan => format!("the management of {on} isn't on the Infrastructure VLAN"),
        AnomalyKind::WifiRefused => format!("{on} refused its Wi-Fi"),
    }
}

/// A port, or an item, as a summary names it: `port 3 of the router`, `access point "attic-ap"`.
fn end_name(state: &State, context: &Context, end: &ItemPort) -> String {
    let item = match context.infrastructure.iter().find(|seen| seen.id == end.item) {
        _ if end.item == crate::wiring::appliance() => "the router".to_string(),
        Some(seen) => {
            let spec = derive::infrastructure_spec(state, seen);
            format!("{} \"{}\"", spec.kind.word(), spec.name)
        }
        None if end.item.0.starts_with("inferred-") => "an inferred switch".into(),
        None => format!("item {}", end.item),
    };
    match end.port {
        Some(port) => format!("port {port} of {item}"),
        None => item,
    }
}

/// Plugin `id` as clients see it in `state`; `None` when it is neither installed nor on offer.
fn derive_plugin(state: &State, context: &Context, id: &PluginId) -> Option<crate::resources::Plugin> {
    let known = context.plugins?;
    derive::plugin(state, &known.kept, &known.live, id)
}

/// A plugin's name, as a summary names it: its id while the router knows no other.
fn plugin_name(state: &State, context: &Context, id: &PluginId) -> String {
    derive_plugin(state, context, id).map_or_else(|| id.to_string(), |plugin| plugin.status.name)
}

/// Refused, for a plugin that isn't installed: with 409 `not_installed` when it is on offer, and with 404
/// when there is none such.
fn not_installed(state: &State, context: &Context, id: &PluginId) -> Refusal {
    match derive_plugin(state, context, id) {
        Some(plugin) => Refusal::conflict("not_installed", format!("\"{}\" isn't installed.", plugin.status.name)),
        None => no_plugin(id.as_str()),
    }
}

pub(crate) fn no_wifi() -> Refusal {
    Refusal::not_found("no_wifi", "There is no Wi-Fi to set up yet: it comes once an access point is trusted.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_are_compared_by_id_so_one_that_came_or_went_shifts_no_other() {
        let before = vec![("home", 1), ("visitors", 1), ("garage", 1)];
        // The first one went, and the last one changed.
        let after = vec![("visitors", 1), ("garage", 2), ("attic", 1)];

        let pairs: Vec<_> = changed(before, after, |(id, _)| id).collect();

        assert_eq!(pairs, [(("garage", 1), ("garage", 2))]);
    }

    fn seen(id: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![format!("02:00:00:00:00:0{id}")],
            ip_address: None,
            hostname: Some("tablet".into()),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    #[test]
    fn forgetting_a_device_drops_what_was_set_for_it_and_nothing_more_can_be_done_to_it() {
        let seen = [seen("1")];
        let context = Context { seen: &seen, ..Default::default() };
        let id = DeviceId("1".into());
        let mut state = State::default();
        let named = DeviceSpecPatch { name: Some("Kitchen tablet".into()), ..Default::default() };
        state = Operation::UpdateDevice { id: id.clone(), spec: named.clone() }
            .apply(&state, &context)
            .unwrap()
            .unwrap()
            .state;

        let Made { state: forgotten, summary } =
            Operation::ForgetDevice { id: id.clone() }.apply(&state, &context).unwrap().unwrap();

        assert_eq!(summary, "Forgot device \"Kitchen tablet\"");
        assert_eq!(forgotten.devices.get(&id), None);
        assert_eq!(forgotten.forgotten_devices, [(id.clone(), 0)].into());
        for later in
            [Operation::ForgetDevice { id: id.clone() }, Operation::UpdateDevice { id: id.clone(), spec: named }]
        {
            assert_eq!(later.apply(&forgotten, &context).unwrap_err().code(), "no_such_device");
        }
    }

    #[test]
    fn a_device_forgotten_since_a_preview_that_names_it_has_changed_since_the_preview() {
        let id = DeviceId("1".into());
        let mut current = State::default();
        current.forgotten_devices.insert(id.clone(), 0);
        let operations = [Operation::UpdateDevice { id, spec: DeviceSpecPatch::default() }];

        let refusal = check_unchanged(&operations, RevisionId(3), &State::default(), &current).unwrap_err();

        assert_eq!(refusal.code(), "changed_since_preview");
    }
}
