use serde::{Deserialize, Serialize};

/// An access group's id: a short, stable string of the appliance's own, such as `untrusted`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "untrusted")]
pub struct GroupId(pub String);

impl GroupId {
    /// Untrusted: where a device lands when the appliance doesn't recognise it.
    pub fn untrusted() -> Self {
        GroupId("untrusted".into())
    }
}
