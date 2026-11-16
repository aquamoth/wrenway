//! The rules: whether a change people make may be made, and whether it is risky. Pure logic, no
//! I/O, so every rule is a plain unit test. A "no" is a [`Refusal`], which maps onto an HTTP status
//! in the API. The lockout rules (nobody pauses or moves the device they are using, nor pauses their
//! own group) join here once the appliance can tell which device a request comes from.

use crate::{
    derive,
    refusal::Refusal,
    state::{GroupId, State},
};

/// A change someone asks for: the whole state before it and after it.
#[derive(Debug, Clone, Copy)]
pub struct Change<'a> {
    pub before: &'a State,
    pub after: &'a State,
    /// It is a rollback: it returns the appliance to an earlier revision.
    pub rollback: bool,
    /// A confirm window is open: a risky change is pending.
    pub pending: bool,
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
    let Change { before, after, rollback, pending } = *change;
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
    // A rollback may change anything at all. The WAN that moved, or is gone, may be what the owner
    // reaches the appliance through, and a group whose management access changed may be theirs.
    let risky = rollback || before.wan_port != after.wan_port || management(before) != management(after);
    Ok(if risky { Verdict::Risky } else { Verdict::Safe })
}

/// Each access group's management access in `state`.
fn management(state: &State) -> Vec<(GroupId, bool)> {
    derive::groups(state, None).into_iter().map(|group| (group.id, group.spec.management)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        refusal::RefusalKind,
        state::{GroupId, GroupSpec},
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
        Change { before, after, rollback: false, pending: false }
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
}
