use serde::{Deserialize, Serialize};

/// An item of infrastructure's id: the appliance's own, never a hardware address. It never changes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "1")]
pub struct InfrastructureId(pub String);

impl std::fmt::Display for InfrastructureId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What an item of infrastructure is. (The appliance itself will be one too.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum InfrastructureKind {
    Switch,
    AccessPoint,
}

impl InfrastructureKind {
    /// How the store writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            InfrastructureKind::Switch => "switch",
            InfrastructureKind::AccessPoint => "access_point",
        }
    }

    /// The kind the store wrote as `text`.
    pub fn parse(text: &str) -> Option<InfrastructureKind> {
        match text {
            "switch" => Some(InfrastructureKind::Switch),
            "access_point" => Some(InfrastructureKind::AccessPoint),
            _ => None,
        }
    }
}

/// What people set for a switch or an access point. Nobody sets anything for one yet: every item
/// has the spec the scan gave it (see [`crate::derive::infrastructure`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
pub struct InfrastructureSpec {
    /// What it is, as the scan told it from what it answered.
    pub kind: InfrastructureKind,
    /// The name people know it by: the name it gave for itself, until people name it.
    #[schema(example = "Hall switch")]
    pub name: String,
}
