//! Changesets: every change people make to the state, as operations, each defined once here, and
//! several of them made together. Pure logic, no I/O, like the rules, but for one draw of the OS's
//! random generator: the Wi-Fi that the first trusted access point brings in is a fresh suggestion
//! ([`WifiSpec::suggested`]), so a preview shows one suggestion and applying saves another.
//!
//! The writes people make every day are each an [`Operation`]: a change to a device, an access group
//! or the WAN, a schedule created, changed or deleted, an override of one of its blocks, and a
//! change to a switch, an access point or the Wi-Fi. A single write (such as `PATCH /devices/{id}`) is a changeset with one operation, and it is worked
//! out by the same [`Operation::apply`]; a changeset (`POST /changesets`) makes several in order, all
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
    resources::{AnomalySpecPatch, Difference, LinkSpecPatch, NewLinkSpec, RevisionId, Wan, WanId},
    state::{
        AnomalyKey, AnomalyKind, DeviceId, DeviceSpecPatch, Ends, GroupId, GroupSpecPatch, InfrastructureId,
        InfrastructureSpecPatch, ItemPort, Override, OverrideKind, ScheduleId, ScheduleSpec, ScheduleSpecPatch, State,
        WanSpecPatch, WifiSpec, WifiSpecPatch, links_clash,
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
    /// Change a switch or an access point, as `PATCH /infrastructure/{id}` does.
    UpdateInfrastructure {
        #[schema(value_type = String, example = "1")]
        id: InfrastructureId,
        spec: InfrastructureSpecPatch,
    },
    /// Change the household's Wi-Fi, as `PATCH /wifi` does.
    UpdateWifi { spec: WifiSpecPatch },
    /// Confirm a link the appliance worked out, or take the confirmation back, as
    /// `PATCH /links/{id}` does.
    UpdateLink {
        #[schema(example = "appliance:3")]
        id: String,
        spec: LinkSpecPatch,
    },
    /// Set a link by hand, as `POST /links` does: it wins over what the appliance works out.
    CreateLink { spec: NewLinkSpec },
    /// Accept a limitation, which closes it, or take that back, as `PATCH /anomalies/{id}` does.
    UpdateAnomaly {
        #[schema(example = "shared_port:1:3")]
        id: String,
        spec: AnomalySpecPatch,
    },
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
    /// Every switch and access point a scan found: one that nobody changed has its default spec.
    pub infrastructure: &'a [SeenInfrastructure],
    /// How the appliance's latest check of each switch and access point went: one is trusted only
    /// once its check has passed.
    pub checks: Option<&'a Checks>,
    /// What each reported switch and access point told of its wiring over SNMP lately.
    pub readings: Option<&'a Readings>,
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
                let seen = context.seen.iter().find(|seen| seen.id == *id).ok_or_else(|| no_device(id))?;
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
            Operation::UpdateGroup { id, spec: patch } => {
                let current = derive::group(state, id, None).ok_or_else(|| no_group(id))?;
                let spec = patch.apply_to(id, &current.spec)?;
                if spec == current.spec {
                    return Ok(None);
                }
                let leases = context.ports.map(|ports| ports.leases.clone()).unwrap_or_default();
                if let Some(refusal) = group_addressing::clash(state, id, &spec, &leases) {
                    return Err(refusal);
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
            Operation::UpdateInfrastructure { id, spec: patch } => {
                if let Some(refusal) = not_set_up_by_hand(id) {
                    return Err(refusal);
                }
                let seen =
                    context.infrastructure.iter().find(|seen| seen.id == *id).ok_or_else(|| no_infrastructure(id))?;
                let current = derive::infrastructure_spec(state, seen);
                let checked = context.checks.and_then(|checks| checks.get(id)).copied().unwrap_or(false);
                let spec = patch.apply_to(&current, &state.group_ids(), checked)?;
                // A name given to one still on its default spec is saved, as a device's is, so that it
                // stays when it names itself otherwise.
                let named = patch.name.is_some() && !state.infrastructure.contains_key(id);
                if spec == current && !named {
                    return Ok(None);
                }
                let summary = spec.summary_since(&current, &group_name(state, &spec.group));
                after.infrastructure.insert(id.clone(), spec.intent());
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
            Operation::UpdateLink { id, spec: patch } => {
                let readings = context.readings.cloned().unwrap_or_default();
                let wiring = derive::wiring(state, context.seen, context.infrastructure, context.ports, &readings);
                let link = wiring.links.iter().find(|link| link.id() == *id).ok_or_else(|| no_link(id))?;
                let between = between(state, context, &link.ends);
                match patch.confirmed {
                    Some(true) if !link.confirmed => {
                        after.links.confirmed.push(link.ends.clone());
                        format!("Confirmed the link {between}")
                    }
                    Some(false) if state.links.by_hand.contains(&link.ends) => {
                        return Err(Refusal::invalid(
                            "set_by_hand",
                            "A link set by hand stays confirmed: set another one by hand, or roll back.",
                        ));
                    }
                    Some(false) if link.confirmed => {
                        after.links.confirmed.retain(|ends| *ends != link.ends);
                        format!("Took back the confirmation of the link {between}")
                    }
                    _ => return Ok(None),
                }
            }
            Operation::CreateLink { spec } => {
                let ends = &spec.ends;
                for end in ends {
                    check_link_end(state, context, end)?;
                }
                if ends[0].item == ends[1].item {
                    return Err(Refusal::invalid("invalid_link", "A link runs between two items, not within one."));
                }
                if state.links.by_hand.contains(ends) {
                    return Ok(None);
                }
                // What it takes the place of goes, so no two links set by hand ever clash.
                after.links.by_hand.retain(|other| !links_clash(other, ends));
                after.links.confirmed.retain(|other| !links_clash(other, ends));
                after.links.by_hand.push(ends.clone());
                format!("Set the link {} by hand", between(state, context, ends))
            }
            Operation::UpdateAnomaly { id, spec: patch } => {
                let readings = context.readings.cloned().unwrap_or_default();
                let wiring = derive::wiring(state, context.seen, context.infrastructure, context.ports, &readings);
                let plan = derive::plan(state, context.infrastructure, &wiring);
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

/// Every device, access group, WAN, schedule, switch and access point, the Wi-Fi, and every link and
/// anomaly, that differs from `before` to `after`, as clients would see it then: what people set, and what the
/// appliance works out from it at `context.now`, with what it observes (`online`) as it is now. In the
/// order the API lists them: devices, access groups, WANs, schedules, switches and access points, the
/// Wi-Fi, the links, the anomalies.
pub fn diff(before: &State, after: &State, context: &Context, online: &Online) -> Vec<Difference> {
    let Context { seen, ports, now, infrastructure, checks, readings } = *context;
    let readings = readings.cloned().unwrap_or_default();
    let wired = |state| derive::wiring(state, seen, infrastructure, ports, &readings);
    let (wiring_before, wiring_after) = (wired(before), wired(after));
    let devices = changed(
        derive::devices(before, seen, online, &wiring_before),
        derive::devices(after, seen, online, &wiring_after),
        |d| &d.id,
    );
    let groups = changed(derive::groups(before, now), derive::groups(after, now), |g| &g.id);
    let wans = changed(derive::wans(before, ports), derive::wans(after, ports), |w| &w.id);
    let mut diff: Vec<Difference> = devices
        .map(|(before, after)| Difference::Devices { id: after.id.clone(), before, after })
        .chain(groups.map(|(before, after)| Difference::Groups { id: after.id.clone(), before, after }))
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
    let checks = checks.cloned().unwrap_or_default();
    let infrastructure = changed(
        derive::infrastructure(before, infrastructure, &checks, online, &wiring_before, ports.is_some()),
        derive::infrastructure(after, infrastructure, &checks, online, &wiring_after, ports.is_some()),
        |item| &item.id,
    );
    diff.extend(infrastructure.map(|(before, after)| Difference::Infrastructure {
        id: after.id.clone(),
        before,
        after,
    }));
    let wifi = (derive::wifi(before, context.infrastructure), derive::wifi(after, context.infrastructure));
    if wifi.0 != wifi.1 {
        diff.push(Difference::Wifi { before: wifi.0, after: wifi.1 });
    }
    // Links and anomalies come and go, so each id in either is compared.
    let links = come_and_go(derive::links(&wiring_before), derive::links(&wiring_after), |link| &link.id);
    diff.extend(links.map(|(id, before, after)| Difference::Links { id, before, after }));
    let anomalies = |state, wiring| derive::anomalies(&derive::plan(state, context.infrastructure, wiring));
    let anomalies =
        come_and_go(anomalies(before, &wiring_before), anomalies(after, &wiring_after), |anomaly| &anomaly.id);
    diff.extend(anomalies.map(|(id, before, after)| Difference::Anomalies { id, before, after }));
    diff
}

/// Each item, by its id (`id`), in `before` or `after` or both, that differs from one to the other: as
/// it was (`None` where it came with the change) and as it is (`None` where it went), in the order
/// they are listed.
fn come_and_go<T: Clone + PartialEq>(
    before: Vec<T>,
    after: Vec<T>,
    id: impl Fn(&T) -> &String,
) -> impl Iterator<Item = (String, Option<T>, Option<T>)> {
    let mut ids: Vec<String> = Vec::new();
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
/// clients who each previewed a new schedule can't both have it made under the id they were shown.
/// Anything else may have changed meanwhile: then the changeset is applied, on what is there now.
pub fn check_unchanged(
    operations: &[Operation],
    base: RevisionId,
    previewed: &State,
    current: &State,
) -> Result<(), Refusal> {
    let mut changed: Vec<Touched> = Vec::new();
    for item in operations.iter().map(Operation::touches) {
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
    Wan,
    Schedule(ScheduleId),
    /// The ids the schedules take: a new schedule gets the next one.
    ScheduleIds,
    Infrastructure(InfrastructureId),
    Wifi,
    /// The links the owner confirmed or set by hand: a link set by hand takes the place of others.
    Links,
    /// The anomalies the owner accepted.
    Anomalies,
}

impl Operation {
    fn touches(&self) -> Touched {
        match self {
            Operation::UpdateDevice { id, .. } => Touched::Device(id.clone()),
            Operation::UpdateGroup { id, .. } => Touched::Group(id.clone()),
            Operation::UpdateWan { .. } => Touched::Wan,
            Operation::CreateSchedule { .. } => Touched::ScheduleIds,
            Operation::UpdateSchedule { id, .. }
            | Operation::DeleteSchedule { id }
            | Operation::OverrideBlock { id, .. } => Touched::Schedule(id.clone()),
            Operation::UpdateInfrastructure { id, .. } => Touched::Infrastructure(id.clone()),
            Operation::UpdateWifi { .. } => Touched::Wifi,
            Operation::UpdateLink { .. } | Operation::CreateLink { .. } => Touched::Links,
            Operation::UpdateAnomaly { .. } => Touched::Anomalies,
        }
    }
}

impl Touched {
    /// Whether people set this item the same in `a` as in `b`.
    fn same_in(&self, a: &State, b: &State) -> bool {
        let overrides = |state: &State, id: &ScheduleId| -> Vec<Override> {
            state.overrides.iter().filter(|o| o.schedule == *id).cloned().collect()
        };
        match self {
            Touched::Device(id) => a.devices.get(id) == b.devices.get(id),
            Touched::Group(id) => a.groups.get(id) == b.groups.get(id),
            Touched::Wan => a.wan_port == b.wan_port,
            Touched::Schedule(id) => a.schedules.get(id) == b.schedules.get(id) && overrides(a, id) == overrides(b, id),
            Touched::ScheduleIds => ScheduleId::next(a.schedules.keys()) == ScheduleId::next(b.schedules.keys()),
            Touched::Infrastructure(id) => a.infrastructure.get(id) == b.infrastructure.get(id),
            Touched::Wifi => a.wifi == b.wifi,
            Touched::Links => a.links == b.links,
            Touched::Anomalies => a.accepted_anomalies == b.accepted_anomalies,
        }
    }

    /// The item, as a refusal names it.
    fn name(&self) -> String {
        match self {
            Touched::Device(id) => format!("device {id}"),
            Touched::Group(id) => format!("access group {id}"),
            Touched::Wan => "the WAN".into(),
            Touched::Schedule(id) => format!("schedule {id}"),
            Touched::ScheduleIds => "the schedules".into(),
            Touched::Infrastructure(id) => format!("switch or access point {id}"),
            Touched::Wifi => "the Wi-Fi".into(),
            Touched::Links => "the links".into(),
            Touched::Anomalies => "the anomalies".into(),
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

/// Refused, with 422 `not_set_up_by_hand`, for the appliance and an inferred switch, which the
/// appliance works out by itself: only a switch or an access point a scan found is set up by hand,
/// so only one can be changed or checked.
pub(crate) fn not_set_up_by_hand(id: &InfrastructureId) -> Option<Refusal> {
    (id.0 == crate::wiring::APPLIANCE || id.0.starts_with("inferred-")).then(|| {
        Refusal::invalid(
            "not_set_up_by_hand",
            "Only a switch or an access point set up by hand can be changed or checked.",
        )
    })
}

pub(crate) fn no_infrastructure(id: &InfrastructureId) -> Refusal {
    Refusal::not_found("no_such_infrastructure", format!("There is no item of infrastructure {id}."))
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
    }
}

/// A link's ends as a summary names them: `from port 3 of the router to port 8 of switch
/// "hall-switch"`.
fn between(state: &State, context: &Context, ends: &Ends) -> String {
    let [near, far] = ends;
    format!("from {} to {}", end_name(state, context, near), end_name(state, context, far))
}

/// One end of a link as a summary names it: `port 3 of the router`, `access point "attic-ap"`.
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

/// Refused unless `end` can be an end of a link set by hand: a port of the appliance's own but the
/// WAN's, or a switch or an access point the appliance knows (reported), at one of its ports where its
/// reading tells them, or with no port where its port isn't known. An inferred switch can't: the
/// appliance works it out from what it hears, and a link set by hand on its port takes its place.
fn check_link_end(state: &State, context: &Context, end: &ItemPort) -> Result<(), Refusal> {
    let invalid = |message: String| Refusal::invalid("invalid_link", message);
    if end.item == crate::wiring::appliance() {
        let Some(ports) = context.ports else {
            return Err(Refusal::invalid(
                "no_hal",
                "The appliance can't reach its hardware right now, so it can't tell its ports. Try again in a moment.",
            ));
        };
        let Some(port) = end.port else { return Err(invalid("A link on the router names the router's port.".into())) };
        if !ports.all.contains(&port) {
            return Err(invalid(format!("The router has no port {port}.")));
        }
        if derive::wan_port(state, Some(&ports.leases)) == Some(port) {
            return Err(invalid(format!("Port {port} is the WAN's: it leads to the internet, not to a switch.")));
        }
        return Ok(());
    }
    if end.item.0.starts_with("inferred-") {
        return Err(invalid(
            "An inferred switch is worked out by the router: link its port to a switch or an access point instead."
                .into(),
        ));
    }
    let seen =
        context.infrastructure.iter().find(|seen| seen.id == end.item).ok_or_else(|| no_infrastructure(&end.item))?;
    let spec = derive::infrastructure_spec(state, seen);
    if !spec.trusted || spec.group == GroupId::black_hole() {
        return Err(Refusal::invalid(
            "not_reported",
            format!("The router doesn't know {} \"{}\": trust it first.", spec.kind.word(), spec.name),
        ));
    }
    let ports = context.readings.and_then(|readings| readings.get(&end.item)).map(|r| &r.ports);
    if let (Some(port), Some(ports)) = (end.port, ports)
        && !ports.is_empty()
        && !ports.iter().any(|p| p.port == port)
    {
        return Err(invalid(format!("{} \"{}\" has no port {port}.", capitalised(spec.kind.word()), spec.name)));
    }
    Ok(())
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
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
}
