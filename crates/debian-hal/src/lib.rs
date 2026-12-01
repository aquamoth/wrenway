//! The Debian HAL: the HAL of the first platform, a Debian 13 image on an x86 box. See
//! `docs/design/hal.md`, and "Where the Debian HAL's parts go" in `docs/development.md`.
//!
//! It is a program of its own (`main.rs`), which systemd starts on the core's first connection to
//! the HAL's socket. It holds no business logic and keeps nothing between boots. When it starts it
//! changes nothing on the box: after a restart the kernel still holds what it last converged, and
//! the core hands every area over again.
//!
//! Pure parts, unit-tested on Rust values and recorded tool output:
//!
//! - [`ports`]: the port table: which interface is which port.
//! - [`render`]: the renderer: the desired state of every area in, the OS configuration out.
//! - [`readback`]: each tool's listing parsed, and compared with what was rendered.
//! - [`upstream`]: what each port sees upstream, folded into `upstream` observations.
//!
//! Edges, kept thin:
//!
//! - [`converge`]: the convergers, one per tool, each with the smallest change (its plan is pure).
//! - [`tools`]: running `ip`, `nft` and `networkctl`, and reading what they list.
//! - [`interfaces`]: the Ethernet interfaces on the box now, from sysfs.
//! - [`clock`]: the time now, and the core's alarm; what the alarm and a clock jump mean (pure,
//!   whatever the timer).
//! - `timerfd`: the clock's timer on the box, a timerfd with cancel-on-set (Linux).
//! - [`observations`]: the observation stream.
//! - [`hal`]: the contract as this HAL answers it, area by area.
//! - [`systemd`]: the socket systemd hands over, and `READY=1` and `WATCHDOG=1` back.
//!
//! The whole HAL is tested by the behaviour suite (`crates/behaviour`), through the contract only.

pub mod clock;
pub mod converge;
pub mod hal;
pub mod interfaces;
pub mod observations;
pub mod ports;
pub mod readback;
pub mod render;
#[cfg(unix)]
pub mod systemd;
#[cfg(target_os = "linux")]
pub mod timerfd;
pub mod tools;
pub mod upstream;
