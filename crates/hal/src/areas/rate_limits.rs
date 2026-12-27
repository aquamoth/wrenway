use serde::{Deserialize, Serialize};

/// Area: rate limits. How fast the devices of each limited access group may use the internet:
/// Untrusted's throttle, and the download and upload limits the owner gave a group (#472, #454). A device in none of
/// `groups` is not limited.
///
/// A limited group is listed even while it has no devices, so that a device moving between groups
/// changes only who is in which, never the limits themselves.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct RateLimits {
    // The access groups whose devices are limited, each with its devices and its limit.
    pub groups: Vec<GroupRateLimit>,
}

/// One limited access group: its devices, and how fast each of them may go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, zlink::introspect::CustomType)]
pub struct GroupRateLimit {
    // The group's id, as the core names it, such as "untrusted".
    pub id: String,
    // The hardware addresses of its devices.
    pub devices: Vec<String>,
    // The most each of its devices may receive from the internet, in kilobits per second: 1 or
    // more, or none when that isn't limited. What limits it never slows what the device sends: the bare
    // acknowledgements of an upload aren't held to it.
    pub download_kbps: Option<u32>,
    // The most each of its devices may send to the internet, in kilobits per second: 1 or
    // more, or none when that isn't limited. What limits it never slows what the device receives: the
    // bare acknowledgements of a download aren't held to it.
    pub upload_kbps: Option<u32>,
}
