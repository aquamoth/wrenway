//! The HAL behaviour suite's testbed. See "The behaviour suite" in `docs/design/testing.md`.
//!
//! Each test starts a [`Testbed`]: a container of the HAL's platform (`debian:trixie`, with systemd
//! as PID 1, the shipped image's packages and files, and no outside network), with the HAL running
//! in it under its own units. The container's network namespace is the box; each port is a veth,
//! `wp1` to `wp3`, whose far end is plugged into a namespace of its own: a client or the ISP,
//! and later a switch or a foreign router. A test never writes `ip` commands: the testbed names each
//! piece once, here.
//!
//! The suite plays the core with [`Core`], over the HAL's socket, through the contract only. It
//! never reads the HAL's OS state to pass a check: it checks real traffic and what the HAL observes.
//! When a test fails, the testbed leaves its evidence in `test-results/behaviour/<test>/`: the calls
//! and observations, the journal, the `nft`, `tc` and `ip` listings of every namespace, and a pcap.
//!
//! - [`preflight`]: once per run, the prerequisites, the HAL's build and the container's image.
//! - [`testbed`]: one container per test, its ports and namespaces, and the evidence it leaves.
//! - [`core_end`]: the core's end of the socket, recording every call and observation.
//! - `dns`: just enough DNS for a client to look a name up, over plain DNS or mDNS.
//! - [`certificates`]: the fake internet's certificates, from a test CA each box trusts.

pub mod certificates;
pub mod core_end;
pub mod preflight;
pub mod testbed;

mod dns;
mod image;
mod podman;

pub use certificates::CHECK_HOST;
pub use core_end::Core;
pub use testbed::{Client, DEAD_MODEM, EXAMPLE_AT, Flow, Https, INTERNET, ISP_DNS, ISP_ROUTER, Testbed};
