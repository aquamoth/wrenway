//! The Debian HAL: the HAL of the first platform, a Debian 13 image on an x86 box. See
//! `docs/design/hal.md`, and "Where the Debian HAL's parts go" in `docs/development.md`.
//!
//! It is a program of its own (`main.rs`), which systemd starts on the core's first connection to
//! the HAL's socket. It holds no business logic and keeps nothing between boots. When it starts it
//! changes nothing on the box: after a restart the kernel still holds what it last converged, and
//! the core hands every area over again.
//!
//! - [`ports`]: the port table (pure): which interface is which port.
//! - [`interfaces`]: the Ethernet interfaces on the box now, from sysfs.
//! - [`hal`]: the contract as this HAL answers it, area by area.
//! - [`systemd`]: the socket systemd hands over, and `READY=1` and `WATCHDOG=1` back.
//!
//! The whole HAL is tested by the behaviour suite (`crates/behaviour`), through the contract only.

pub mod hal;
pub mod interfaces;
pub mod ports;
#[cfg(unix)]
pub mod systemd;
