//! The rules: whether a change people make may be made, and whether it is risky, and first-boot
//! policy: the claim ([`claim`]). Pure logic, no I/O, so every rule is a plain unit test. A "no" is
//! a [`Refusal`], which maps onto an HTTP status in the API, such as the lockout rules' (nobody
//! pauses or moves the device they are using, nor pauses the access group it is in: [`lockout`]).
//!
//! Which device a request comes from is an input here (`caller`), not something the rules find out:
//! the API tells it by the request's source address (`api::caller`) and hands it in, and `None` is
//! a request from no device the appliance can tell.

use wrenway_hal::HeardAddress;

use crate::{
    derive,
    observations::SeenDevice,
    refusal::Refusal,
    resources::{Group, Lockout, Warning},
    state::{DeviceSpec, GroupId, GroupSpec, Internet, State, WifiSpec},
};

/// A change someone asks for: the whole state before it and after it.
#[derive(Debug, Clone, Copy)]
pub struct Change<'a> {
    pub before: &'a State,
    pub after: &'a State,
    /// It is a rollback: it returns the appliance to an earlier revision.
    pub rollback: bool,
    /// The device the request comes from, when the core can tell; `None` when it can't, and for a
    /// change nobody asked for.
    pub caller: Option<&'a SeenDevice>,
    /// Every hardware address the HAL heard on the box's ports, each with the port it was last heard
    /// on ([`crate::observations::Ports::heard`]): where the caller's device is. Empty when the core
    /// knows nothing of it.
    pub heard: &'a [HeardAddress],
}

/// What the rules say about a change that may be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// It is applied, and that is that.
    Safe,
    /// It may cut someone off from the appliance: it is applied at once and reverts unless the client
    /// that made it confirms within the confirm window.
    Risky,
}

/// Whether `change` may be made, and whether it is risky. Nothing is refused for being made while a
/// confirm window is open: the engine has every change made then join the window, risky or not.
pub fn check(change: &Change) -> Result<Verdict, Refusal> {
    lockout(change)?;
    last_management(change)?;
    own_port(change)?;
    let Change { before, rollback, .. } = *change;
    // Before Activate nothing is routed, so nothing can cut anyone off, and there is no history to
    // revert to.
    if !before.activated {
        return Ok(Verdict::Safe);
    }
    // A rollback may change anything at all; anything else is risky for what its warnings say.
    let risky = rollback || !warnings(change).is_empty();
    Ok(if risky { Verdict::Risky } else { Verdict::Safe })
}

/// The lockout rules: nobody moves the device they are using into an access group where it would no
/// longer reach the appliance's management, pauses it, or pauses the access group it is in. Each is
/// refused outright, with a message for people (`cuts_your_own_access`, 422), whether it is a single
/// write or a changeset, and before Activate too: the device driving setup has Home's access whatever
/// its group then, but would be cut off from Activate on, so a move is judged by how the device would
/// be routed from Activate on. A move into a group that keeps its management access (one with
/// management access that isn't paused) is allowed, as a risky change (`moves_your_device` in
/// [`warnings`]): its client confirms it once it reaches the appliance again. Other changes that may
/// cut the device off, such as turning off its group's management access, are risky too, not refused.
/// From no device the appliance can tell (`caller` is `None`), nothing is refused for this.
///
/// Clients read the same refusals from the caller’s device status (see [`lockouts`]).
///
/// A rollback is never refused for it: it returns the appliance to a revision that worked, so it may
/// move or pause the caller's own device too. It is risky like every rollback, so if it does cut the
/// caller off, it reverts unless confirmed within the confirm window.
fn lockout(change: &Change) -> Result<(), Refusal> {
    let Change { before, after, caller, rollback, .. } = *change;
    let Some(device) = caller.filter(|_| !rollback) else { return Ok(()) };
    let (was, is) = (derive::device_spec(before, device), derive::device_spec(after, device));
    let group = |state: &State, id| derive::group(state, id, None).map(|g| g.spec);
    let forgotten = derive::forgot_device(after, device) && !derive::forgot_device(before, device);
    // Merged into another machine, or split off the one it was part of (#287): it takes that one's
    // spec, or a spec of its own.
    let (machine_before, machine_after) = (derive::machine(before, &device.id), derive::machine(after, &device.id));
    let reason = if forgotten {
        forgetting(&was, group(after, &GroupId::untrusted()).as_ref())
    } else if machine_before != machine_after && !management(group(after, &is.group).as_ref()) {
        let to = group(after, &is.group).map_or(is.group.0.clone(), |g| g.name);
        Some(match machine_after == &device.id {
            true => format!(
                "\"{}\" is the device you are using: split off, its hardware address would be in access group \"{to}\", which could cut you off, so you can't split it off.",
                was.name
            ),
            false => format!(
                "\"{}\" is the device you are using: as one machine with \"{}\" it would be in access group \"{to}\", which could cut you off, so you can't merge them.",
                was.name, is.name
            ),
        })
    } else {
        moving(&was, &is.group, group(after, &is.group).as_ref(), is.paused)
            .or_else(|| if is.paused { pausing(&was) } else { None })
            .or_else(|| {
                group(after, &was.group).filter(|g| g.paused)?;
                pausing_group(&was, group(before, &was.group).as_ref()?)
            })
    };
    match reason {
        Some(message) => Err(Refusal::invalid("cuts_your_own_access", message)),
        None => Ok(()),
    }
}

/// Some group always has management access (#454): with none, nobody could turn it on again. Refused
/// before Activate too, whoever asks (`last_management`, 422).
fn last_management(change: &Change) -> Result<(), Refusal> {
    let any = |state: &State| derive::groups(state, None).iter().any(|group| group.spec.management);
    match any(change.before) && !any(change.after) {
        true => Err(Refusal::invalid("last_management", "One access group has to reach the router.")),
        false => Ok(()),
    }
}

/// Before Activate, nobody makes the WAN the port the device they are using is on (#355): the WAN
/// port serves nobody, so it would be cut off, and before Activate there is no confirm window to bring
/// it back. It is a lockout rule, refused as [`lockout`]'s are (`cuts_your_own_access`), and goes by
/// the port where any of the caller's hardware addresses was last heard (`heard`), behind a switch or
/// an access point too. From Activate on, moving the WAN is risky instead, and reverts unless
/// confirmed ([`warnings`]). From no device the appliance can tell, or one it hasn't heard on a port,
/// nothing is refused.
fn own_port(change: &Change) -> Result<(), Refusal> {
    let Change { before, after, caller, heard, .. } = *change;
    let (Some(device), Some(port)) = (caller, after.wan_port) else { return Ok(()) };
    if before.activated || before.wan_port == Some(port) {
        return Ok(());
    }
    let on_it = heard.iter().any(|h| {
        h.port == Some(port) && device.hardware_addresses.iter().any(|a| a.eq_ignore_ascii_case(&h.hardware_address))
    });
    match on_it {
        true => Err(Refusal::invalid(
            "cuts_your_own_access",
            format!("You are connected through port {port}. Pick another port."),
        )),
        false => Ok(()),
    }
}

/// The same rules for each single action a client can offer. Keep these with the device so
/// group changes also announce new reasons. The API keeps them only for the caller's device.
pub(crate) fn lockouts(groups: &[Group], device: &DeviceSpec) -> Lockout {
    let untrusted = groups.iter().find(|g| g.id == GroupId::untrusted());
    let mut result = Lockout {
        pause: pausing(device),
        forget: forgetting(device, untrusted.map(|g| &g.spec)),
        move_to: Default::default(),
        pause_group: Default::default(),
    };
    for group in groups {
        if let Some(reason) = moving(device, &group.id, Some(&group.spec), device.paused) {
            result.move_to.insert(group.id.clone(), reason);
        }
        if group.id == device.group
            && let Some(reason) = pausing_group(device, &group.spec)
        {
            result.pause_group.insert(group.id.clone(), reason);
        }
    }
    result
}

// Judge moves and forgetting as they will be routed after Activate. A forgotten device
// comes back in Untrusted with no pause of its own.
fn management(group: Option<&GroupSpec>) -> bool {
    group.is_some_and(|group| group.management && !group.paused)
}

fn forgetting(device: &DeviceSpec, untrusted: Option<&GroupSpec>) -> Option<String> {
    (!management(untrusted)).then(|| {
        format!(
            "\"{}\" is the device you are using: forgetting it could cut you off, so you can't forget it.",
            device.name
        )
    })
}

fn moving(device: &DeviceSpec, to: &GroupId, group: Option<&GroupSpec>, paused: bool) -> Option<String> {
    if to == &device.group || (!paused && management(group)) {
        return None;
    }
    let name = group.map_or(&to.0, |g| &g.name);
    Some(format!(
        "\"{}\" is the device you are using: moving it to access group \"{name}\" could cut you off, so you can't move it.",
        device.name
    ))
}

fn pausing(device: &DeviceSpec) -> Option<String> {
    (!device.paused).then(|| {
        format!("\"{}\" is the device you are using: pausing it would cut you off, so you can't pause it.", device.name)
    })
}

fn pausing_group(device: &DeviceSpec, group: &GroupSpec) -> Option<String> {
    (!group.paused).then(|| format!(
        "The device you are using, \"{}\", is in access group \"{}\": pausing the group would cut you off, so you can't pause it.",
        device.name, group.name
    ))
}

/// What a change may cut off, each a reason it is risky: the caller's own management access (when
/// the core can tell which device the caller uses), the caller's own device moved to another group
/// (whose network may differ, so the caller's client proves it still reaches the appliance), the
/// WAN, which may be what the owner reaches the appliance through, an access group's management
/// access, which may be the owner's, the VLAN ID of a group with management access, which its
/// devices behind a switch set up for the old one would lose, an access group created with
/// management access or deleted with it, and a switch or an access point moved
/// into the Black hole, which cuts off everything behind it, perhaps the caller too (#181): the
/// appliance can't tell who is behind it for sure, so it is always risky. Taking one out is not. So
/// is one untrusted (#208): the port it is on loses its trunk, so what is behind it may be cut off
/// too; trusting it again is not. Neither is PoE turned off on a port of a switch (#237): what it
/// powers turns off, perhaps an access point the caller uses; turning it on is not. A change to a group's subnet is not risky by itself: its devices
/// follow by themselves, but one behind a switch only at its next renewal, within 5 minutes, so a
/// confirm window would revert it before they could confirm it. A preview shows them. None before
/// Activate: nothing is routed then, so nothing can cut anyone off.
pub fn warnings(change: &Change) -> Vec<Warning> {
    let Change { before, after, caller, .. } = *change;
    if !before.activated {
        return vec![];
    }
    let mut warnings = Vec::new();
    // The screen alone changes nothing on the radio, nor does the country on one that is off; and turning
    // it on cuts nobody off.
    let on_router = |wifi: &Option<WifiSpec>| wifi.as_ref().is_some_and(|w| w.on_router);
    let (was_on, is_on) = (on_router(&before.wifi), on_router(&after.wifi));
    let radio = |wifi: &Option<WifiSpec>| {
        wifi.as_ref().map(|w| match was_on {
            true => WifiSpec { on_screen: true, ..w.clone() },
            false => w.for_access_points(),
        })
    };
    if before.wifi.is_some() && radio(&before.wifi) != radio(&after.wifi) {
        // The country alone changes nothing a device joins with, though the box's own radio restarts.
        let same_details = before.wifi.as_ref().map(WifiSpec::for_access_points)
            == after.wifi.as_ref().map(WifiSpec::for_access_points);
        warnings.push(warning("changes_wifi", match same_details {
            // With nothing but the internet's cable in the router, nobody would reach it any more (#504).
            true if was_on && !is_on => "Devices on the router's own Wi-Fi are disconnected. Unless a signed-in device reaches Wrenway another way within 90 seconds, the change reverts.",
            true => "Devices on the router's own Wi-Fi reconnect. Unless a signed-in device reaches Wrenway within 90 seconds, the change reverts.",
            false => "If your connection uses Wi-Fi, even through an extender, reconnect with the new details. Unless a signed-in device reaches Wrenway within 90 seconds, the change reverts.",
        }));
    }
    if let Some(device) = caller
        && reaches_management(before, device)
        && !reaches_management(after, device)
    {
        warnings.push(warning(
            "cuts_your_management_access",
            "Cuts your own management access: the device you are using would no longer reach this appliance's \
             web UI and API.",
        ));
    }
    if let Some(device) = caller {
        let (was, is) = (derive::device_spec(before, device), derive::device_spec(after, device));
        if is.group != was.group {
            let to = derive::group(after, &is.group, None).map_or(is.group.0.clone(), |group| group.spec.name);
            warnings.push(warning(
                "moves_your_device",
                &format!(
                    "Moves the device you are using, \"{}\", to access group \"{to}\": it stays only once your browser \
                     reaches this appliance again.",
                    was.name
                ),
            ));
        }
    }
    let port = |internet: Option<Internet>| internet.and_then(|i| i.port);
    let wan = match (before.internet(), after.internet()) {
        // A phone that stands in for the same port or not cuts nobody off.
        (was, is) if was == is || (port(is).is_some() && port(was) == port(is)) => None,
        (_, None) => Some("Leaves the appliance with no WAN: it loses its way to the internet.".into()),
        (_, Some(Internet { port: None, mobile: false })) => {
            Some("Leaves the home without internet until you choose a connection for it.".to_string())
        }
        (was, Some(is)) => {
            let to = is.port.map_or("mobile internet".into(), |port| format!("port {port}"));
            Some(match port(was) {
                Some(from) => {
                    format!("Moves the WAN from port {from} to {to}: the appliance may lose its way to the internet.")
                }
                None => format!("Sets the WAN to {to}."),
            })
        }
    };
    warnings.extend(wan.map(|message| warning("wan", &message)));
    let (groups_before, groups_after) = (derive::groups(before, None), derive::groups(after, None));
    // A group made with management access gives it to whoever is moved in; one deleted with it takes
    // it from its devices.
    for group in groups_after.iter().filter(|g| g.spec.management && !groups_before.iter().any(|b| b.id == g.id)) {
        warnings.push(warning(
            "management_access",
            &format!(
                "Creates access group \"{}\" with management access: its devices would reach this appliance's web \
                 UI and API.",
                group.spec.name
            ),
        ));
    }
    for group in groups_before.iter().filter(|g| g.spec.management && !groups_after.iter().any(|a| a.id == g.id)) {
        warnings.push(warning(
            "management_access",
            &format!(
                "Deletes access group \"{}\", which has management access: its devices would no longer reach this \
                 appliance's web UI and API, unless the group they move to has it.",
                group.spec.name
            ),
        ));
    }
    // Each group as it was, by its id: a group made or deleted with the change has nothing to compare.
    let pairs = groups_after.into_iter().filter_map(|changed| {
        groups_before.iter().find(|group| group.id == changed.id).map(|group| (group.clone(), changed))
    });
    for (group, changed) in pairs {
        let item = format!("access group \"{}\"", group.spec.name);
        match (group.spec.management, changed.spec.management) {
            (true, false) => warnings.push(warning(
                "management_access",
                &format!(
                    "Turns off management access for {item}: its devices would no longer reach this appliance's web \
                     UI and API."
                ),
            )),
            (false, true) => warnings.push(warning(
                "management_access",
                &format!(
                    "Turns on management access for {item}: its devices would reach this appliance's web UI and API."
                ),
            )),
            _ => {}
        }
        if changed.spec.management
            && let (Some(from), Some(to)) = (group.spec.vlan, changed.spec.vlan)
            && from != to
        {
            warnings.push(warning(
                "group_vlan",
                &format!(
                    "Changes the VLAN ID of {item}, which has management access, from {from} to {to}: its devices \
                     behind a switch set up for VLAN {from} would no longer reach this appliance's web UI and API."
                ),
            ));
        }
    }
    // A switch or an access point untrusted (#208), or moved into the Black hole (#181), cuts off
    // what is behind it.
    for (id, intent) in &after.infrastructure {
        let was = before.infrastructure.get(id);
        // Untrusted: trusted before, as stored, or reached by cable and never untrusted (#208).
        if !intent.trusted
            && (was.is_some_and(|was| was.trusted) || (intent.untrusted && !was.is_some_and(|was| was.untrusted)))
        {
            warnings.push(warning(
                "untrust_infrastructure",
                &format!(
                    "Untrusts \"{}\": the port it is on loses its trunk, so what is behind it may be cut off, perhaps \
                     the device you are using too.",
                    intent.name
                ),
            ));
        }
        // PoE turned off on a port (#237): what it powers turns off, an access point the caller uses perhaps.
        let off = intent.poe_off.iter().filter(|port| !was.is_some_and(|was| was.poe_off.contains(port)));
        for port in off {
            warnings.push(warning(
                "poe_off",
                &format!(
                    "Turns PoE off on port {port} of \"{}\": what it powers turns off, perhaps the device you are \
                     using too.",
                    intent.name
                ),
            ));
        }
        if intent.black_hole && !was.is_some_and(|was| was.black_hole) {
            let black_hole = derive::group(after, &GroupId::black_hole(), None)
                .map_or_else(|| GroupId::black_hole().0, |group| group.spec.name);
            warnings.push(warning(
                "black_hole_infrastructure",
                &format!(
                    "Moves \"{}\" to \"{black_hole}\": everything behind it is cut off, perhaps the device you are \
                     using too.",
                    intent.name
                ),
            ));
        }
    }
    warnings
}

/// Whether `device` reaches the appliance's management in `state`, as the HAL would be handed it: in
/// an access group with management access, and neither it nor its group paused.
fn reaches_management(state: &State, device: &SeenDevice) -> bool {
    let reachability = derive::reachability(state, std::slice::from_ref(device), &[], &Default::default());
    reachability.paused.is_empty()
        && reachability.groups.iter().any(|group| group.management && !group.devices.is_empty())
}

/// The claim: the state once `caller`, the device the request comes from, takes setup: by opening
/// it while nobody drives it, by taking it over from the device that does, or by saving the admin
/// password. That device drives setup from then on: once the password is saved and until Activate,
/// it alone is routed, in Home (see [`derive::reachability`]), and it is placed in Home, keeping its
/// name, so that it stays there once the appliance is activated. The device that drove setup before
/// it, if any, loses that, and stays in the group it is in, Home unless the owner moved it, as every
/// device found before Activate is (#203); every other device stays where it is too. Taken
/// by no device the appliance can tell (`None`), nobody drives setup, and nothing is routed until
/// Activate. Claimed by the device driving it already, nothing changes, so it keeps the group it was
/// moved to on the Devices step.
pub fn claim(state: &State, caller: Option<&SeenDevice>) -> State {
    let mut state = state.clone();
    if state.driving_setup.as_ref() == caller.map(|device| &device.id) {
        return state;
    }
    state.driving_setup = None;
    if let Some(device) = caller {
        let spec = DeviceSpec { group: GroupId::home(), ..derive::device_spec(&state, device) };
        state.devices.insert(device.id.clone(), spec);
        state.driving_setup = Some(device.id.clone());
    }
    state
}

fn warning(code: &str, message: &str) -> Warning {
    Warning { code: code.into(), message: message.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{
        Account, AccountId, DeviceId, GroupSpec, InfrastructureId, InfrastructureIntent, LanSubnet, Role,
    };

    fn activated() -> State {
        State { activated: true, wan_port: Some(2), ..State::default() }
    }

    /// The activated state, with Home's spec changed by `change`.
    fn with_home(change: impl FnOnce(&mut GroupSpec)) -> State {
        let mut state = activated();
        let mut home = GroupId::home().default_spec().unwrap();
        change(&mut home);
        state.groups.insert(GroupId::home(), home);
        state
    }

    /// `state` with access group 1, the owner's own, which has management access: so another group's may
    /// be turned off.
    fn with_office(mut state: State) -> State {
        let office = GroupSpec { name: "Office".into(), ..GroupId::home().default_spec().unwrap() };
        state.groups.insert(GroupId::own(1), office);
        state
    }

    fn change<'a>(before: &'a State, after: &'a State) -> Change<'a> {
        Change { before, after, rollback: false, caller: None, heard: &[] }
    }

    #[test]
    fn after_activate_moving_the_wan_is_risky_and_a_rename_is_not() {
        let before = activated();
        let moved = State { wan_port: Some(4), ..activated() };
        let none = State { wan_port: None, ..activated() };
        let renamed = with_home(|home| home.name = "Family".into());

        assert_eq!(check(&change(&before, &moved)), Ok(Verdict::Risky));
        assert_eq!(check(&change(&before, &none)), Ok(Verdict::Risky));
        assert_eq!(check(&change(&before, &renamed)), Ok(Verdict::Safe));
    }

    #[test]
    fn after_activate_turning_a_groups_management_access_off_or_on_is_risky() {
        let before = with_office(activated());
        let off = with_office(with_home(|home| home.management = false));

        assert_eq!(check(&change(&before, &off)), Ok(Verdict::Risky));
        assert_eq!(check(&change(&off, &before)), Ok(Verdict::Risky));
    }

    #[test]
    fn the_last_group_with_management_access_keeps_it_before_activate_and_in_a_rollback_too() {
        let off = with_home(|home| home.management = false);
        let refused = Err(Refusal::invalid("last_management", "One access group has to reach the router."));

        assert_eq!(check(&change(&activated(), &off)), refused, "turned off");
        assert_eq!(check(&change(&with_office(off.clone()), &off)), refused, "deleted with its group");
        let setting_up = |state: &State| State { activated: false, ..state.clone() };
        assert_eq!(check(&change(&setting_up(&activated()), &setting_up(&off))), refused, "before Activate");
        assert_eq!(
            check(&Change { rollback: true, ..change(&with_office(off.clone()), &off) }),
            refused,
            "rolled back"
        );
    }

    #[test]
    fn which_groups_a_group_connects_to_and_its_internet_are_no_risk() {
        let without = with_home(|home| (home.internet, home.reaches) = (false, Default::default()));

        assert_eq!(check(&change(&activated(), &without)), Ok(Verdict::Safe));
        assert_eq!(check(&change(&without, &activated())), Ok(Verdict::Safe));
    }

    #[test]
    fn after_activate_a_new_vlan_id_for_a_group_with_management_access_is_risky_and_a_new_subnet_is_not() {
        let before = with_home(|home| (home.subnet, home.vlan) = (Some(LanSubnet::slash_24(192, 168, 42)), Some(10)));
        let vlan = with_home(|home| (home.subnet, home.vlan) = (Some(LanSubnet::slash_24(192, 168, 42)), Some(70)));
        let subnet = with_home(|home| (home.subnet, home.vlan) = (Some(LanSubnet::slash_24(192, 168, 50)), Some(10)));
        let visitors = |vlan| {
            let mut state = before.clone();
            let spec = GroupSpec { vlan: Some(vlan), ..GroupId::visitors().default_spec().unwrap() };
            state.groups.insert(GroupId::visitors(), spec);
            state
        };

        assert_eq!(check(&change(&before, &vlan)), Ok(Verdict::Risky));
        assert_eq!(
            warnings(&change(&before, &vlan)),
            [Warning {
                code: "group_vlan".into(),
                message:
                    "Changes the VLAN ID of access group \"Home\", which has management access, from 10 to 70: its \
                          devices behind a switch set up for VLAN 10 would no longer reach this appliance's web UI and \
                          API."
                        .into(),
            }]
        );
        assert_eq!(check(&change(&before, &subnet)), Ok(Verdict::Safe), "its devices follow by themselves");
        assert_eq!(check(&change(&visitors(20), &visitors(70))), Ok(Verdict::Safe), "no management access");
    }

    #[test]
    fn before_activate_nothing_is_risky_the_wan_set_on_the_check_page_included() {
        let before = State { wan_port: Some(2), ..State::default() };
        let moved = State { wan_port: Some(4), ..State::default() };

        assert_eq!(check(&change(&before, &moved)), Ok(Verdict::Safe));
    }

    #[test]
    fn a_rollback_is_risky_whatever_it_changes() {
        let before = activated();
        let renamed = with_home(|home| home.name = "Family".into());

        assert_eq!(check(&Change { rollback: true, ..change(&before, &renamed) }), Ok(Verdict::Risky));
    }
    // ---- the caller's own management access ----
    //
    // The device a request comes from is an input: the core can't tell it yet, so these tests hand
    // it in.

    /// A device the appliance has seen, by its id.
    fn seen(id: &str) -> SeenDevice {
        SeenDevice {
            id: DeviceId(id.into()),
            hardware_addresses: vec![format!("02:00:00:00:00:0{id}")],
            ip_address: None,
            hostname: Some(format!("device-{id}")),
            first_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            first_leased: None,
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
            generation: 0,
            told: Default::default(),
        }
    }

    /// `state`, with device `id` in `group`, and paused or not.
    fn with_device(mut state: State, id: &str, group: GroupId, paused: bool) -> State {
        state
            .devices
            .insert(DeviceId(id.into()), DeviceSpec { name: format!("device-{id}"), group, paused, icon: None });
        state
    }

    fn cuts_your_access() -> Warning {
        Warning {
            code: "cuts_your_management_access".into(),
            message: "Cuts your own management access: the device you are using would no longer reach this \
                      appliance's web UI and API."
                .into(),
        }
    }

    #[test]
    fn turning_off_the_management_access_of_the_callers_group_is_risky_and_says_both() {
        // Pausing the caller's device or its group, or moving it, would cut its access too, but the
        // lockout rules refuse those outright (below).
        let caller = seen("1");
        let at_home = with_device(with_office(activated()), "1", GroupId::home(), false);
        let off = with_device(with_office(with_home(|home| home.management = false)), "1", GroupId::home(), false);
        let change = Change { caller: Some(&caller), ..change(&at_home, &off) };

        assert_eq!(check(&change), Ok(Verdict::Risky));
        let warnings = warnings(&change);
        assert_eq!(warnings[0], cuts_your_access());
        assert_eq!(
            warnings.iter().map(|w| w.code.as_str()).collect::<Vec<_>>(),
            ["cuts_your_management_access", "management_access"]
        );
    }

    #[test]
    fn a_change_that_leaves_the_caller_its_management_access_or_never_gave_it_any_is_not_risky_for_that() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let unchanged = [
            ("another device leaves Home", &at_home, with_device(at_home.clone(), "2", GroupId::visitors(), false)),
            (
                "Home renamed",
                &at_home,
                with_device(with_home(|h| h.name = "Family".into()), "1", GroupId::home(), false),
            ),
        ];

        for (what, before, after) in &unchanged {
            let change = Change { caller: Some(&caller), ..change(before, after) };
            assert_eq!((check(&change), warnings(&change)), (Ok(Verdict::Safe), vec![]), "{what}");
        }

        // In Untrusted, the caller never reached the management: turning Home's off is risky only
        // for Home's own devices.
        let untrusted = activated();
        let off = with_home(|home| home.management = false);
        let codes: Vec<_> = warnings(&Change { caller: Some(&caller), ..change(&untrusted, &off) })
            .into_iter()
            .map(|w| w.code)
            .collect();
        assert_eq!(codes, ["management_access"]);
    }

    #[test]
    fn while_nobody_can_tell_which_device_the_caller_uses_moving_a_device_out_of_home_is_not_risky() {
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let visitors = with_device(activated(), "1", GroupId::visitors(), false);

        assert_eq!(check(&change(&at_home, &visitors)), Ok(Verdict::Safe));
        assert_eq!(warnings(&change(&at_home, &visitors)), []);
    }

    #[test]
    fn before_activate_nothing_cuts_the_callers_management_access_since_nothing_is_routed() {
        let caller = seen("1");
        let at_home = with_device(with_office(State::default()), "1", GroupId::home(), false);
        let mut off = at_home.clone();
        off.groups.insert(GroupId::home(), GroupSpec { management: false, ..GroupId::home().default_spec().unwrap() });

        let change = Change { caller: Some(&caller), ..change(&at_home, &off) };

        assert_eq!((check(&change), warnings(&change)), (Ok(Verdict::Safe), vec![]));
    }

    // ---- the lockout rules ----

    fn locked_out(message: &str) -> Result<Verdict, Refusal> {
        Err(Refusal::invalid("cuts_your_own_access", message))
    }

    #[test]
    fn the_caller_can_not_pause_the_device_it_is_using() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let paused = with_device(activated(), "1", GroupId::home(), true);

        assert_eq!(
            check(&Change { caller: Some(&caller), ..change(&at_home, &paused) }),
            locked_out(
                "\"device-1\" is the device you are using: pausing it would cut you off, so you can't pause it."
            )
        );
    }

    #[test]
    fn the_caller_can_not_move_the_device_it_is_using_to_another_access_group() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let visitors = with_device(activated(), "1", GroupId::visitors(), false);

        assert_eq!(
            check(&Change { caller: Some(&caller), ..change(&at_home, &visitors) }),
            locked_out(
                "\"device-1\" is the device you are using: moving it to access group \"Visitors\" could cut you off, so you can't move it."
            )
        );
    }

    /// `state` with device `id` forgotten.
    fn forgot(mut state: State, id: &str) -> State {
        state.devices.remove(&DeviceId(id.into()));
        state.forgotten_devices.insert(DeviceId(id.into()), 0);
        state
    }

    #[test]
    fn the_caller_can_not_forget_the_device_it_is_using_since_it_comes_back_in_untrusted() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);

        assert_eq!(
            check(&Change { caller: Some(&caller), ..change(&at_home, &forgot(at_home.clone(), "1")) }),
            locked_out(
                "\"device-1\" is the device you are using: forgetting it could cut you off, so you can't forget it."
            )
        );
        // Another device may be forgotten, and so may it from no device the appliance can tell.
        let other = seen("2");
        assert!(check(&Change { caller: Some(&other), ..change(&at_home, &forgot(at_home.clone(), "1")) }).is_ok());
        assert!(check(&change(&at_home, &forgot(at_home.clone(), "1"))).is_ok());
    }

    #[test]
    fn the_caller_may_forget_its_device_when_untrusted_would_keep_its_management_access() {
        let caller = seen("1");
        let mut state = with_device(activated(), "1", GroupId::home(), false);
        let untrusted = GroupSpec { management: true, ..GroupId::untrusted().default_spec().unwrap() };
        state.groups.insert(GroupId::untrusted(), untrusted);

        assert!(check(&Change { caller: Some(&caller), ..change(&state, &forgot(state.clone(), "1")) }).is_ok());
    }

    /// `state` with Visitors given management access: a second group that has it.
    fn visitors_with_management(mut state: State) -> State {
        let visitors = GroupSpec { management: true, ..GroupId::visitors().default_spec().unwrap() };
        state.groups.insert(GroupId::visitors(), visitors);
        state
    }

    #[test]
    fn the_caller_may_move_its_device_into_a_group_that_keeps_its_management_access_as_a_risky_change() {
        let caller = seen("1");
        let at_home = with_device(visitors_with_management(activated()), "1", GroupId::home(), false);
        let visitors = with_device(visitors_with_management(activated()), "1", GroupId::visitors(), false);
        let moved = Change { caller: Some(&caller), ..change(&at_home, &visitors) };

        assert_eq!(check(&moved), Ok(Verdict::Risky));
        assert_eq!(
            warnings(&moved),
            [warning(
                "moves_your_device",
                "Moves the device you are using, \"device-1\", to access group \"Visitors\": it stays only once your \
                 browser reaches this appliance again."
            )]
        );
        // The same move of another device is no risk to the caller.
        assert_eq!(check(&change(&at_home, &visitors)), Ok(Verdict::Safe));
    }

    #[test]
    fn the_caller_can_not_move_its_device_into_a_group_that_would_cut_it_off() {
        let caller = seen("1");
        let at_home = with_device(visitors_with_management(activated()), "1", GroupId::home(), false);
        let paused_visitors = {
            let mut state = with_device(at_home.clone(), "1", GroupId::visitors(), false);
            state.groups.get_mut(&GroupId::visitors()).unwrap().paused = true;
            state
        };
        let into_paused = Change { caller: Some(&caller), ..change(&at_home, &paused_visitors) };

        assert_eq!(check(&into_paused).unwrap_err().code(), "cuts_your_own_access");
    }

    #[test]
    fn before_activate_the_device_driving_setup_may_move_into_a_group_with_management_access() {
        let caller = seen("1");
        let at_home = with_device(visitors_with_management(State::default()), "1", GroupId::home(), false);
        let visitors = with_device(at_home.clone(), "1", GroupId::visitors(), false);

        assert_eq!(check(&Change { caller: Some(&caller), ..change(&at_home, &visitors) }), Ok(Verdict::Safe));
    }

    #[test]
    fn the_caller_can_not_pause_the_access_group_its_device_is_in() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let paused = with_device(with_home(|home| home.paused = true), "1", GroupId::home(), false);

        assert_eq!(
            check(&Change { caller: Some(&caller), ..change(&at_home, &paused) }),
            locked_out(
                "The device you are using, \"device-1\", is in access group \"Home\": pausing the group would cut you \
                 off, so you can't pause it."
            )
        );
    }

    #[test]
    fn the_lockout_rules_hold_whatever_group_the_device_is_in_and_before_activate_too() {
        // A plain rule: the device the caller uses is never paused or moved by it, wherever it is,
        // and on the wizard's Devices step too, where the device driving setup is routed in Home
        // whatever its group, but would be cut off from Activate on.
        let caller = seen("1");
        let cases = [
            ("paused in Untrusted", with_device(activated(), "1", GroupId::untrusted(), false), true),
            ("moved before Activate", with_device(State::default(), "1", GroupId::home(), false), false),
            ("paused before Activate", with_device(State::default(), "1", GroupId::home(), false), true),
        ];

        for (what, before, pause) in cases {
            let spec = &before.devices[&DeviceId("1".into())];
            let after = match pause {
                true => with_device(before.clone(), "1", spec.group.clone(), true),
                false => with_device(before.clone(), "1", GroupId::visitors(), false),
            };
            let refusal = check(&Change { caller: Some(&caller), ..change(&before, &after) }).unwrap_err();
            assert_eq!(refusal.code(), "cuts_your_own_access", "{what}");
        }
    }

    #[test]
    fn the_same_changes_to_other_devices_and_groups_and_from_no_device_are_allowed() {
        let caller = seen("1");
        let before = with_device(with_device(activated(), "1", GroupId::home(), false), "2", GroupId::home(), false);
        let others = [
            ("another device paused", with_device(before.clone(), "2", GroupId::home(), true)),
            ("another device moved", with_device(before.clone(), "2", GroupId::visitors(), false)),
            ("another group paused", {
                let mut state = before.clone();
                let visitors = GroupSpec { paused: true, ..GroupId::visitors().default_spec().unwrap() };
                state.groups.insert(GroupId::visitors(), visitors);
                state
            }),
        ];
        for (what, after) in &others {
            assert_eq!(check(&Change { caller: Some(&caller), ..change(&before, after) }), Ok(Verdict::Safe), "{what}");
        }

        let paused = with_device(before.clone(), "1", GroupId::home(), true);
        assert!(check(&change(&before, &paused)).is_ok(), "from no device the appliance can tell");
    }

    #[test]
    fn a_device_or_group_paused_already_does_not_stop_other_changes() {
        // Unpausing, and a change that leaves a pause as it was, cut nobody off.
        let caller = seen("1");
        let paused = with_device(with_home(|home| home.paused = true), "1", GroupId::home(), true);
        let resumed = with_device(activated(), "1", GroupId::home(), false);
        let renamed = with_device(
            with_home(|home| (home.paused, home.name) = (true, "Family".into())),
            "1",
            GroupId::home(),
            true,
        );

        for after in [&resumed, &renamed] {
            assert!(check(&Change { caller: Some(&caller), ..change(&paused, after) }).is_ok());
        }
    }

    #[test]
    fn a_rollback_that_would_move_the_callers_device_is_not_refused_but_risky() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        // In the revision rolled back to, nobody had moved the device yet: it was in Untrusted.
        let earlier = activated();

        let verdict = check(&Change { caller: Some(&caller), rollback: true, ..change(&at_home, &earlier) });

        assert_eq!(verdict, Ok(Verdict::Risky));
    }

    // ---- the claim ----

    #[test]
    fn saving_the_password_from_a_device_makes_it_the_one_driving_setup_and_places_it_in_home() {
        let mut before = State::default();
        before.accounts.insert(AccountId::root(), root());

        let claimed = claim(&before, Some(&seen("1")));

        assert_eq!(claimed.driving_setup, Some(DeviceId("1".into())));
        let spec = DeviceSpec { name: "device-1".into(), group: GroupId::home(), paused: false, icon: None };
        assert_eq!(claimed.devices, [(DeviceId("1".into()), spec)].into(), "named as it showed, in Home");
        assert_eq!(claimed.accounts, before.accounts, "and nothing else changed");
    }

    #[test]
    fn a_device_driving_setup_keeps_the_name_someone_gave_it() {
        let mut named = with_device(State::default(), "1", GroupId::visitors(), false);
        named.devices.get_mut(&DeviceId("1".into())).unwrap().name = "Kitchen tablet".into();

        let claimed = claim(&named, Some(&seen("1")));

        let spec = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false, icon: None };
        assert_eq!(claimed.devices[&DeviceId("1".into())], spec);
    }

    #[test]
    fn saving_the_password_from_no_device_the_appliance_can_tell_leaves_nobody_driving_setup() {
        let before = with_device(State::default(), "1", GroupId::untrusted(), false);

        assert_eq!(claim(&before, None), before);
    }

    fn driven_by(state: State, id: &str) -> State {
        State { driving_setup: Some(DeviceId(id.into())), ..state }
    }

    #[test]
    fn a_second_device_takes_over_setup_and_the_first_stays_in_home_keeping_its_name() {
        let mut before = driven_by(with_device(State::default(), "1", GroupId::home(), false), "1");
        before.devices.get_mut(&DeviceId("1".into())).unwrap().name = "Kitchen tablet".into();

        let taken = claim(&before, Some(&seen("2")));

        assert_eq!(taken.driving_setup, Some(DeviceId("2".into())));
        let first = DeviceSpec { name: "Kitchen tablet".into(), group: GroupId::home(), paused: false, icon: None };
        let second = DeviceSpec { name: "device-2".into(), group: GroupId::home(), paused: false, icon: None };
        assert_eq!(taken.devices, [(DeviceId("1".into()), first), (DeviceId("2".into()), second)].into());
    }

    #[test]
    fn taken_over_from_no_device_the_appliance_can_tell_nobody_drives_setup_and_the_first_keeps_its_group() {
        let before = driven_by(with_device(State::default(), "1", GroupId::visitors(), false), "1");

        let taken = claim(&before, None);

        assert_eq!(taken.driving_setup, None);
        assert_eq!(taken.devices[&DeviceId("1".into())].group, GroupId::visitors(), "moved there on the Devices step");
    }

    #[test]
    fn the_device_driving_setup_claiming_it_again_changes_nothing() {
        // Moved to Visitors on the Devices step meanwhile: it stays there.
        let before = driven_by(with_device(State::default(), "1", GroupId::visitors(), false), "1");

        assert_eq!(claim(&before, Some(&seen("1"))), before);
    }

    fn root() -> Account {
        Account { role: Role::Owner, password_hash: "$argon2id$v=19$not-a-real-hash".into() }
    }

    #[test]
    fn each_other_reason_a_change_is_risky_is_a_warning_too() {
        let before = activated();

        assert_eq!(
            warnings(&change(&before, &State { wan_port: Some(4), ..activated() })),
            [warning("wan", "Moves the WAN from port 2 to port 4: the appliance may lose its way to the internet.")]
        );
        assert_eq!(
            warnings(&change(&before, &State { wan_port: None, ..activated() })),
            [warning("wan", "Leaves the appliance with no WAN: it loses its way to the internet.")]
        );
        assert_eq!(
            warnings(&change(&State { wan_port: None, ..activated() }, &before)),
            [warning("wan", "Sets the WAN to port 2.")]
        );
        let off = with_home(|home| home.management = false);
        assert_eq!(
            warnings(&change(&before, &off)),
            [warning(
                "management_access",
                "Turns off management access for access group \"Home\": its devices would no longer reach this \
                 appliance's web UI and API."
            )]
        );
        assert_eq!(
            warnings(&change(&off, &before)),
            [warning(
                "management_access",
                "Turns on management access for access group \"Home\": its devices would reach this appliance's \
                 web UI and API."
            )]
        );
    }

    /// The activated state, with the switch `1` named `hall-switch`, in the Black hole or not.
    fn with_a_switch(black_hole: bool) -> State {
        let mut state = activated();
        let intent = InfrastructureIntent {
            name: "hall-switch".into(),
            black_hole,
            trusted: true,
            untrusted: false,
            poe_off: Default::default(),
            unadopted: false,
        };
        state.infrastructure.insert(InfrastructureId("1".into()), intent);
        state
    }

    #[test]
    fn after_activate_turning_poe_off_on_a_port_is_risky_and_turning_it_on_is_not() {
        let on = with_a_switch(false);
        let mut off = on.clone();
        off.infrastructure.get_mut(&InfrastructureId("1".into())).unwrap().poe_off = [3].into();

        assert_eq!(check(&change(&on, &off)), Ok(Verdict::Risky));
        assert_eq!(
            warnings(&change(&on, &off)),
            [warning(
                "poe_off",
                "Turns PoE off on port 3 of \"hall-switch\": what it powers turns off, perhaps the device you are \
                 using too."
            )]
        );
        assert_eq!(check(&change(&off, &on)), Ok(Verdict::Safe));
        let before_activate = |state: &State| State { activated: false, ..state.clone() };
        assert_eq!(check(&change(&before_activate(&on), &before_activate(&off))), Ok(Verdict::Safe));
    }

    #[test]
    fn after_activate_moving_a_switch_or_an_access_point_into_the_black_hole_is_risky_and_out_of_it_is_not() {
        let (out, inside) = (with_a_switch(false), with_a_switch(true));

        assert_eq!(check(&change(&out, &inside)), Ok(Verdict::Risky));
        assert_eq!(
            warnings(&change(&out, &inside)),
            [warning(
                "black_hole_infrastructure",
                "Moves \"hall-switch\" to \"Black hole\": everything behind it is cut off, perhaps the device you are \
                 using too."
            )]
        );
        assert_eq!(check(&change(&inside, &out)), Ok(Verdict::Safe));
        // One the appliance found that nobody set anything for yet.
        let found = State { infrastructure: Default::default(), ..out.clone() };
        assert_eq!(check(&change(&found, &inside)), Ok(Verdict::Risky));
        // Before Activate nothing is cut off.
        let before = |state: &State| State { activated: false, ..state.clone() };
        assert_eq!(check(&change(&before(&out), &before(&inside))), Ok(Verdict::Safe));
    }

    #[test]
    fn after_activate_untrusting_a_switch_or_an_access_point_is_risky_and_trusting_it_again_is_not() {
        let trusted = with_a_switch(false);
        let mut untrusted = trusted.clone();
        let intent = untrusted.infrastructure.get_mut(&InfrastructureId("1".into())).unwrap();
        (intent.trusted, intent.untrusted) = (false, true);

        assert_eq!(check(&change(&trusted, &untrusted)), Ok(Verdict::Risky));
        assert_eq!(
            warnings(&change(&trusted, &untrusted)),
            [warning(
                "untrust_infrastructure",
                "Untrusts \"hall-switch\": the port it is on loses its trunk, so what is behind it may be cut off, \
                 perhaps the device you are using too."
            )]
        );
        assert_eq!(check(&change(&untrusted, &trusted)), Ok(Verdict::Safe));
        // One reached by cable that nobody set anything for yet: trusted until now (#203).
        let found = State { infrastructure: Default::default(), ..trusted.clone() };
        assert_eq!(check(&change(&found, &untrusted)), Ok(Verdict::Risky));
        // One reached over Wi-Fi nobody trusted yet, renamed: it was never trusted.
        let mut renamed = untrusted.clone();
        renamed.infrastructure.get_mut(&InfrastructureId("1".into())).unwrap().untrusted = false;
        assert_eq!(check(&change(&found, &renamed)), Ok(Verdict::Safe));
        let before = |state: &State| State { activated: false, ..state.clone() };
        assert_eq!(check(&change(&before(&trusted), &before(&untrusted))), Ok(Verdict::Safe));
    }

    #[test]
    fn before_activate_the_wan_cant_be_set_to_the_port_the_caller_is_on() {
        // The phone that drives setup is behind an access point on port 2; a laptop is on port 1.
        let (phone, laptop) = (seen("1"), seen("2"));
        let heard = [HeardAddress::on_port("02:00:00:00:00:01", 2), HeardAddress::on_port("02:00:00:00:00:02", 1)];
        let before = State::default();
        let on = |port| State { wan_port: Some(port), ..State::default() };
        let (two, one) = (on(2), on(1));
        let by = |caller, after| Change { caller: Some(caller), heard: &heard, ..change(&before, after) };

        let refusal = check(&by(&phone, &two)).unwrap_err();
        assert_eq!(refusal.code(), "cuts_your_own_access");
        assert_eq!(check(&by(&phone, &one)), Ok(Verdict::Safe), "another port");
        assert_eq!(check(&by(&laptop, &two)), Ok(Verdict::Safe), "the caller is on another port");
        assert_eq!(check(&Change { heard: &heard, ..change(&before, &two) }), Ok(Verdict::Safe), "from no device");
        assert_eq!(check(&Change { before: &two, ..by(&phone, &two) }), Ok(Verdict::Safe), "already the WAN");
        let shouting = [HeardAddress::on_port("02:00:00:00:00:01".to_uppercase(), 2)];
        assert!(check(&Change { heard: &shouting, ..by(&phone, &two) }).is_err(), "addresses match in any case");
    }

    #[test]
    fn after_activate_moving_the_wan_to_the_callers_port_is_risky_not_refused() {
        let phone = seen("1");
        let heard = [HeardAddress::on_port("02:00:00:00:00:01", 4)];
        let (before, moved) = (activated(), State { wan_port: Some(4), ..activated() });
        let change = Change { caller: Some(&phone), heard: &heard, ..change(&before, &moved) };
        assert_eq!(check(&change), Ok(Verdict::Risky));
    }
}
