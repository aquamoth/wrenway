//! The sysctls the HAL relies on: each read, and written only when it differs. The HAL's unit
//! keeps `/proc/sys/net` writable for it (`ReadWritePaths=`), and only that.

use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

use crate::render::{IfMissing, Sysctl};

/// Where the kernel offers its sysctls.
const PROC_SYS: &str = "/proc/sys";

/// Sets each of `sysctls` that differs. Fails on a missing one the HAL can't do without.
pub fn converge(sysctls: &[Sysctl]) -> Result<(), String> {
    for sysctl in sysctls {
        let path = Path::new(PROC_SYS).join(&sysctl.path);
        match std::fs::read_to_string(&path) {
            Ok(now) if now.trim() == sysctl.value => {}
            Ok(_) => std::fs::write(&path, &sysctl.value).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match sysctl.if_missing {
                IfMissing::Fail => return Err(format!("{}: the kernel doesn't offer it", path.display())),
                IfMissing::Warn => {
                    // Once a run: it stays missing.
                    static WARNED: AtomicBool = AtomicBool::new(false);
                    if !WARNED.swap(true, Ordering::Relaxed) {
                        tracing::warn!("{}: the kernel doesn't offer it here; going on without", path.display())
                    }
                }
                IfMissing::Skip => {}
            },
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Ok(())
}
