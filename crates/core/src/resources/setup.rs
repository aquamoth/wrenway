use serde::Serialize;

use crate::state::{DeviceId, Step};

/// First boot: the wizard's place, and what setup has done so far. There is one, so it has no id:
/// its path names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Setup {
    pub spec: SetupSpec,
    pub status: SetupStatus,
}

/// What clients set: the wizard's place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SetupSpec {
    /// The step the wizard shows. It resumes here, after a restart too.
    pub step: Step,
}

/// What the appliance knows about setup. Only the appliance writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SetupStatus {
    /// The steps the wizard has, in its order. The Wi-Fi step (`wifi`) is among them once there is
    /// Wi-Fi to configure (the first access point trusted, out of the Black hole, brings it), and from
    /// then on for good. Your network (`scan`) is not among them on a box with one port, whose LAN side
    /// is its own radio (#278). A step not listed can't be moved to.
    pub steps: Vec<Step>,
    /// Whether the admin password is saved, which creates the root account. From then on every
    /// request needs a session.
    pub password_saved: bool,
    /// The furthest step the wizard has been on. Forward goes up to it.
    pub furthest_step: Step,
    /// Whether the appliance is activated: first boot is over, for good. Devices are routed as their
    /// access groups say, the WAN no longer moves by itself, and the wizard is gone.
    pub activated: bool,
    /// The device driving setup, by its id: the one that opened setup while nobody drove it, took it
    /// over (`POST /api/v1/setup/takeover`) or saved the admin password, whichever came last. Once
    /// the password is saved and until Activate it alone is routed, in Home, with the internet;
    /// every other device stays in the setup group, which reaches only the appliance. `null` while nobody drives setup (it was last taken
    /// from no device the appliance can tell, or by nobody yet), and once the appliance is activated.
    #[schema(required)]
    pub driven_by: Option<DeviceId>,
    /// Whether the device the request (or the live socket) comes from is the one driving setup.
    pub driven_by_this_device: bool,
}

impl Setup {
    /// Setup as `caller`, the device a request comes from (if the appliance can tell), sees it.
    pub fn seen_by(mut self, caller: Option<&DeviceId>) -> Self {
        self.status.driven_by_this_device = caller.is_some() && self.status.driven_by.as_ref() == caller;
        self
    }
}
