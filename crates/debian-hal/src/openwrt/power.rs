//! Turning the box off, restarting it, and the OS's part of a factory reset, on OpenWrt.

use crate::{
    power::Power,
    render::dnsmasq::{LEASE_FILE, UNIT},
    services,
    tools::run,
};

/// Turns the box off or restarts it: busybox's own programs ask procd, which stops every service.
pub async fn go_down(power: Power) -> Result<(), String> {
    let program = match power {
        Power::Off => "poweroff",
        Power::Reboot => "reboot",
    };
    run::<&str>(program, &[]).await.map(drop)
}

/// Erases what the OS keeps of the household: the DHCP server's leases, with the server stopped, and
/// the log, which logd keeps in memory.
pub async fn factory_reset() -> Result<(), String> {
    services::stop(UNIT).await?;
    match std::fs::remove_file(LEASE_FILE) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("{LEASE_FILE}: {e}")),
        _ => {}
    }
    run("/etc/init.d/log", &["restart"]).await.map(drop)
}
