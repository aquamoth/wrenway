//! Counting what every device sent and received, and telling it.

use super::*;
use crate::{
    resources::{PortsReading, TrafficHistory, TrafficReading, Usage, UsagePeriod},
    usage::Of,
};

impl Engine {
    /// The history of `of`'s traffic, for a live chart.
    pub fn traffic(&self, _of: &Of) -> Result<TrafficHistory, Error> {
        todo!()
    }

    /// How much `of` used in the `period` that `date` is in: today, unless given.
    pub fn usage(&self, _of: &Of, _period: UsagePeriod, _date: Option<jiff::civil::Date>) -> Result<Usage, Error> {
        todo!()
    }

    /// A page shows a live chart: the traffic is read every second for the next [`WATCH_LASTS`].
    pub fn watch_traffic(&self) {
        todo!()
    }

    /// The latest reading, for the `traffic` topic; `None` until there are two to tell between.
    pub fn traffic_reading(&self) -> Option<TrafficReading> {
        todo!()
    }

    /// Each item of infrastructure's latest, for the `port_traffic` topic.
    pub fn port_readings(&self) -> Vec<PortsReading> {
        todo!()
    }
}
