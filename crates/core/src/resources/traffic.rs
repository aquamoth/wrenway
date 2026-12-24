use serde::{Deserialize, Serialize};

use super::Moment;
use crate::state::{DeviceId, GroupId, InfrastructureId};

/// Traffic over time, for a live chart: how much was sent and received in each slice of time, from
/// the first the appliance counted until `now`. Slices are short lately and longer the older they
/// are: seconds, then minutes, hours and days. They come in columns, which keeps a year small: entry
/// `n` of `starts`, `seconds` and every list of each of `series` is of slice `n`. Oldest first, none
/// overlapping; nothing was counted between two that leave a gap.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct TrafficHistory {
    /// The appliance's clock as it answered, in seconds since 1970 (UTC).
    pub now: f64,
    /// When each slice starts, in seconds since 1970 (UTC).
    pub starts: Vec<f64>,
    /// How long each slice is, in seconds.
    pub seconds: Vec<f64>,
    /// What was counted: the whole home has one series for each access group that sent or received
    /// anything, in the order the groups are offered; a device, a group and a port have one, even
    /// when it is all naught.
    pub series: Vec<TrafficSeries>,
}

/// One line of a [`TrafficHistory`], each list as long as its `starts`.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct TrafficSeries {
    /// Which access group's it is, in the whole home's history: `infrastructure` for the switches and
    /// access points themselves, null for the groups since deleted, together. Null in every other.
    pub group: Option<GroupId>,
    /// Bytes received from the internet; on a port, bytes the port received.
    pub received_bytes: Vec<u64>,
    /// Bytes sent to the internet; on a port, bytes the port sent.
    pub sent_bytes: Vec<u64>,
    /// The highest speed received at within each slice, in bits per second, by readings 10 seconds
    /// apart (closer lately, while a page watches).
    pub peak_received_bps: Vec<u64>,
    /// The highest speed sent at, likewise.
    pub peak_sent_bps: Vec<u64>,
}

/// What everything sent to and received from the internet since the reading before: the `traffic`
/// topic's one item. Every 10 seconds, and every second while a page watches (`POST
/// /api/v1/traffic/watch`).
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct TrafficReading {
    /// When it was read, in seconds since 1970 (UTC), by the appliance's clock.
    pub at: f64,
    /// How long before that the reading before was.
    pub seconds: f64,
    /// Each access group that sent or received anything since; one left out did neither.
    pub groups: Vec<GroupBytes>,
    /// Each device that did, likewise.
    pub devices: Vec<DeviceBytes>,
}

/// One access group's part of a [`TrafficReading`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct GroupBytes {
    /// The access group; `infrastructure` for the switches and access points themselves, null for the
    /// groups since deleted, together.
    pub group: Option<GroupId>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// One device's part of a [`TrafficReading`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct DeviceBytes {
    pub device: DeviceId,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// What the ports of one item of infrastructure carried between its last two readings: an item of the
/// `port_traffic` topic, sent again with every reading. The appliance's own ports are read as
/// [`TrafficReading`] is; a switch's or an access point's every few minutes, and every 3 seconds while
/// a page watches it (`POST /api/v1/infrastructure/{id}/watch`).
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct PortsReading {
    /// The item of infrastructure: `appliance`, or a switch's or an access point's id.
    pub id: InfrastructureId,
    /// When it was read, in seconds since 1970 (UTC), by the appliance's clock.
    pub at: f64,
    /// How long before that the reading before was.
    pub seconds: f64,
    /// Each port both readings told counters of.
    pub ports: Vec<PortBytes>,
}

/// One port's part of a [`PortsReading`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct PortBytes {
    pub port: u32,
    /// Bytes the port received: what came in from the far end.
    pub received_bytes: u64,
    /// Bytes the port sent.
    pub sent_bytes: u64,
}

/// How long a [`Usage`] covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UsagePeriod {
    /// A day, in hours.
    Day,
    /// A calendar month, in days.
    Month,
    /// A calendar year, in months.
    Year,
}

/// How much was sent to and received from the internet in a day, a month or a year, in the
/// appliance's time zone, and what a usual week there is.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct Usage {
    pub period: UsagePeriod,
    /// The period's first day.
    #[schema(value_type = String, format = Date, example = "2030-01-01")]
    pub from: jiff::civil::Date,
    /// The day after its last.
    #[schema(value_type = String, format = Date, example = "2030-02-01")]
    pub until: jiff::civil::Date,
    /// Whether the period is still going on.
    pub so_far: bool,
    /// The day the counting started: nothing is known from before. Null while nothing is counted yet.
    #[schema(value_type = Option<String>, format = Date, example = "2029-11-20")]
    pub counted_since: Option<jiff::civil::Date>,
    /// Everything in the period.
    pub total: Amount,
    /// The same of the period before, up to the same point while this one is still going on (the same
    /// number of days and hours in). Null when the counting started later than that period did.
    pub before: Option<Amount>,
    /// The period in its hours, days or months, each one that has started, in order.
    pub bars: Vec<UsageBar>,
    /// What a usual week is.
    pub usual_week: UsualWeek,
}

/// An amount of traffic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Amount {
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// One hour, day or month of a [`Usage`].
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct UsageBar {
    pub from: Moment,
    pub until: Moment,
    /// Each access group's part, in the order the groups are offered, those that used nothing left
    /// out; for a device or a group, one at most.
    pub parts: Vec<UsagePart>,
    /// The highest speed received at, in bits per second, by readings 10 seconds apart.
    pub peak_received_bps: u64,
    /// The highest speed sent at, likewise.
    pub peak_sent_bps: u64,
}

/// One access group's part of a [`UsageBar`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct UsagePart {
    /// The access group, in the whole home's usage: `infrastructure` for the switches and access
    /// points themselves, null for the groups since deleted, together. Null in a device's or a group's.
    pub group: Option<GroupId>,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// What a usual week is, by the medians over a month (the day's own, for a day) or a year: the middle
/// one of its Mondays at 20 o'clock, say, so that a single big download is no habit. Only whole hours
/// and whole days that have been counted take part.
#[derive(Debug, Clone, PartialEq, Serialize, utoipa::ToSchema)]
pub struct UsualWeek {
    /// The first day of the month or year it is taken from.
    #[schema(value_type = String, format = Date, example = "2030-01-01")]
    pub from: jiff::civil::Date,
    /// The day after its last.
    #[schema(value_type = String, format = Date, example = "2030-02-01")]
    pub until: jiff::civil::Date,
    /// For each day of the week, Monday first, its 24 hours. Null for an hour not counted yet.
    pub hours: Vec<Vec<Option<UsualAmount>>>,
    /// Each hour of a day, whichever the day.
    pub by_hour: Vec<Option<UsualAmount>>,
    /// Each whole day of the week, Monday first.
    pub by_weekday: Vec<Option<UsualAmount>>,
}

/// A usual amount: the median of what was received, of what was sent, and of both together, each on
/// its own, so the first two need not add up to the third.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct UsualAmount {
    pub received_bytes: u64,
    pub sent_bytes: u64,
    pub total_bytes: u64,
}
