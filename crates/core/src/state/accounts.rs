use serde::{Deserialize, Serialize};

use crate::refusal::Refusal;

/// An account's id. This build has only the root account, `root`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(transparent)]
#[schema(value_type = String, example = "root")]
pub struct AccountId(pub String);

impl AccountId {
    /// The root account: the first account, created at first boot, with every right.
    pub fn root() -> Self {
        AccountId("root".into())
    }
}

impl std::fmt::Display for AccountId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What an account may do. This build has only the owner; the manager comes with identity (map 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// May reconfigure everything.
    Owner,
}

/// An account as the state holds it. Its password is kept only as a hash (see
/// [`crate::credentials`]), and no client ever reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub role: Role,
    /// The password's hash, in the PHC string format (`$argon2id$v=19$...`).
    pub password_hash: String,
}

/// The fewest characters a password may have.
pub const MIN_PASSWORD: usize = 12;

/// The most, so that signing in with it always fits what a sign-in may be (`api::sign_ins`).
pub const MAX_PASSWORD: usize = 1024;

/// Whether a password may be used: [`MIN_PASSWORD`] to [`MAX_PASSWORD`] characters, any characters at
/// all. It is taken as typed, spaces included.
pub fn check_password(password: &str) -> Result<(), Refusal> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(Refusal::invalid(
            "password_too_short",
            format!("A password needs at least {MIN_PASSWORD} characters."),
        ));
    }
    if password.chars().count() > MAX_PASSWORD {
        return Err(Refusal::invalid(
            "password_too_long",
            format!("A password can have at most {MAX_PASSWORD} characters."),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_needs_12_characters_counted_as_characters_not_bytes() {
        assert_eq!(check_password("otter-maple").unwrap_err().code(), "password_too_short");
        assert!(check_password("otter-maple1").is_ok());
        assert!(check_password("åäöåäöåäöåäö").is_ok(), "12 characters, 24 bytes");
        assert!(check_password("åäöåäöåäöåä").is_err(), "11 characters, 22 bytes");
        assert!(check_password(&"å".repeat(1024)).is_ok());
        assert_eq!(check_password(&"a".repeat(1025)).unwrap_err().code(), "password_too_long");
    }
}
