//! How much of the usage a small disk keeps (pure). A home's hours come to some 5 to 20 MB a year, which
//! an SSD or a card keeps for ever, and a router's own flash of a few tens of MB doesn't: once it is
//! full, no setting can be saved.

use super::slots::DAY;

/// A disk smaller than this, in bytes, is a small one.
const SMALL: u64 = 256 << 20;

/// The part of a small disk the usage may take.
const PART: u64 = 3;

/// How long hours are kept on a small disk at most, in seconds: a year, a leap day in it.
pub(super) const YEAR: i64 = 366 * DAY;

/// How many of the oldest hours go at once while the rest takes too much, in seconds: a month.
pub(super) const MONTH: i64 = 30 * DAY;

/// The latest hours, which stay whatever they take, in seconds: a week.
pub(super) const WEEK: i64 = 7 * DAY;

/// The most the usage may take on a disk of `disk` bytes; `None` on one that keeps it all.
pub(super) fn most(disk: u64) -> Option<u64> {
    (disk < SMALL).then_some(disk / PART)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_routers_flash_gives_a_third_and_a_disk_keeps_it_all() {
        assert_eq!(most(13 << 20), Some((13 << 20) / 3));
        assert_eq!(most(512 << 20), None, "the smallest /var the images make");
    }
}
