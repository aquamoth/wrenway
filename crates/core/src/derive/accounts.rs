use crate::{
    resources::{Account, AccountSpec, AccountStatus},
    state::{self, AccountId},
};

/// An account as clients see it: never its password's hash.
pub fn account(id: &AccountId, account: &state::Account) -> Account {
    Account { id: id.clone(), spec: AccountSpec { role: account.role }, status: AccountStatus {} }
}
