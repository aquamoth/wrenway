//! The REST resources as clients see them: an `id`, the `spec` people set and the `status` the
//! appliance observes and derives. [`crate::derive`] builds them; the API and the live updates
//! send them. One file per resource.

mod accounts;
mod anomalies;
mod changesets;
mod devices;
mod floor_plans;
mod groups;
mod icons;
mod infrastructure;
mod jobs;
mod links;
mod open_door;
mod plugins;
mod reserved_addresses;
mod revisions;
mod schedules;
mod setup;
mod sites;
mod speed_tests;
mod system;
mod traffic;
mod wans;
mod wifi;

pub use accounts::{Account, AccountSpec, AccountStatus};
pub use anomalies::{Anomaly, AnomalyKind, AnomalySpec, AnomalySpecPatch, AnomalyStatus};
pub use changesets::{
    ACTIVATE_WITHIN, AppliedChangeset, AppliedStatus, CONFIRM_WITHIN, ChangesetSpec, ConfirmWindow,
    ConfirmWindowStatus, Difference, Preview, PreviewStatus, RevertNotice, RevertNoticeStatus, Warning,
};
pub use devices::{AttachmentPoint, Device, DeviceStatus, Lockout, Moving};
pub use floor_plans::{
    Band, FloorPlan, FloorPlanImage, FloorPlans, FloorPlansSpec, FloorPlansSpecPatch, FloorPlansStatus, HeardBy,
    MeasuredSignal, Measurement, Measuring, MeasuringPlace, MeasuringTrouble, Place, PlacedItem, Spot,
};
pub use groups::{Access, Group, GroupStatus};
pub use icons::{UploadedIcon, UploadedIconStatus};
pub use infrastructure::{
    Adoption, AdoptionState, Check, CheckFailure, CheckReason, DeviceUpgrade, HandSetup, Infrastructure,
    InfrastructureStatus, MacAuthentication, NewerFirmware, Port, PortRole, PortsStatus, RadioStatus, Spec as ItemSpec,
    WifiCapabilities, WifiFeatureSupport,
};
pub use jobs::{InstallPhase, Job, JobId, JobKind, JobState, JobStatus, JobStep, Progress};
pub use links::{ItemPort, Link, LinkSource, LinkStatus, Separation};
pub use open_door::{OpenDoor, OpenDoorSpec, OpenDoorStatus};
pub use plugins::{
    Plugin, PluginFilter, PluginFilterStage, PluginHealth, PluginLink, PluginOffers, PluginOption, PluginSays,
    PluginSetting, PluginSettingKind, PluginSpec, PluginStage, PluginStatus, PluginStep, PluginSuccessor, PluginUndone,
    PluginUndoneWhy, PluginWait,
};
pub use reserved_addresses::{ReservedAddress, ReservedAddressStatus};
pub use revisions::{Author, REVISIONS_PER_PAGE, Revision, RevisionId, RevisionStatus, Via};
pub use schedules::{Block, Moment, Schedule, ScheduleOverride, ScheduleStatus};
pub use setup::{Setup, SetupSpec, SetupStatus};
pub use sites::{DomainUsed, SiteDevice, SiteUsed, SitesPeriod, SitesUsed};
pub use speed_tests::{
    INTERNET, SPEED_SERVER, SpeedResult, SpeedRun, SpeedTest, SpeedTestCannot, SpeedTestPhase, SpeedTestStatus,
};
pub use system::{
    CardProblem, Compared, FileRefusal, Firmware, FirmwareStatus, InstallDisk, OldAddress, OldAddressStatus, OtherSlot,
    OtherState, Recovery, RecoveryStatus, Release, Releases, System, SystemStatus, TimeZone, TimeZoneStatus,
    UpgradeFile,
};
pub use traffic::{
    Amount, DeviceBytes, GroupBytes, PortBytes, PortsReading, TrafficHistory, TrafficReading, TrafficSeries, Usage,
    UsageBar, UsagePart, UsagePeriod, UsualAmount, UsualWeek,
};
pub use wans::{
    HeldAddress, LineUsage, MobileInternet, VlanServer, Wan, WanId, WanLease, WanSpec, WanStatus, WanUsage,
};
pub use wifi::{BuiltInRadio, Wifi, WifiStatus};
