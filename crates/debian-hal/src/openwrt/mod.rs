//! The HAL's edges on OpenWrt (#373), where systemd, networkd and the journal aren't. Each does what
//! its counterpart does on Debian, so everything above the edges is the same on both:
//!
//! - [`procd`]: the daemons, as procd's services, defined by the HAL itself over ubus.
//! - [`links`]: networkd's part: the links configured from the files the renderer writes.
//! - [`dhcp_client`]: the DHCP client on each port that isn't served: busybox's `udhcpc`, a service of
//!   procd's, so that a lease outlives a HAL that restarts.
//! - [`leases`]: the DHCP server's leases, followed in its lease file: OpenWrt's dnsmasq has no D-Bus.
//! - [`log`]: what the daemons log, from logd.
//! - [`radio`]: an interface for each radio, which OpenWrt makes none of by itself.
//! - [`switch_ports`]: the ports of a switch built into the box, kept from switching by themselves.
//! - [`power`]: turning the box off, restarting it, and the OS's part of a factory reset.

pub mod dhcp_client;
pub mod leases;
pub mod links;
pub mod log;
pub mod power;
pub mod procd;
pub mod radio;
pub mod switch_ports;
