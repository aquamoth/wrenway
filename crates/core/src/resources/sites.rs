use serde::{Deserialize, Serialize};

use super::Amount;
use crate::state::DeviceId;

/// How long a [`SitesUsed`] covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SitesPeriod {
    Day,
    /// Monday to Sunday.
    Week,
    /// A calendar month.
    Month,
}

/// Which sites a device, or an access group's devices, used in a day, a week or a month, in the
/// appliance's time zone, and for how long.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SitesUsed {
    pub period: SitesPeriod,
    /// The period's first day.
    #[schema(value_type = String, format = Date, example = "2030-01-07")]
    pub from: jiff::civil::Date,
    /// The day after its last.
    #[schema(value_type = String, format = Date, example = "2030-01-14")]
    pub until: jiff::civil::Date,
    /// The appliance's day as it answered.
    #[schema(value_type = String, format = Date, example = "2030-01-10")]
    pub today: jiff::civil::Date,
    /// The first day anything is kept of, of any period: a year ago at most. Null while there is
    /// nothing.
    #[schema(value_type = Option<String>, format = Date, example = "2029-11-20")]
    pub kept_since: Option<jiff::civil::Date>,
    /// Each site that was used for a minute at least on one of its days, the longest used first.
    pub sites: Vec<SiteUsed>,
    /// Everything else together: adverts, servers without a name, and sites used for less.
    pub other: Amount,
}

/// How much one site was used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SiteUsed {
    /// A well-known service's id, such as `youtube`, or a domain, such as `example.com`: only a domain has
    /// a dot.
    #[schema(example = "youtube")]
    pub site: String,
    /// What it is called: a service's name, or the domain itself.
    #[schema(example = "YouTube")]
    pub name: String,
    /// How many minutes it was used; for an access group, each device's together.
    pub minutes: u32,
    pub received_bytes: u64,
    pub sent_bytes: u64,
    /// The service's domains that were used, what carried the most first. Empty for a domain.
    pub domains: Vec<DomainUsed>,
    /// For an access group, each device that used it, the longest first; one forgotten since is left
    /// out. Empty for a device.
    pub devices: Vec<SiteDevice>,
}

/// One of a service's domains, and its part of what the service carried.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct DomainUsed {
    #[schema(example = "googlevideo.com")]
    pub domain: String,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}

/// How much one device used a site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct SiteDevice {
    pub device: DeviceId,
    pub minutes: u32,
    pub received_bytes: u64,
    pub sent_bytes: u64,
}
