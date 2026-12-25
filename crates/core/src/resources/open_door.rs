use serde::{Deserialize, Serialize};

use super::Author;
use crate::state::{DeviceId, GroupId};

/// The open door: while it is open, a device nobody has seen before that joins the network goes
/// straight into the access group it is open to, instead of Untrusted. A client opens it while it
/// shows that group's QR code, which is the household's ordinary Wi-Fi code. It closes by itself after
/// five minutes, and only one is open at a time.
///
/// A device the appliance knew before stays in its group. So does one the door let in, once the door
/// is closed: it is a device in that group like any other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct OpenDoor {
    /// Which door it is. Closing it names it, so a client never closes one opened after its own.
    #[schema(example = "1")]
    pub id: String,
    pub spec: OpenDoorSpec,
    pub status: OpenDoorStatus,
}

/// What the door opens to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenDoorSpec {
    /// The access group a new device goes into, by its id: any but `untrusted` and `black_hole`.
    #[schema(value_type = String, example = "visitors")]
    pub group: GroupId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct OpenDoorStatus {
    /// How many seconds are left until it closes by itself, as this is sent.
    #[schema(example = 300)]
    pub seconds_left: u64,
    /// Who opened it, and so who let each device in, as History says.
    pub opened_by: Author,
    /// The devices it let in, by their ids, oldest first. One of them may be in another access group by
    /// now, or forgotten.
    #[schema(value_type = Vec<String>, example = json!(["7"]))]
    pub let_in: Vec<DeviceId>,
}
