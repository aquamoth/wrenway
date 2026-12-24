//! Who configures the box's links from networkd's files, which the renderer writes
//! ([`crate::render::networkd`]): networkd on Debian, and the HAL itself on OpenWrt, which has no
//! networkd ([`crate::openwrt::links`]). Either way the files are what the box should be, and the
//! three things the HAL asks are networkd's own: read the files again, configure a link again, and
//! say how each link is. A thin edge.

use crate::{
    openwrt,
    platform::{self, Platform},
    readback::networkd::{self, Link},
    tools::run,
};

/// Reads the files again, and makes the devices they newly name.
pub async fn reload() -> Result<(), String> {
    match platform::now() {
        Platform::Debian => run("networkctl", &["reload"]).await.map(drop),
        Platform::OpenWrt => openwrt::links::reload().await,
    }
}

/// Configures `links` again from their files.
pub async fn reconfigure(links: &[&str]) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    match platform::now() {
        Platform::Debian => {
            let mut args = vec!["reconfigure"];
            args.extend(links);
            run("networkctl", &args).await.map(drop)
        }
        Platform::OpenWrt => openwrt::links::reconfigure(links).await,
    }
}

/// Each link on the box: by which file it is configured and how far, whether it has carrier, and the
/// DHCP lease it holds.
pub async fn list() -> Result<Vec<Link>, String> {
    match platform::now() {
        Platform::Debian => networkd::links(&run("networkctl", &["--json=short", "status"]).await?),
        Platform::OpenWrt => openwrt::links::list().await,
    }
}
