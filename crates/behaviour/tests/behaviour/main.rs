//! The behaviour suite: one module per area of the contract, each written when the HAL gets that
//! area. Every test has a box of its own ([`Testbed`](wrenway_behaviour::Testbed)), so they run in
//! parallel. Run it with `cargo xtask test behaviour`, or one module with
//! `cargo test -p wrenway-behaviour contract`.
#![cfg(target_os = "linux")]

mod announced;
mod black_hole;
mod captive;
mod chain;
mod clock;
mod confirm;
mod connections;
mod contract;
mod counters;
mod dhcp;
mod drift;
mod factory;
mod first_boot;
mod group_subnets;
mod group_vlans;
mod hearing;
mod infrastructure_network;
mod internet_off;
mod internet_port;
mod live;
mod lldp;
mod mobile;
mod moves;
mod name_filters;
mod networks;
mod observations;
mod open_door;
mod openwrt;
mod other_dhcp_server;
mod own_groups;
mod plugins;
mod port_speed;
mod presence;
mod radius;
mod rate_limits;
mod reachability;
mod replug;
mod resolver;
mod sites;
mod speed;
mod system;
mod vlan_dhcp_server;
