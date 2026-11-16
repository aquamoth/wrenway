//! The rules: whether a change people make may be made, and whether it is risky. Pure logic, no
//! I/O, so every rule is a plain unit test. A "no" is a [`Refusal`], which maps onto an HTTP status
//! in the API. The lockout rules (nobody pauses or moves the device they are using, nor pauses their
//! own group) join here once the appliance can tell which device a request comes from.
//!
//! Which device a request comes from is an input here (`caller`), not something the rules find out:
//! the core can't tell it yet (that waits on the decision in issue #45), so the API hands in none for
//! now, and the rules that need it say nothing about the caller until it does.

use crate::{derive, observations::SeenDevice, refusal::Refusal, resources::Warning, state::State};

/// A change someone asks for: the whole state before it and after it.
#[derive(Debug, Clone, Copy)]
pub struct Change<'a> {
    pub before: &'a State,
    pub after: &'a State,
    /// It is a rollback: it returns the appliance to an earlier revision.
    pub rollback: bool,
    /// A confirm window is open: a risky change is pending.
    pub pending: bool,
    /// The device the request comes from, when the core can tell; `None` when it can't, and for a
    /// change nobody asked for.
    pub caller: Option<&'a SeenDevice>,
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

/// Whether `change` may be made, and whether it is risky.
pub fn check(change: &Change) -> Result<Verdict, Refusal> {
    let Change { before, rollback, pending, .. } = *change;
    // One risky change at a time: until it is confirmed or reverted, nothing else is changed, so that
    // a revert returns to a state somebody confirmed. (Later, changes join the open window instead.)
    if pending {
        return Err(Refusal::invalid(
            "change_pending",
            "A change is waiting to be confirmed. Try again once it is confirmed or reverted.",
        ));
    }
    // Before Activate nothing is routed, so nothing can cut anyone off, and there is no history to
    // revert to.
    if !before.activated {
        return Ok(Verdict::Safe);
    }
    // A rollback may change anything at all; anything else is risky for what its warnings say.
    let risky = rollback || !warnings(change).is_empty();
    Ok(if risky { Verdict::Risky } else { Verdict::Safe })
}

/// What a change may cut off, each a reason it is risky: the caller's own management access (when
/// the core can tell which device the caller uses), the WAN, which may be what the owner reaches the
/// appliance through, and an access group's management access, which may be the owner's. A preview
/// shows them. None before Activate: nothing is routed then, so nothing can cut anyone off.
pub fn warnings(change: &Change) -> Vec<Warning> {
    let Change { before, after, caller, .. } = *change;
    if !before.activated {
        return vec![];
    }
    let mut warnings = Vec::new();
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
    let wan = match (before.wan_port, after.wan_port) {
        (from, to) if from == to => None,
        (Some(from), Some(to)) => Some(format!(
            "Moves the WAN from port {from} to port {to}: the appliance may lose its way to the internet."
        )),
        (Some(_), None) => Some("Leaves the appliance with no WAN: it loses its way to the internet.".into()),
        (None, Some(to)) => Some(format!("Sets the WAN to port {to}.")),
        (None, None) => None,
    };
    warnings.extend(wan.map(|message| warning("wan", &message)));
    for (group, now) in derive::groups(before, None).into_iter().zip(derive::groups(after, None)) {
        let item = format!("access group \"{}\"", group.spec.name);
        match (group.spec.management, now.spec.management) {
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
    }
    warnings
}

/// Whether `device` reaches the appliance's management in `state`, as the HAL would be handed it: in
/// an access group with management access, and neither it nor its group paused.
fn reaches_management(state: &State, device: &SeenDevice) -> bool {
    let reachability = derive::reachability(state, std::slice::from_ref(device));
    reachability.paused.is_empty()
        && reachability.groups.iter().any(|group| group.management && !group.devices.is_empty())
}

fn warning(code: &str, message: &str) -> Warning {
    Warning { code: code.into(), message: message.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        refusal::RefusalKind,
        state::{DeviceId, DeviceSpec, GroupId, GroupSpec},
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

    fn change<'a>(before: &'a State, after: &'a State) -> Change<'a> {
        Change { before, after, rollback: false, pending: false, caller: None }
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
        let before = activated();
        let off = with_home(|home| home.management = false);

        assert_eq!(check(&change(&before, &off)), Ok(Verdict::Risky));
        assert_eq!(check(&change(&off, &before)), Ok(Verdict::Risky));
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

    #[test]
    fn while_a_change_is_pending_no_other_change_is_made() {
        let before = activated();
        let moved = State { wan_port: Some(4), ..activated() };

        let refused = check(&Change { pending: true, ..change(&before, &moved) }).unwrap_err();

        assert_eq!((refused.kind, refused.code()), (RefusalKind::Invalid, "change_pending"));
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
            last_seen: "2030-01-01T00:00:00Z".parse().unwrap(),
        }
    }

    /// `state`, with device `id` in `group`, and paused or not.
    fn with_device(mut state: State, id: &str, group: GroupId, paused: bool) -> State {
        state.devices.insert(DeviceId(id.into()), DeviceSpec { name: format!("device-{id}"), group, paused });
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
    fn a_change_that_cuts_the_callers_own_management_access_is_risky_and_its_warnings_say_so() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let cuts = [
            ("moved to Visitors", with_device(activated(), "1", GroupId::visitors(), false)),
            ("moved to the Black hole", with_device(activated(), "1", GroupId::black_hole(), false)),
            ("paused", with_device(activated(), "1", GroupId::home(), true)),
            ("Home paused", with_device(with_home(|home| home.paused = true), "1", GroupId::home(), false)),
        ];

        for (what, after) in &cuts {
            let change = Change { caller: Some(&caller), ..change(&at_home, after) };
            assert_eq!(check(&change), Ok(Verdict::Risky), "{what}");
            assert_eq!(warnings(&change), [cuts_your_access()], "{what}");
        }
    }

    #[test]
    fn turning_off_the_management_access_of_the_callers_group_says_both() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let off = with_device(with_home(|home| home.management = false), "1", GroupId::home(), false);

        let codes: Vec<_> =
            warnings(&Change { caller: Some(&caller), ..change(&at_home, &off) }).into_iter().map(|w| w.code).collect();

        assert_eq!(codes, ["cuts_your_management_access", "management_access"]);
    }

    #[test]
    fn a_change_that_leaves_the_caller_its_management_access_or_never_gave_it_any_is_not_risky_for_that() {
        let caller = seen("1");
        let at_home = with_device(activated(), "1", GroupId::home(), false);
        let untrusted = activated();
        let unchanged = [
            ("another device leaves Home", &at_home, with_device(at_home.clone(), "2", GroupId::visitors(), false)),
            (
                "Home renamed",
                &at_home,
                with_device(with_home(|h| h.name = "Family".into()), "1", GroupId::home(), false),
            ),
            ("moved from Untrusted to Visitors", &untrusted, with_device(activated(), "1", GroupId::visitors(), false)),
            ("moved into Home", &untrusted, at_home.clone()),
            ("paused in Untrusted", &untrusted, with_device(activated(), "1", GroupId::untrusted(), true)),
        ];

        for (what, before, after) in &unchanged {
            let change = Change { caller: Some(&caller), ..change(before, after) };
            assert_eq!((check(&change), warnings(&change)), (Ok(Verdict::Safe), vec![]), "{what}");
        }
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
        let at_home = with_device(State::default(), "1", GroupId::home(), false);
        let visitors = with_device(State::default(), "1", GroupId::visitors(), false);

        let change = Change { caller: Some(&caller), ..change(&at_home, &visitors) };

        assert_eq!((check(&change), warnings(&change)), (Ok(Verdict::Safe), vec![]));
    }

    #[test]
    fn each_other_reason_a_change_is_risky_is_a_warning_too() {
        let before = activated();
        let warning = |code: &str, message: &str| Warning { code: code.into(), message: message.into() };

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
}
