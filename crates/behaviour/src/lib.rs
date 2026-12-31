//! The HAL behaviour suite's testbed. See "The behaviour suite" in `docs/design/testing.md`.
//!
//! Each test starts a [`Testbed`]: a container of the HAL's platform (`debian:trixie`, with systemd
//! as PID 1, the shipped image's packages and files, and no outside network), with the HAL running
//! in it under its own units. The container's network namespace is the box; each port is a veth,
//! `wp1` to `wp3`, whose far end is plugged into a namespace of its own: a client, an unmanaged
//! switch with clients behind it, the ISP, or a foreign router. A test never writes `ip` commands:
//! the testbed names each piece once, here.
//!
//! The suite plays the core with [`Core`], over the HAL's socket, through the contract only. It
//! never reads the HAL's OS state to pass a check: it checks real traffic and what the HAL observes.
//! When a test fails, the testbed leaves its evidence in `test-results/behaviour/<test>/`: the calls
//! and observations, the journal, the `nft`, `tc` and `ip` listings of every namespace, and a pcap.
//!
//! - [`preflight`]: once per run, the prerequisites, the HAL's build and the container's image.
//! - [`testbed`]: one container per test, its ports and namespaces, and the evidence it leaves. Its
//!   `debian_hal` part alone knows the Debian HAL's OS: its unit, how its box boots, what a test
//!   does behind its back, and what its OS leaves as evidence.
//! - [`core_end`]: the core's end of the socket, recording every call and observation.
//! - `dns`: just enough DNS for a client to look a name up, over plain DNS or mDNS.
//! - [`plugin_files`]: the plugins the suite installs, packed and signed.
//! - [`certificates`]: the fake internet's certificates, from a test CA each box trusts.

pub mod certificates;
pub mod core_end;
pub mod plugin_files;
pub mod preflight;
pub mod testbed;

mod dns;
mod image;
mod podman;

pub use certificates::CHECK_HOST;
pub use core_end::Core;
pub use testbed::{
    Client, DEAD_MODEM, Direction, Down, EXAMPLE_AT, FACTORY_ROUTER, FOREIGN_ROUTER, FOREIGN_ROUTER_HARDWARE, Flow,
    HeardDisconnect, Https, INTERNET, IPERF, ISP_DNS, ISP_ROUTER, Listed, OPENWRT_BRIDGE, OPENWRT_HARDWARE,
    OPENWRT_UPLINK, OpenWrtSwitch, Os, PHONE, PHONE_LEASES, Probe, RadiusAnswer, Refusal, SPEED_SERVER, Switch,
    Testbed,
};

/// A reachability area with one group, Home, which every device is in by default: it reaches
/// itself, the appliance's management and the internet. For tests of other areas, which need the
/// firewall open as the core would hand it.
pub fn everyone_at_home() -> wrenway_hal::Reachability {
    wrenway_hal::Reachability {
        groups: vec![wrenway_hal::AccessGroup {
            id: "home".into(),
            devices: vec![],
            reaches: vec!["home".into()],
            internet: true,
            management: true,
            captive: false,
            sites: false,
        }],
        default_group: "home".into(),
        black_hole: vec![],
        black_hole_ports: vec![],
        paused: vec![],
        ..wrenway_hal::Reachability::default()
    }
}
