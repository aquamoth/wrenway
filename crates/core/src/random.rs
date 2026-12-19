//! Random numbers from the operating system's cryptographic random generator, each value as likely
//! as the others. The pure modules take what they draw as an input ([`crate::lan_pick::pick`]).

use ring::rand::{SecureRandom, SystemRandom};

/// A random whole number from 0 up to, not including, `n` (at most 65536), with every value as
/// likely: a draw past the last whole multiple of `n` is drawn again, so no value comes up more
/// often, as it would with a plain `%`.
pub fn below(n: usize) -> usize {
    assert!((1..=0x10000).contains(&n), "a draw below {n}");
    let limit = (0x10000 / n) * n;
    loop {
        let mut bytes = [0u8; 2];
        SystemRandom::new().fill(&mut bytes).expect("the OS gives random bytes");
        let draw = usize::from(u16::from_le_bytes(bytes));
        if draw < limit {
            return draw % n;
        }
    }
}

/// `N` random bytes.
pub fn bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    SystemRandom::new().fill(&mut bytes).expect("the OS gives random bytes");
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_below_n_comes_up_and_none_past_it() {
        let mut seen = [0u32; 3];
        for _ in 0..3000 {
            seen[below(3)] += 1;
        }

        assert!(seen.iter().all(|&times| times > 0), "{seen:?}");
        assert_eq!(below(1), 0);
        assert!(below(0x10000) < 0x10000);
    }
}
