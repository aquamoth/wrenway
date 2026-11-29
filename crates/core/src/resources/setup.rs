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
    /// Whether the admin password is saved, which creates the root account. From then on every
    /// request needs a session.
    pub password_saved: bool,
    /// The furthest step the wizard has been on. Forward goes up to it.
    pub furthest_step: Step,
    /// Whether the appliance is activated: first boot is over, for good. Devices are routed as their
    /// access groups say, the WAN no longer moves by itself, and the wizard is gone.
    pub activated: bool,
    /// The device driving setup, by its id: the one the admin password was saved from. Until
    /// Activate it alone is routed, in Home, with the internet; every other device stays
    /// black-holed. `null` before the password is saved, when it was saved from no device the
    /// appliance can tell, and once the appliance is activated.
    #[schema(required)]
    pub driven_by: Option<DeviceId>,
}
