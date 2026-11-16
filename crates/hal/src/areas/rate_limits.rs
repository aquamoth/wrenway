use serde::{Deserialize, Serialize};

/// Area: rate limits. How fast the devices of each throttled access group may use the internet, such
/// as Untrusted's throttle. A device in none of `groups` is not limited.
///
/// A throttled group is listed even while it has no devices, so that a device moving between groups
/// changes only who is in which, never the limits themselves.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct RateLimits {
    // The access groups whose devices are throttled, each with its devices and its limit.
    pub groups: Vec<GroupRateLimit>,
}

/// One throttled access group: its devices, and how fast each of them may go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct GroupRateLimit {
    // The group's id, as the core names it, such as "untrusted".
    pub id: String,
    // The hardware addresses of its devices.
    pub devices: Vec<String>,
    // The most each of its devices may receive from the internet, in kilobits per second.
    pub download_kbps: u32,
    // The most each of its devices may send to the internet, in kilobits per second.
    pub upload_kbps: u32,
}
