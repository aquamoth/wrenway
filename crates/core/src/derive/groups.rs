use crate::{
    resources::{Access, Group, GroupStatus},
    state::{GroupId, State},
};

/// An access group as clients see it: the spec someone set, or the built-in group's default one,
/// and what the appliance works out about it. `None` for an id that names no group.
pub fn group(state: &State, id: &GroupId) -> Option<Group> {
    if !id.is_built_in() {
        return None;
    }
    let spec = state.groups.get(id).cloned().or_else(|| id.default_spec())?;
    Some(Group {
        id: id.clone(),
        spec,
        status: GroupStatus { built_in: true, fixed: id.is_fixed(), access: Access::Free },
    })
}

/// Every access group, in the order they are offered. So far these are the built-in ones.
pub fn groups(state: &State) -> Vec<Group> {
    GroupId::built_in().iter().filter_map(|id| group(state, id)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::GroupSpec;

    fn named(id: &str, name: &str, fixed: bool) -> Group {
        Group {
            id: GroupId(id.into()),
            spec: GroupSpec { name: name.into() },
            status: GroupStatus { built_in: true, fixed, access: Access::Free },
        }
    }

    #[test]
    fn a_fresh_appliance_has_the_four_built_in_groups_and_only_visitors_and_untrusted_are_fixed() {
        assert_eq!(
            groups(&State::default()),
            vec![
                named("home", "Home", false),
                named("visitors", "Visitors", true),
                named("untrusted", "Untrusted", true),
                named("black_hole", "Black hole", false),
            ]
        );
    }

    #[test]
    fn a_group_someone_renamed_has_its_new_name_and_keeps_its_place() {
        let mut state = State::default();
        state.groups.insert(GroupId::home(), GroupSpec { name: "Family".into() });

        assert_eq!(group(&state, &GroupId::home()), Some(named("home", "Family", false)));
        assert_eq!(groups(&state)[0], named("home", "Family", false));
    }

    #[test]
    fn an_id_that_names_no_group_is_no_group() {
        assert_eq!(group(&State::default(), &GroupId("garage".into())), None);
    }
}
