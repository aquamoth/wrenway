use serde::Serialize;

use crate::state::{AccountId, Role};

/// Someone who signs in to the appliance. This build has only the root account, the owner's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct Account {
    pub id: AccountId,
    pub spec: AccountSpec,
    pub status: AccountStatus,
}

/// What people set for an account. Its password is set too, but never read back: the appliance
/// keeps only a hash of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AccountSpec {
    pub role: Role,
}

/// What the appliance knows about an account. Nothing yet: its sessions come with the list of
/// signed-in devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, utoipa::ToSchema)]
pub struct AccountStatus {}
