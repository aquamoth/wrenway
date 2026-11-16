//! Changesets: every change people make to the state, as operations, each defined once here, and
//! several of them made together. Pure logic, no I/O, like the rules.
//!
//! Every write the API takes that becomes a revision is an [`Operation`]: a change to a device, an
//! access group or the WAN, and a schedule created, changed or deleted, or an override of one of its
//! blocks. A single write (such as `PATCH /devices/{id}`) is a changeset with one operation, and it is
//! worked out by the same [`Operation::apply`]; a changeset (`POST /changesets`) makes several in
//! order, all or none ([`apply_all`]), and they are saved as one revision. So there is one definition
//! of what each operation does, whichever way it arrives.

use jiff::Zoned;
use serde::{Deserialize, Serialize};

use crate::{
    derive,
    observations::{Online, Ports, SeenDevice},
    refusal::Refusal,
    resources::{Difference, RevisionId, Wan, WanId},
    state::{
        DeviceId, DeviceSpecPatch, GroupId, GroupSpecPatch, Override, OverrideKind, ScheduleId, ScheduleSpec,
        ScheduleSpecPatch, State, WanSpecPatch,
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
    /// Change an access group, as `PATCH /groups/{id}` does.
    UpdateGroup {
        #[schema(value_type = String, example = "home")]
        id: GroupId,
        spec: GroupSpecPatch,
    },
    /// Change a WAN, as `PATCH /wans/{id}` does.
    UpdateWan {
        #[schema(value_type = String, example = "1")]
        id: WanId,
        spec: WanSpecPatch,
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
}

/// What an operation reads besides the state: what the appliance observes, and the time.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// Every device the HAL has reported: a device that nobody changed has its default spec.
    pub seen: &'a [SeenDevice],
    /// The box's ports and what each sees upstream; `None` while no HAL is connected.
    pub ports: Option<&'a Ports>,
    /// The HAL's clock, in the appliance's time zone; `None` while nobody can tell the time.
    pub now: Option<&'a Zoned>,
}

/// A change worked out: the whole state with it made, and what it did, as a revision's summary
/// says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub state: State,
    pub summary: String,
}

impl Operation {
    /// `state` with this operation made, or why it can't be made. `None` when it changes nothing,
    /// such as a rename to the name a device has: then nothing is saved.
    pub fn apply(&self, state: &State, context: &Context) -> Result<Option<Made>, Refusal> {
        let mut after = state.clone();
        let summary = match self {
            Operation::UpdateDevice { id, spec: patch } => {
                let seen = context.seen.iter().find(|seen| seen.id == *id).ok_or_else(|| no_device(id))?;
                let current = derive::device_spec(state, seen);
                let spec = patch.apply_to(&current, &GroupId::built_in())?;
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
            Operation::UpdateGroup { id, spec: patch } => {
                let current = derive::group(state, id, None).ok_or_else(|| no_group(id))?;
                let spec = patch.apply_to(id, &current.spec)?;
                if spec == current.spec {
                    return Ok(None);
                }
                let summary = spec.summary_since(&current.spec);
                after.groups.insert(id.clone(), spec);
                summary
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
                let spec = spec.checked(&GroupId::built_in())?;
                let summary = format!("Created schedule \"{}\"", spec.name);
                after.schedules.insert(ScheduleId::next(state.schedules.keys()), spec);
                summary
            }
            Operation::UpdateSchedule { id, spec: patch } => {
                let current = state.schedules.get(id).ok_or_else(|| no_schedule(id))?;
                let spec = patch.apply_to(current, &GroupId::built_in())?;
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
        };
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

/// Every device, access group, WAN and schedule that differs from `before` to `after`, as clients
/// would see it then: what people set, and what the appliance works out from it at `context.now`,
/// with what it observes (`online`) as it is now. In the order the API lists them: devices, access
/// groups, WANs, schedules.
pub fn diff(before: &State, after: &State, context: &Context, online: &Online) -> Vec<Difference> {
    let Context { seen, ports, now } = *context;
    let mut diff: Vec<Difference> = derive::devices(before, seen, online)
        .into_iter()
        .zip(derive::devices(after, seen, online))
        .filter(|(before, after)| before != after)
        .map(|(before, after)| Difference::Devices { id: after.id.clone(), before, after })
        .collect();
    diff.extend(
        derive::groups(before, now)
            .into_iter()
            .zip(derive::groups(after, now))
            .filter(|(before, after)| before != after)
            .map(|(before, after)| Difference::Groups { id: after.id.clone(), before, after }),
    );
    diff.extend(
        derive::wans(before, ports)
            .into_iter()
            .zip(derive::wans(after, ports))
            .filter(|(before, after)| before != after)
            .map(|(before, after)| Difference::Wans { id: after.id.clone(), before, after }),
    );
    let mut schedules: Vec<&ScheduleId> = before.schedules.keys().chain(after.schedules.keys()).collect();
    schedules.sort_by_key(|id| id.order());
    schedules.dedup();
    diff.extend(schedules.into_iter().filter_map(|id| {
        let (before, after) = (derive::schedule(before, id, now), derive::schedule(after, id, now));
        (before != after).then(|| Difference::Schedules { id: id.clone(), before, after })
    }));
    diff
}

/// Refused, with 409 `changed_since_preview`, when anything `operations` touch is not as people set
/// it at `base` (the revision they were previewed against, whose state is `previewed`) any more in
/// `current`. What an operation touches is what it names: a device, an access group, the WAN, or a
/// schedule with its overrides; a schedule it creates touches the ids the schedules take, so that two
/// clients who each previewed a new schedule can't both have it made under the id they were shown.
/// Anything else may have changed meanwhile: then the changeset is applied, on what is there now.
pub fn check_unchanged(
    operations: &[Operation],
    base: RevisionId,
    previewed: &State,
    current: &State,
) -> Result<(), Refusal> {
    let mut changed: Vec<Item> = Vec::new();
    for item in operations.iter().map(Operation::touches) {
        if !item.same_in(previewed, current) && !changed.contains(&item) {
            changed.push(item);
        }
    }
    let Some((first, rest)) = changed.split_first() else { return Ok(()) };
    let mut names = first.name();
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
enum Item {
    Device(DeviceId),
    Group(GroupId),
    Wan,
    Schedule(ScheduleId),
    /// The ids the schedules take: a new schedule gets the next one.
    ScheduleIds,
}

impl Operation {
    fn touches(&self) -> Item {
        match self {
            Operation::UpdateDevice { id, .. } => Item::Device(id.clone()),
            Operation::UpdateGroup { id, .. } => Item::Group(id.clone()),
            Operation::UpdateWan { .. } => Item::Wan,
            Operation::CreateSchedule { .. } => Item::ScheduleIds,
            Operation::UpdateSchedule { id, .. }
            | Operation::DeleteSchedule { id }
            | Operation::OverrideBlock { id, .. } => Item::Schedule(id.clone()),
        }
    }
}

impl Item {
    /// Whether people set this item the same in `a` as in `b`.
    fn same_in(&self, a: &State, b: &State) -> bool {
        let overrides = |state: &State, id: &ScheduleId| -> Vec<Override> {
            state.overrides.iter().filter(|o| o.schedule == *id).cloned().collect()
        };
        match self {
            Item::Device(id) => a.devices.get(id) == b.devices.get(id),
            Item::Group(id) => a.groups.get(id) == b.groups.get(id),
            Item::Wan => a.wan_port == b.wan_port,
            Item::Schedule(id) => a.schedules.get(id) == b.schedules.get(id) && overrides(a, id) == overrides(b, id),
            Item::ScheduleIds => ScheduleId::next(a.schedules.keys()) == ScheduleId::next(b.schedules.keys()),
        }
    }

    /// The item, as a refusal names it.
    fn name(&self) -> String {
        match self {
            Item::Device(id) => format!("device {id}"),
            Item::Group(id) => format!("access group {id}"),
            Item::Wan => "the WAN".into(),
            Item::Schedule(id) => format!("schedule {id}"),
            Item::ScheduleIds => "the schedules".into(),
        }
    }
}

/// An access group's name, by its id, as a summary names it: the id when there is no such group.
fn group_name(state: &State, id: &GroupId) -> String {
    derive::group(state, id, None).map_or_else(|| id.to_string(), |group| group.spec.name)
}

pub(crate) fn find_wan(wans: Vec<Wan>, id: &WanId) -> Result<Wan, Refusal> {
    wans.into_iter()
        .find(|w| w.id == *id)
        .ok_or_else(|| Refusal::not_found("no_such_wan", format!("There is no WAN {}.", id.0)))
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
