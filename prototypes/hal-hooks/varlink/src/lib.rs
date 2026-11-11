//! PROTOTYPE. The process boundary, in both directions.
//!
//! - HAL side: [`serve`] puts any [`Dispatch`] on a Unix socket. [`HalDispatch`] turns a typed
//!   `dyn Hal` into one, so a HAL author only implements the Rust traits.
//! - Core side: [`VarlinkHal`] implements the same `Hal` trait by calling a socket, so the core
//!   can't tell a mock from a remote HAL. [`Link`] is the untyped client underneath it.
//!
//! Why a hand-written dispatcher instead of zlink's `#[service]` macro: the macro fixes the list
//! of interfaces at compile time, and the generic HALs (CLI, agent relay) decide at start which
//! feature hooks they claim. See README, "Awkward".

mod client;
mod serve;

pub use client::{Link, VarlinkHal};
pub use serve::{Dispatch, HalDispatch, ReplyStream, WireError, serve};

use std::path::PathBuf;

/// Where HAL sockets live: `$XDG_RUNTIME_DIR/wrenway-proto/hal/`. The HAL is `hal.sock`; each
/// HAL plugin is one more socket there, named after its interface.
pub fn hal_dir() -> PathBuf {
    if let Ok(d) = std::env::var("WRENWAY_HAL_DIR") {
        return d.into();
    }
    base_dir().join("hal")
}
pub fn base_dir() -> PathBuf {
    let rt = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(rt).join("wrenway-proto")
}
pub fn hal_socket() -> PathBuf {
    hal_dir().join("hal.sock")
}
