//! Whether the box runs live: from the install stick, its state in memory, so nothing it keeps
//! outlives a power off.
//!
//! The image decides it once, at boot, and leaves one fact behind: `/var` is a RAM drive (tmpfs)
//! when the disk `/usr` came from has no `/var` partition, as the stick has none (the generator
//! `wrenway-var-generator`). The HAL reads that fact, the file system's type on `/var`, when it
//! starts, and says so in its handshake.

use std::path::Path;

/// `/var`, where the box keeps its state.
pub const VAR: &str = "/var";

/// A tmpfs's file system type, as `statfs` gives it (`TMPFS_MAGIC` in `linux/magic.h`).
pub const TMPFS: i64 = 0x0102_1994;

/// Whether the box runs live, from the file system type of `/var` as `statfs` gives it, or `None`
/// when it can't be read. Only a tmpfs is live: a `/var` that can't be read is no proof that
/// nothing is kept, so the box is taken for installed, as it was before it could run live.
pub fn from_var_type(file_system: Option<i64>) -> bool {
    file_system == Some(TMPFS)
}

/// Whether the box runs live now, from `statfs` on `var` (normally [`VAR`]).
#[cfg(target_os = "linux")]
pub fn of(var: &Path) -> bool {
    let file_system = match rustix::fs::statfs(var) {
        // Its type differs from one architecture to another.
        #[allow(clippy::unnecessary_cast)]
        Ok(found) => Some(found.f_type as i64),
        Err(e) => {
            tracing::warn!("can't read the file system of {}: {e}; taking the box for installed", var.display());
            None
        }
    };
    from_var_type(file_system)
}

#[cfg(not(target_os = "linux"))]
pub fn of(_: &Path) -> bool {
    false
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
        assert!(from_var_type(Some(TMPFS)));
    }

    #[test]
    fn a_var_on_a_disk_or_in_a_container_is_not_live() {
        assert!(!from_var_type(Some(EXT4)));
        assert!(!from_var_type(Some(OVERLAY)));
    }

    #[test]
    fn a_var_that_cant_be_read_is_not_live() {
        assert!(!from_var_type(None));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tmpfs_on_this_computer_reads_as_live() {
        // /dev/shm is a tmpfs on every Linux this runs on; /proc never is.
        assert!(of(Path::new("/dev/shm")));
        assert!(!of(Path::new("/proc")));
    }
}
