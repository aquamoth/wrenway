//! The RADIUS secret (pure): the one secret every reported switch and access point shares with the
//! appliance's RADIUS server, which answers their MAC authentication (MAB) from the device list.
//!
//! The appliance picks it by itself, once, when a HAL first connects (as it picks the LAN subnet),
//! and keeps it in the state, so the store and the configuration file hold it: a switch set up by
//! hand with it keeps working after a restart, an update, a rollback or a restore. A rollback, a
//! revert or a restore to a state from before it keeps the secret there is now ([`kept_from`]).

use crate::state::State;

/// How many characters a secret has.
pub const LENGTH: usize = 24;

/// What a secret is made of: lowercase letters and digits, without those a person copying it into a
/// switch's web UI could take for another (`0`, `o`, `1`, `l`, `i`). 31 characters, so a secret of
/// [`LENGTH`] holds about 119 bits. Switches take letters and digits in a secret, where some refuse
/// punctuation.
pub(crate) const ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

/// A new secret, from `draw`, which draws a random number below the one it is given
/// ([`crate::random::below`]).
pub fn secret(mut draw: impl FnMut(usize) -> usize) -> String {
    (0..LENGTH).map(|_| char::from(ALPHABET[draw(ALPHABET.len())])).collect()
}

/// `state` with the secret `current` has when it has none: a rollback, a revert or a restore to a
/// state from before the secret keeps the one the switches were set up with, rather than leaving
/// a new one to be picked at random.
pub fn kept_from(mut state: State, current: &State) -> State {
    if state.radius_secret.is_none() {
        state.radius_secret = current.radius_secret.clone();
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_24_letters_and_digits_none_of_them_easy_to_mistake_for_another() {
        let mut n = 0;
        let secret = secret(|below| {
            n += 7;
            n % below
        });

        assert_eq!(secret.len(), LENGTH);
        assert!(secret.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{secret}");
        assert!(!secret.contains(['0', 'o', '1', 'l', 'i']), "{secret}");
    }

    #[test]
    fn two_secrets_drawn_from_the_os_differ() {
        assert_ne!(secret(crate::random::below), secret(crate::random::below));
    }

    #[test]
    fn a_state_from_before_the_secret_keeps_the_one_there_is_now_and_one_with_a_secret_keeps_its_own() {
        let now = State { radius_secret: Some("now".into()), ..State::default() };
        let older = State { radius_secret: Some("older".into()), ..State::default() };

        assert_eq!(kept_from(State::default(), &now).radius_secret.as_deref(), Some("now"));
        assert_eq!(kept_from(older, &now).radius_secret.as_deref(), Some("older"));
    }
}
