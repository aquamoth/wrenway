//! Whether the box runs live: from the install stick, its state in memory, so nothing it keeps
//! outlives a power off. And, on a box that lays out the disk it booted from itself (a Raspberry
//! Pi's card), whether it couldn't at this boot.
//!
//! The image decides it once, at boot, and leaves one fact behind: `/var` is a RAM drive (tmpfs)
//! when the disk `/usr` came from has no `/var` partition, as the stick has none (the generator
//! `wrenway-var-generator`). The HAL reads that fact, the file system's type on `/var`, when it
//! starts, and says so in its handshake.
//!
//! A box whose image carries the layout of its own disk ([`LAYOUT`]) never runs live: at its first
//! boot `wrenway-card.service` makes its `/var` and its second slot on the disk it booted from, and
//! restarts it. A `/var` in memory there means that failed, and the service left why in
//! [`CARD_PROBLEM`] when the card was too small.

use std::path::Path;

use wrenway_hal::CardProblem;

/// `/var`, where the box keeps its state.
pub const VAR: &str = "/var";

/// Where a box on OpenWrt keeps its state: `/var` is in memory there on every box, and what is kept is
/// on the flash's overlay, over all else.
pub const OPENWRT: &str = "/etc";

/// The layout a box lays its own disk out with, at its first boot: the image of a box that runs
/// from the card it was flashed to carries it (a Raspberry Pi's); the install stick's doesn't.
pub const LAYOUT: &str = "/usr/lib/wrenway/repart.d";

/// Where `wrenway-card` says why it couldn't lay the card out: `too_small`, or anything else.
pub const CARD_PROBLEM: &str = "/run/wrenway-card/problem";

/// A tmpfs's file system type, as `statfs` gives it (`TMPFS_MAGIC` in `linux/magic.h`).
pub const TMPFS: i64 = 0x0102_1994;

/// Where the box keeps its state, as the HAL says in its handshake.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Found {
    /// The box runs live, from the install stick.
    pub live: bool,
    /// The card the box runs from couldn't take its layout at this boot.
    pub card: Option<CardProblem>,
}

/// Where the box keeps its state, from the file system type of `/var` as `statfs` gives it (`None`
/// when it can't be read), whether the image lays out its own disk, and what `wrenway-card` left
/// in [`CARD_PROBLEM`]. Only a tmpfs is in memory: a `/var` that can't be read is no proof that
/// nothing is kept, so the box is taken for installed, as it was before it could run live.
pub fn from(file_system: Option<i64>, lays_out_its_disk: bool, card_problem: Option<&str>) -> Found {
    let in_memory = file_system == Some(TMPFS);
    match (in_memory, lays_out_its_disk) {
        (false, _) => Found::default(),
        (true, false) => Found { live: true, card: None },
        (true, true) => Found {
            live: false,
            card: Some(match card_problem.map(str::trim) {
                Some("too_small") => CardProblem::TooSmall,
                _ => CardProblem::Failed,
            }),
        },
    }
}

/// Where the box keeps its state now, from `statfs` on `var` (normally [`VAR`]), [`LAYOUT`] and
/// [`CARD_PROBLEM`] under `root` (normally `/`).
#[cfg(target_os = "linux")]
pub fn of(var: &Path, root: &Path) -> Found {
    let file_system = match rustix::fs::statfs(var) {
        // Its type differs from one architecture to another.
        #[allow(clippy::unnecessary_cast)]
        Ok(found) => Some(found.f_type as i64),
        Err(e) => {
            tracing::warn!("can't read the file system of {}: {e}; taking the box for installed", var.display());
            None
        }
    };
    let under = |path: &str| root.join(path.trim_start_matches('/'));
    let problem = std::fs::read_to_string(under(CARD_PROBLEM)).ok();
    from(file_system, under(LAYOUT).is_dir(), problem.as_deref())
}

#[cfg(not(target_os = "linux"))]
pub fn of(_: &Path, _: &Path) -> Found {
    Found::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ext4's type, as an installed box's `/var` has it (`EXT4_SUPER_MAGIC`).
    const EXT4: i64 = 0xEF53;
    /// overlayfs's, as a container's `/var` has it (`OVERLAYFS_SUPER_MAGIC`).
    const OVERLAY: i64 = 0x794C_7630;

    #[test]
    fn a_var_in_memory_is_live() {
        assert_eq!(from(Some(TMPFS), false, None), Found { live: true, card: None });
    }

    #[test]
    fn a_var_on_a_disk_or_in_a_container_is_not_live() {
        assert_eq!(from(Some(EXT4), false, None), Found::default());
        assert_eq!(from(Some(OVERLAY), false, None), Found::default());
    }

    #[test]
    fn a_var_that_cant_be_read_is_not_live() {
        assert_eq!(from(None, false, None), Found::default());
        assert_eq!(from(None, true, None), Found::default());
    }

    #[test]
    fn a_box_that_lays_out_its_card_and_has_its_var_there_is_installed() {
        assert_eq!(from(Some(EXT4), true, None), Found::default());
    }

    #[test]
    fn a_box_that_lays_out_its_card_never_runs_live_and_says_why_its_var_is_in_memory() {
        assert_eq!(
            from(Some(TMPFS), true, Some("too_small\n")),
            Found { live: false, card: Some(CardProblem::TooSmall) }
        );
        assert_eq!(from(Some(TMPFS), true, Some("failed\n")), Found { live: false, card: Some(CardProblem::Failed) });
        // The card wasn't found, or its service never ran.
        assert_eq!(from(Some(TMPFS), true, None), Found { live: false, card: Some(CardProblem::Failed) });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tmpfs_on_this_computer_reads_as_live() {
        let nothing = tempfile::tempdir().unwrap();
        // /dev/shm is a tmpfs on every Linux this runs on; /proc never is.
        assert!(of(Path::new("/dev/shm"), nothing.path()).live);
        assert!(!of(Path::new("/proc"), nothing.path()).live);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tmpfs_on_a_box_that_lays_out_its_card_reads_its_problem() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr/lib/wrenway/repart.d")).unwrap();
        std::fs::create_dir_all(root.path().join("run/wrenway-card")).unwrap();
        std::fs::write(root.path().join("run/wrenway-card/problem"), "too_small\n").unwrap();

        assert_eq!(of(Path::new("/dev/shm"), root.path()), Found { live: false, card: Some(CardProblem::TooSmall) });
    }
}
