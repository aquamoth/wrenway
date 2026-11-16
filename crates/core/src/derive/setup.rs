use crate::{
    resources::{Setup, SetupSpec, SetupStatus},
    state::{State, WizardPlace},
};

/// The `setup` resource: the wizard's place, and whether the admin password is saved.
pub fn setup(state: &State, place: &WizardPlace) -> Setup {
    Setup {
        spec: SetupSpec { step: place.step },
        status: SetupStatus { password_saved: !state.accounts.is_empty(), furthest_step: place.furthest_step },
    }
}
