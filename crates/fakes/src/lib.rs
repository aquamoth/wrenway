//! Fakes of real devices, which behave as the real ones were found to on the bench, for the core's
//! tests and the hardware simulator, so that no test needs the real device. Never in the core
//! itself, and never in an image.
//!
//! - [`gs1900`]: a GS1900-class switch as it comes from the factory, with its SNMP agent's quirks and
//!   its web UI (`research/gs1900-adoption`), which the core can adopt.
//! - [`makers`]: what the makers of switches and access points publish: newer firmware (#416).
//! - [`name_lists`]: the lists of names a plugin has refused, as their makers publish them (#383).
//! - [`openwrt`]: an OpenWrt switch at its first-boot settings, its ubus over HTTP (#209).
//! - [`plugins`]: the example plugin's files and index, as the project would publish them, and a host that
//!   runs them as the HAL does (`docs/design/plugins.md`).
//! - [`releases`]: releases of Wrenway, as the project would publish them.
//! - [`zyxel_nwa`]: a Zyxel NWA50AX PRO at its factory settings, its CLI over SSH (#251).

pub mod gs108t;
pub mod gs1900;
pub mod makers;
pub mod name_lists;
pub mod openwrt;
pub mod plugins;
mod profile;
pub mod releases;
mod request;
pub mod zyxel_nwa;
