use crate::{
    resources::{Setup, SetupSpec, SetupStatus},
    state::{State, WizardPlace},
};

/// The `setup` resource: the wizard's place, whether the admin password is saved, and whether the
/// appliance is activated.
pub fn setup(state: &State, place: &WizardPlace) -> Setup {
    Setup {
        spec: SetupSpec { step: place.step },
        status: SetupStatus {
            password_saved: state.password_saved(),
            furthest_step: place.furthest_step,
            activated: state.activated,
        },
    }
}
