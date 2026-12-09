//! Passwords and session tokens: how the core keeps them, so that a copy of the store gives
//! nobody a way in.
//!
//! **Passwords** are hashed with Argon2id, the password hash OWASP recommends first. It is slow on
//! purpose and needs memory (19 MiB per guess here), so each guess at a password costs an attacker
//! about as much as a sign-in costs the appliance, and graphics cards gain little. Each hash gets a
//! random salt from the OS, so the same password never hashes the same twice. The hash is stored
//! as a PHC string (`$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>`), which carries its own
//! settings, so they can be raised later and old hashes still check.
//!
//! **Session tokens** are 32 random bytes from the OS. A token is already impossible to guess,
//! so a fast hash (SHA-256) is enough to keep it: the store holds only the hash, and the browser
//! holds the token.
//!
//! Hashing a password takes tens of milliseconds of CPU, so callers run it with
//! `tokio::task::spawn_blocking`, off the threads that serve requests.

use argon2::{Algorithm, Argon2, Params, Version, password_hash::PasswordHasher, password_hash::PasswordVerifier};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};

/// OWASP's recommended settings for Argon2id: 19 MiB of memory, 2 passes, 1 lane.
fn argon2() -> Argon2<'static> {
    let params = Params::new(19 * 1024, 2, 1, None).expect("valid Argon2 settings");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// `password`'s hash, with a new random salt, as a PHC string.
pub fn hash_password(password: &str) -> String {
    argon2().hash_password(password.as_bytes()).expect("Argon2 hashes any password").to_string()
}

/// Whether `password` is the one `hash` was made from. A hash that doesn't read is no match.
pub fn password_matches(password: &str, hash: &str) -> bool {
    argon2().verify_password(password.as_bytes(), hash).is_ok()
}

/// A new session: the token for the browser's cookie, and its hash for the store.
pub fn new_session() -> (String, String) {
    let mut bytes = [0u8; 32];
    SystemRandom::new().fill(&mut bytes).expect("the OS gives random bytes");
    let token = hex(&bytes);
    let hash = token_hash(&token);
    (token, hash)
}

/// The hash the store keeps for a session token.
pub fn token_hash(token: &str) -> String {
    hex(digest(&SHA256, token.as_bytes()).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_matches_its_hash_and_no_other_password_does() {
        let hash = hash_password("otter-maple-canyon-ember-417");

        assert!(hash.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{hash}");
        assert!(!hash.contains("otter"), "the hash doesn't hold the password");
        assert!(password_matches("otter-maple-canyon-ember-417", &hash));
        assert!(!password_matches("otter-maple-canyon-ember-418", &hash));
        assert!(!password_matches("otter-maple-canyon-ember-417", "not a hash"));
    }

    #[test]
    fn the_same_password_never_hashes_the_same_twice() {
        assert_ne!(hash_password("otter-maple-canyon-ember-417"), hash_password("otter-maple-canyon-ember-417"));
    }

    #[test]
    fn each_session_has_a_token_of_its_own_and_the_store_keeps_only_its_hash() {
        let (token, hash) = new_session();
        let (other, _) = new_session();

        assert_eq!(token.len(), 64, "32 random bytes");
        assert_ne!(token, other);
        assert_ne!(hash, token);
        assert_eq!(hash, token_hash(&token), "the same token always finds its session");
    }
}
