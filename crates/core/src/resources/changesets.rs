use serde::{Deserialize, Serialize};

use super::{
    Anomaly, Device, Group, Infrastructure, Link, Moment, Plugin, ReservedAddress, Revision, RevisionId, Schedule, Wan,
    WanId, Wifi,
};
use crate::{
    changeset::Operation,
    state::{DeviceId, FirmwareSpec, GroupId, InfrastructureId, PluginId, ScheduleId, TimeZoneSpec},
};

/// The time allowed for confirmation after each change.
pub const CONFIRM_WITHIN: jiff::SignedDuration = jiff::SignedDuration::from_secs(90);

/// The time allowed to confirm Activate over the box's own Wi-Fi: the phone that activated joins the
/// household Wi-Fi by hand, in its settings, before it can confirm (#315, the owner's call, after a
/// real board left 40 seconds of the 90 to someone quick).
pub const ACTIVATE_WITHIN: jiff::SignedDuration = jiff::SignedDuration::from_secs(390);

fn confirm_seconds() -> i64 {
    CONFIRM_WITHIN.as_secs()
}

/// The confirm window: a risky change was applied at once, and it reverts unless the client that
/// made it confirms before the deadline. Every change made while it is open joins it, risky or not,
/// and restarts the 90 seconds: they are confirmed or reverted together. While it is open, every
/// client shows a warning. There is at most one at a time.
///
/// It has no `spec`: nobody sets it, a risky change opens it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ConfirmWindow {
    /// The window's id: the id of the first revision in it. A confirm names it, so that it never
    /// confirms another window than the one its client saw.
    pub id: RevisionId,
    pub status: ConfirmWindowStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct ConfirmWindowStatus {
    /// Time allowed for confirmation after the latest change, in seconds.
    pub confirm_seconds: i64,
    /// The revisions pending in it, oldest first: applied, and reverted together unless confirmed.
    pub revisions: Vec<Revision>,
    /// The revision a revert returns to: the last one confirmed.
    pub reverts_to: RevisionId,
    /// When every change in it reverts unless it is confirmed, by the appliance's clock: 90 seconds
    /// after the latest of them was made.
    pub deadline: Moment,
}

/// The revert notice: the latest confirm window that reverted because nobody confirmed it in time,
/// kept until someone dismisses it, so that every client shows it, after a restart of the core too.
/// A newer revert takes its place.
///
/// It has no `spec`: nobody sets it, a revert leaves it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RevertNotice {
    pub status: RevertNoticeStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct RevertNoticeStatus {
    /// Time allowed for confirmation when the window reverted. Older notices omit it.
    #[serde(default = "confirm_seconds")]
    #[schema(required = true)]
    pub confirm_seconds: i64,
    /// What was reverted: the History summary of each change in the window, oldest first, joined
    /// with commas.
    #[schema(example = "Restored a configuration")]
    pub summary: String,
    /// When it reverted, by the appliance's clock.
    pub reverted_at: jiff::Timestamp,
    /// What the box's own radio refused, when it didn't take the household's Wi-Fi as the window
    /// reverted (#273): why nobody could confirm it over that Wi-Fi. Null otherwise, and in older
    /// notices.
    #[serde(default)]
    #[schema(required = true)]
    pub wifi_refused: Option<String>,
}

/// A changeset: several operations, made in order, all or none, and saved as one revision. A
/// single write is a changeset with one operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangesetSpec {
    /// What to change, in order: each operation works on what the ones before it left.
    pub operations: Vec<Operation>,
    /// The revision it was previewed against, which a preview fills in: applying it is then refused
    /// with 409 `changed_since_preview` when anything it touches has changed since. Left out, or
    /// null, it applies to whatever the appliance has now. (Null before Activate, when there are no
    /// revisions yet.)
    #[serde(default)]
    pub base: Option<RevisionId>,
}

/// A changeset that was applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AppliedChangeset {
    pub spec: ChangesetSpec,
    pub status: AppliedStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AppliedStatus {
    /// The revision it made: one, for all of its operations. Null when it changed nothing, and
    /// before Activate, when nothing is a revision.
    pub revision: Option<Revision>,
    /// The confirm window it is pending in: the one it opened, when it is risky, or the one that was
    /// open already, which it joined. Every change in it reverts at the window's `deadline` unless a
    /// client confirms it (`POST /changesets/pending/confirm`). Null when it isn't pending.
    pub pending: Option<ConfirmWindow>,
}

/// A preview: what applying a changeset would do now, worked out without saving anything. Its `spec`
/// is the changeset with `base` filled in, ready to apply as it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Preview {
    pub spec: ChangesetSpec,
    pub status: PreviewStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PreviewStatus {
    /// What its revision would say it did; null when it changes nothing.
    pub summary: Option<String>,
    /// Every device, access group, WAN, schedule, reserved address, switch and access point, the Wi-Fi, every link and plugin,
    /// that it would change, as clients would see it before and after: what people set, and what the
    /// appliance works out from it, such as an access group's next block once a schedule covers it.
    pub diff: Vec<Difference>,
    /// Why it is risky, one warning per reason: it may cut the caller's own management access
    /// (`cuts_your_management_access`), it moves the caller's own device to another access group
    /// (`moves_your_device`), it changes the WAN (`wan`), it changes an access group's management
    /// access (`management_access`) or the VLAN ID of one with it (`group_vlan`), it moves a switch or
    /// an access point into the Black hole (`black_hole_infrastructure`), or it untrusts one
    /// (`untrust_infrastructure`). Empty when it is not risky.
    pub warnings: Vec<Warning>,
    /// Whether it is a risky change by itself: applied, it opens the confirm window (or joins the one
    /// open), and it reverts 90 seconds later by the appliance's clock unless the client confirms it.
    pub risky: bool,
    /// The confirm window open now, which it would join when applied, risky or not: it would then be
    /// confirmed or reverted together with the changes already in it, and restart its 90 seconds.
    /// Null while none is open, and when it changes nothing.
    pub joins: Option<ConfirmWindow>,
}

/// One item a changeset would change, before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
#[serde(tag = "resource", rename_all = "snake_case")]
pub enum Difference {
    /// A device: changed, or forgotten (`after` is null).
    Devices {
        #[schema(value_type = String)]
        id: DeviceId,
        before: Option<Device>,
        after: Option<Device>,
    },
    /// An access group: created (`before` is null), changed, or deleted (`after` is null).
    Groups {
        #[schema(value_type = String)]
        id: GroupId,
        before: Option<Group>,
        after: Option<Group>,
    },
    Wans {
        #[schema(value_type = String)]
        id: WanId,
        before: Wan,
        after: Wan,
    },
    /// A schedule: created (`before` is null), changed, or deleted (`after` is null).
    Schedules {
        #[schema(value_type = String)]
        id: ScheduleId,
        before: Option<Schedule>,
        after: Option<Schedule>,
    },
    /// A reserved address: reserved (`before` is null), changed, or no longer reserved (`after` is null).
    ReservedAddresses { id: String, before: Option<ReservedAddress>, after: Option<ReservedAddress> },
    /// An item of infrastructure: a switch or an access point changed or forgotten (`after` is null), or
    /// an inferred switch the change brings (`before` is null), changes or takes away.
    Infrastructure {
        #[schema(value_type = String)]
        id: InfrastructureId,
        before: Option<Infrastructure>,
        after: Option<Infrastructure>,
    },
    /// The household's Wi-Fi, which has no id: brought in by the first trusted access point (`before`
    /// is null), changed, or gone again with a rollback (`after` is null).
    Wifi { before: Option<Wifi>, after: Option<Wifi> },
    /// A link, by its id: one the change brings (`before` is null), as a switch trusted brings its own,
    /// changes, or takes away (`after` is null), as a switch moved to the Black hole takes its own.
    Links { id: String, before: Option<Link>, after: Option<Link> },
    /// An anomaly, by its id: one the change brings, changes (accepted, say), or takes away.
    Anomalies { id: String, before: Option<Anomaly>, after: Option<Anomaly> },
    /// A plugin: installed, changed or removed. One removed is on offer again (`after` is null when it
    /// isn't).
    Plugins {
        #[schema(value_type = String)]
        id: PluginId,
        before: Option<Plugin>,
        after: Option<Plugin>,
    },
    /// Which releases the router follows, and whether and when it updates itself.
    Firmware { before: FirmwareSpec, after: FirmwareSpec },
    /// The time zone the appliance tells the time of day in.
    TimeZone { before: TimeZoneSpec, after: TimeZoneSpec },
}

/// A reason a change is risky: something it may cut off from the appliance's management.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Warning {
    /// A stable code, such as `cuts_your_management_access`.
    #[schema(example = "management_access")]
    pub code: String,
    #[schema(
        example = "Turns off management access for access group \"Home\": its devices would no longer reach this appliance's web UI and API."
    )]
    pub message: String,
}
