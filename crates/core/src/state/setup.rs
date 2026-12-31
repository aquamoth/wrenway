use serde::{Deserialize, Serialize};

use super::State;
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
    /// The welcome: set the router up, or restore a configuration file. A fresh appliance starts here.
    #[default]
    Welcome,
    /// The check: is there internet, and which port is the WAN. It needs no password.
    Check,
    /// The admin password: the root account.
    Password,
    /// The switches and access points heard so far (#168: there is no scan; the id stays `scan`). The
    /// wizard has it only on a box with a port for its LAN side (see [`steps`]).
    Scan,
    /// The household's Wi-Fi: its name and password. The wizard has it only once there is Wi-Fi to
    /// configure (see [`steps`]), and from then on for good.
    Wifi,
    /// Every device the appliance knows, each renamed and placed in its access group.
    Devices,
    /// What was set, before Activate.
    Ready,
}

impl Step {
    /// Every step there is, in the wizard's order.
    const ALL: [Step; 7] =
        [Step::Welcome, Step::Check, Step::Password, Step::Scan, Step::Wifi, Step::Devices, Step::Ready];
}

/// The steps the wizard has now, in its order: every one, but the Wi-Fi only once the appliance has
/// Wi-Fi to configure, and Your network only when the box has a port for its LAN side (`lan_ports`).
///
/// The Wi-Fi is there once it exists in the state, which the box's own radio or the first trusted
/// access point brings in; it stays when the access point goes to the Black hole, when the owner goes
/// back, and after a restart, so a step that has appeared never vanishes.
///
/// A box with one port has none (#278): its port is the internet's, and its LAN side is its own
/// radio, so no switch or access point can be found there.
pub fn steps(state: &State, lan_ports: bool) -> Vec<Step> {
    Step::ALL
        .into_iter()
        .filter(|step| *step != Step::Wifi || state.wifi.is_some())
        .filter(|step| *step != Step::Scan || lan_ports)
        .collect()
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
    /// the password is saved, not the Wi-Fi step before the wizard has it, and not Your network on a
    /// box without ports for its LAN side (see [`steps`]). The furthest step only ever grows.
    pub fn moved_to(self, step: Step, state: &State, lan_ports: bool) -> Result<WizardPlace, Refusal> {
        if step > Step::Password && !state.password_saved() {
            return Err(Refusal::invalid("needs_password", "The admin password comes first: save it to go on."));
        }
        if step == Step::Wifi && state.wifi.is_none() {
            return Err(Refusal::invalid(
                "no_wifi",
                "There is no Wi-Fi to set up yet: the Wi-Fi step comes once an access point is trusted.",
            ));
        }
        if step == Step::Scan && !lan_ports {
            return Err(Refusal::invalid(
                "no_lan_ports",
                "This box has one port, the internet's: there are no switches or access points to find.",
            ));
        }
        Ok(WizardPlace { step, furthest_step: self.furthest_step.max(step) })
    }

    /// The wizard started again, as on a device that took setup over: at the check, past the welcome,
    /// whose choice was made already (setting up, not restoring), with Forward still reaching as far as
    /// it went.
    pub fn started_again(self) -> WizardPlace {
        WizardPlace { step: Step::Check, furthest_step: self.furthest_step.max(Step::Check) }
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

/// Whether the appliance can be activated now. Activate needs only the admin password, so that
/// routing starts when the owner says so: no internet, no WAN, no step of the wizard. It runs once.
pub fn check_activate(state: &State) -> Result<(), Refusal> {
    if !state.password_saved() {
        return Err(Refusal::invalid("needs_password", "Activate needs the admin password: save it first."));
    }
    if state.activated {
        return Err(Refusal::conflict("activated", "The appliance is activated already: Activate runs once."));
    }
    Ok(())
}

/// Whether the wizard may still move: not once the appliance is activated. First boot is over then,
/// for good; only a factory reset starts it again.
pub fn check_wizard_open(state: &State) -> Result<(), Refusal> {
    if state.activated {
        return Err(Refusal::invalid("activated", "The appliance is activated: first boot is over."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        refusal::RefusalKind,
        state::{Account, AccountId, Role, WifiSpec},
    };

    fn root() -> Account {
        Account { role: Role::Owner, password_hash: "$argon2id$v=19$not-a-real-hash".into() }
    }

    /// The state once the admin password is saved.
    fn saved() -> State {
        State { accounts: [(AccountId::root(), root())].into(), ..State::default() }
    }

    /// [`saved`], with the household's Wi-Fi.
    fn with_wifi() -> State {
        let wifi = WifiSpec {
            name: "Copper Den".into(),
            password: "otter-maple-canyon-ember-4172".into(),
            country: None,
            on_screen: true,
            on_router: true,
        };
        State { wifi: Some(wifi), ..saved() }
    }

    #[test]
    fn without_wifi_to_configure_the_wizard_has_no_wifi_step_and_with_it_the_step_is_between_scan_and_devices() {
        use Step::*;
        assert_eq!(steps(&saved(), true), [Welcome, Check, Password, Scan, Devices, Ready]);
        assert_eq!(steps(&with_wifi(), true), [Welcome, Check, Password, Scan, Wifi, Devices, Ready]);
    }

    #[test]
    fn a_box_with_one_port_has_no_your_network_step_and_the_wizard_never_goes_there() {
        use Step::*;
        assert_eq!(steps(&with_wifi(), false), [Welcome, Check, Password, Wifi, Devices, Ready]);

        let refusal = WizardPlace::default().moved_to(Scan, &with_wifi(), false).unwrap_err();
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_lan_ports"));
        let on = WizardPlace::default().moved_to(Wifi, &with_wifi(), false).unwrap();
        assert_eq!(on, WizardPlace { step: Wifi, furthest_step: Wifi }, "the Wi-Fi follows the password");
    }

    #[test]
    fn the_wizard_goes_to_the_wifi_step_only_once_it_has_one() {
        let refusal = WizardPlace::default().moved_to(Step::Wifi, &saved(), true).unwrap_err();
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "no_wifi"));
        assert_eq!(
            refusal.message(),
            "There is no Wi-Fi to set up yet: the Wi-Fi step comes once an access point is trusted."
        );

        let on = WizardPlace::default().moved_to(Step::Wifi, &with_wifi(), true).unwrap();
        assert_eq!(on, WizardPlace { step: Step::Wifi, furthest_step: Step::Wifi });
        let refusal = WizardPlace::default().moved_to(Step::Wifi, &State { accounts: [].into(), ..with_wifi() }, true);
        assert_eq!(refusal.unwrap_err().code(), "needs_password", "it comes after the password too");
    }

    #[test]
    fn a_fresh_wizard_is_at_its_first_step_the_welcome() {
        assert_eq!(WizardPlace::default(), WizardPlace { step: Step::Welcome, furthest_step: Step::Welcome });
    }

    #[test]
    fn started_again_the_wizard_is_at_the_check_past_the_welcome_and_forward_reaches_as_far_as_it_went() {
        let at_devices = WizardPlace { step: Step::Devices, furthest_step: Step::Ready };
        let fresh = WizardPlace::default();

        assert_eq!(at_devices.started_again(), WizardPlace { step: Step::Check, furthest_step: Step::Ready });
        assert_eq!(fresh.started_again(), WizardPlace { step: Step::Check, furthest_step: Step::Check });
    }

    #[test]
    fn no_step_after_the_password_before_it_is_saved() {
        let refusal = WizardPlace::default().moved_to(Step::Ready, &State::default(), true).unwrap_err();

        assert_eq!(refusal.code(), "needs_password");
        assert!(WizardPlace::default().moved_to(Step::Password, &State::default(), true).is_ok());
        assert!(WizardPlace::default().moved_to(Step::Check, &State::default(), true).is_ok());
    }

    #[test]
    fn activate_needs_only_the_admin_password() {
        let fresh = State::default();
        let password_saved = State { accounts: [(AccountId::root(), root())].into(), ..State::default() };

        let refusal = check_activate(&fresh).unwrap_err();
        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "needs_password"));
        assert_eq!(refusal.message(), "Activate needs the admin password: save it first.");
        assert_eq!(check_activate(&password_saved), Ok(()), "no WAN, no internet, no device needed");
    }

    #[test]
    fn activate_runs_once() {
        let activated = State { accounts: [(AccountId::root(), root())].into(), activated: true, ..State::default() };

        let refusal = check_activate(&activated).unwrap_err();

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Conflict, "activated"));
    }

    #[test]
    fn the_wizard_is_gone_once_the_appliance_is_activated() {
        assert_eq!(check_wizard_open(&State::default()), Ok(()));

        let refusal = check_wizard_open(&State { activated: true, ..State::default() }).unwrap_err();

        assert_eq!((refusal.kind, refusal.code()), (RefusalKind::Invalid, "activated"));
        assert_eq!(refusal.message(), "The appliance is activated: first boot is over.");
    }

    #[test]
    fn the_scan_comes_after_the_password_and_before_the_devices_and_needs_the_password() {
        assert!(Step::Password < Step::Scan && Step::Scan < Step::Devices);

        let refusal = WizardPlace::default().moved_to(Step::Scan, &State::default(), true).unwrap_err();
        assert_eq!(refusal.code(), "needs_password");
        assert!(WizardPlace::default().moved_to(Step::Scan, &saved(), true).is_ok());
    }

    #[test]
    fn the_devices_step_comes_after_the_password_and_before_ready_and_needs_the_password() {
        assert!(Step::Password < Step::Devices && Step::Devices < Step::Ready);

        let refusal = WizardPlace::default().moved_to(Step::Devices, &State::default(), true).unwrap_err();
        assert_eq!(refusal.code(), "needs_password");
        assert!(WizardPlace::default().moved_to(Step::Devices, &saved(), true).is_ok());
    }

    #[test]
    fn started_again_the_wizard_is_at_its_first_step_and_keeps_the_furthest() {
        let ready = WizardPlace { step: Step::Devices, furthest_step: Step::Ready };

        assert_eq!(ready.started_again(), WizardPlace { step: Step::Check, furthest_step: Step::Ready });
    }

    #[test]
    fn going_back_keeps_the_furthest_step() {
        let ready = WizardPlace::default().moved_to(Step::Ready, &saved(), true).unwrap();

        assert_eq!(ready, WizardPlace { step: Step::Ready, furthest_step: Step::Ready });
        assert_eq!(
            ready.moved_to(Step::Password, &saved(), true).unwrap(),
            WizardPlace { step: Step::Password, furthest_step: Step::Ready }
        );
    }
}
