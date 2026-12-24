//! Which OS the HAL runs on (#373): Debian, or OpenWrt on a home router's own hardware. What the box
//! should be is the same on both (the renderer's and the readback's business); only the edges differ:
//! who runs the daemons ([`crate::services`]), who configures the links ([`crate::links`]), and where
//! the leases, the log and the power are ([`crate::openwrt`]).

use std::{path::Path, sync::OnceLock};

/// The OS under the HAL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    /// Debian: systemd, networkd and the journal.
    Debian,
    /// OpenWrt: procd, busybox and logd. The HAL configures the links itself.
    OpenWrt,
}

/// The file only OpenWrt has.
const OPENWRT_RELEASE: &str = "etc/openwrt_release";

/// The OS under `root` (normally `/`).
pub fn of(root: &Path) -> Platform {
    match root.join(OPENWRT_RELEASE).exists() {
        true => Platform::OpenWrt,
        false => Platform::Debian,
    }
}

/// The OS the HAL runs on, looked up once.
pub fn now() -> Platform {
    static NOW: OnceLock<Platform> = OnceLock::new();
    *NOW.get_or_init(|| of(Path::new("/")))
}

/// Whether the HAL runs on OpenWrt.
pub fn openwrt() -> bool {
    now() == Platform::OpenWrt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_with_openwrts_release_file_is_openwrt_and_any_other_debian() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(of(root.path()), Platform::Debian);

        std::fs::create_dir(root.path().join("etc")).unwrap();
        std::fs::write(root.path().join(OPENWRT_RELEASE), "DISTRIB_ID='OpenWrt'\n").unwrap();
        assert_eq!(of(root.path()), Platform::OpenWrt);
    }
}
