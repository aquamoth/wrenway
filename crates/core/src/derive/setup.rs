use crate::{
    resources::{Setup, SetupSpec, SetupStatus},
    state::{self, State, WizardPlace},
};

/// The `setup` resource: the wizard's place, the steps it has, whether the admin password is saved,
/// whether the appliance is activated, and which device drives setup.
pub fn setup(state: &State, place: &WizardPlace) -> Setup {
    Setup {
        spec: SetupSpec { step: place.step },
        status: SetupStatus {
            steps: state::steps(state),
            password_saved: state.password_saved(),
            furthest_step: place.furthest_step,
            activated: state.activated,
            driven_by: state.driving_setup.clone(),
            driven_by_this_device: false,
        },
    }
}
