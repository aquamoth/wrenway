use serde::{Deserialize, Serialize};

use crate::refusal::Refusal;

/// A step of the first-boot wizard. The variants are in the wizard's order, and the order
/// matters: a step after [`Step::Password`] needs the admin password to exist.
///
/// **Adding a step:** a variant here, in its place in the wizard's order (the first one is where a
/// fresh appliance starts), and its page in `web/src/setup/` with its entry in `STEPS`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// The check: is there internet, and which port is the WAN. It needs no password, so a fresh
    /// appliance starts here.
    #[default]
    Check,
    /// The admin password: the root account.
    Password,
    /// Every device the appliance knows, each renamed and placed in its access group.
    Devices,
    /// What was set, before Activate.
    Ready,
}

/// The wizard's place: the step it shows, and the furthest step it has been on, which Forward
/// goes back up to.
///
/// It is kept in a row of its own, not in [`super::State`]: it isn't something a revision holds,
/// and history starts only at Activate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WizardPlace {
    pub step: Step,
    #[serde(default)]
    pub furthest_step: Step,
}

impl WizardPlace {
    /// The wizard at `step`, or why it can't be there: no step after the admin password before
    /// the password is saved. The furthest step only ever grows.
    pub fn moved_to(self, step: Step, password_saved: bool) -> Result<WizardPlace, Refusal> {
        if step > Step::Password && !password_saved {
            return Err(Refusal::invalid("needs_password", "The admin password comes first: save it to go on."));
        }
        Ok(WizardPlace { step, furthest_step: self.furthest_step.max(step) })
    }
}

/// A change to the wizard's place, as a client writes it. A field left out stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SetupSpecPatch {
    /// The step to show. A step after the admin password needs the password saved.
    #[serde(default)]
    pub step: Option<Step>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_wizard_is_at_its_first_step() {
        assert_eq!(WizardPlace::default(), WizardPlace { step: Step::Check, furthest_step: Step::Check });
    }

    #[test]
    fn no_step_after_the_password_before_it_is_saved() {
        let refusal = WizardPlace::default().moved_to(Step::Ready, false).unwrap_err();

        assert_eq!(refusal.code(), "needs_password");
        assert!(WizardPlace::default().moved_to(Step::Password, false).is_ok());
        assert!(WizardPlace::default().moved_to(Step::Check, false).is_ok());
    }

    #[test]
    fn the_devices_step_comes_after_the_password_and_before_ready_and_needs_the_password() {
        assert!(Step::Password < Step::Devices && Step::Devices < Step::Ready);

        let refusal = WizardPlace::default().moved_to(Step::Devices, false).unwrap_err();
        assert_eq!(refusal.code(), "needs_password");
        assert!(WizardPlace::default().moved_to(Step::Devices, true).is_ok());
    }

    #[test]
    fn going_back_keeps_the_furthest_step() {
        let ready = WizardPlace::default().moved_to(Step::Ready, true).unwrap();

        assert_eq!(ready, WizardPlace { step: Step::Ready, furthest_step: Step::Ready });
        assert_eq!(
            ready.moved_to(Step::Password, true).unwrap(),
            WizardPlace { step: Step::Password, furthest_step: Step::Ready }
        );
    }
}
