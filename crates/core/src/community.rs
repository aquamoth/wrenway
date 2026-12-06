//! The router's SNMP community (pure, #194): the one community every reported switch and access
//! point is set up to answer, read-only, in place of `public`, which most come with, often
//! read-write, so that anything that reaches a switch's management address can read its VLANs,
//! forwarding table and neighbours, or change them.
//!
//! The appliance picks it by itself, once, when a HAL first connects, as it picks the RADIUS secret
//! ([`crate::radius`]), and keeps it in the state, so the store and the configuration file hold it: a
//! switch set up by hand with it keeps answering after a restart, an update, a rollback or a restore.
//! A rollback, a revert or a restore to a state from before it keeps the community there is now
//! ([`kept_from`]).
//!
//! It goes only to the switches and access points the owner trusted: the core reads one nobody
//! trusted yet with `public` alone ([`crate::snmp::Communities`]), since SNMP v2c sends the community
//! as it is.

use crate::state::State;

/// How many characters a community has: 16, about 79 bits, which every switch takes.
pub const LENGTH: usize = 16;

/// A new community, from `draw`, which draws a random number below the one it is given
/// ([`crate::random::below`]): lowercase letters and digits, none easily taken for another, as the
/// RADIUS secret's.
pub fn community(mut draw: impl FnMut(usize) -> usize) -> String {
    (0..LENGTH).map(|_| char::from(crate::radius::ALPHABET[draw(crate::radius::ALPHABET.len())])).collect()
}

/// `state` with the community `current` has when it has none: a rollback, a revert or a restore to a
/// state from before the community keeps the one the switches were set up with, rather than leaving
/// a new one to be picked at random.
pub fn kept_from(mut state: State, current: &State) -> State {
    if state.snmp_community.is_none() {
        state.snmp_community = current.snmp_community.clone();
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_community_is_16_letters_and_digits_none_of_them_easy_to_mistake_for_another_and_never_public() {
        let mut n = 0;
        let community = community(|below| {
            n += 7;
            n % below
        });

        assert_eq!(community.len(), LENGTH);
        assert!(community.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()), "{community}");
        assert!(!community.contains(['0', 'o', '1', 'l', 'i']), "{community}");
        assert_ne!(community, wrenway_snmp::PUBLIC);
    }

    #[test]
    fn two_communities_drawn_from_the_os_differ() {
        assert_ne!(community(crate::random::below), community(crate::random::below));
    }

    #[test]
    fn a_state_from_before_the_community_keeps_the_one_there_is_now_and_one_with_a_community_keeps_its_own() {
        let now = State { snmp_community: Some("now".into()), ..State::default() };
        let older = State { snmp_community: Some("older".into()), ..State::default() };

        assert_eq!(kept_from(State::default(), &now).snmp_community.as_deref(), Some("now"));
        assert_eq!(kept_from(older, &now).snmp_community.as_deref(), Some("older"));
    }
}
