//! The core: it decides everything. It keeps the store, derives every resource's status and the
//! desired state of each HAL area, hands that to the HAL, and serves the REST API.
//!
//! The parts, each a module:
//!
//! - [`state`]: the state model, everything anyone set (pure).
//! - [`observations`]: what the HAL reported, as the store keeps it.
//! - [`derive`]: state and observations in, resources and the HAL's desired state out (pure).
//! - [`store`]: the store, behind a trait, with SQLite underneath.
//! - [`changeset`]: every change people make as an operation, defined once, and several of them
//!   applied together, with their preview's diff (pure).
//! - [`rules`]: whether a change may be made, and whether it is risky (pure).
//! - [`snmp`]: reads what answers at an address over SNMP, and tells a switch, an access point and
//!   a device apart.
//! - [`likely_os`]: which operating system a device likely runs, from what it sent (pure, #224).
//! - [`lldp`]: what something heard on a box port is, by its LLDP, when nothing read it over SNMP
//!   (#207).
//! - [`readings`]: what the appliance reads over SNMP from each switch and access point found to
//!   work out the wiring: its ports, LLDP neighbours and forwarding table.
//! - [`engine`]: applies changes and observations, saves revisions from Activate on, hands the HAL
//!   what changed, announces it live.
//! - [`hal_link`]: connects to the HAL, checks its contract version, follows its observations.
//! - [`lan_pick`] and [`wan_pick`]: which subnet the LAN is on, and which port is the WAN (pure).
//! - [`group_addressing`]: each access group's group subnet and group VLAN (pure).
//! - [`wiring`]: how the network is cabled: the box's ports and links, the inferred switches, and
//!   each device's attachment point and separation (pure).
//! - [`plan`]: what each reported switch and access point must be set to (each port's role and the
//!   hand-setup steps), and where the network doesn't carry that out, the anomalies (pure).
//! - [`plugins`]: what the core knows of plugins, where they come from, and what the HAL is to run.
//! - [`releases`]: the project's releases of Wrenway, which one a router takes, and its file fetched.
//! - [`fetching`]: how what the project publishes is fetched, over HTTPS or from a folder.
//! - [`open_door`]: the open door, by which a new device goes straight into one access group (pure).
//! - [`moves`]: what follows when a device moves to another access group: the bounce that has it ask
//!   for an address at once where its attachment point allows one, and how long leases last (pure).
//! - [`credentials`]: how passwords and session tokens are kept: hashes only.
//! - [`kept_password`]: development only: the admin password kept readable on a debug image, and
//!   the channel on the box that fetches or resets it (ADR 0008).
//! - [`sealed`]: a short secret sealed to a one-time key, so the lab can read the admin password off
//!   the box's logged console without the log holding it.
//! - [`traffic`]: what each port carried between two readings of its byte counters (pure).
//! - [`usage`]: what everything sent and received, kept over time in a file of its own beside the
//!   store (ADR 0018).
//! - [`sites`]: which sites each device used, and for how long, kept for a year in a file of its own
//!   beside the store.
//! - [`floor_plans`]: the home's floor plans behind the network map, and where items are placed on it,
//!   in a file of their own beside the store (ADR 0020).
//! - [`name_lists`]: the lists of names that some access groups are refused, kept in a folder beside the
//!   store, and what the HAL is handed of them.
//! - [`own_file`]: what the SQLite files beside the store have in common.
//! - [`factory_reset`]: what a factory reset erases of the core's, and how it is finished, after a
//!   power cut too.
//! - [`configuration`]: the configuration file, the router's whole setup encrypted with the admin
//!   password, and what it holds read back (pure).
//! - [`backup`]: what a configuration file with everything holds beside the store: the traffic
//!   history, the sites, the floor plans, and what the plugins keep.
//! - [`snapshot`]: a store, and for an install the certificate and its key, next to the store, put
//!   in place of the core's own as it starts: how a restore is applied, and how an install carries
//!   the setup onto the box's disk, after a power cut too.
//! - [`uploads`]: an image of one's own as an icon, made into a PNG the core encoded itself (pure).
//! - [`revert_notice`]: the latest revert nobody confirmed in time, kept next to the store until
//!   someone dismisses it.
//! - [`disks`]: which disks an install may use, named as people tell them apart (pure).
//! - [`recovery`]: regaining access with proof that someone is at the box: when one device alone is
//!   on the ports soon after boot (pure).
//! - [`api`]: the REST API under `/api/v1`, its live updates and its OpenAPI document, and who may
//!   call it (sessions and the anti-forgery header).
//! - [`web`]: the web server: HTTPS with the appliance's own certificate for the API and the
//!   built web UI, and the doorway on plain HTTP.

pub mod adoption;
pub mod api;
pub mod backup;
pub mod changeset;
pub mod community;
pub mod configuration;
pub mod credentials;
pub mod derive;
pub mod device_firmware;
pub mod disks;
pub mod engine;
pub mod factory_reset;
mod fetching;
pub mod floor_plans;
pub mod group_addressing;
pub mod hal_link;
pub mod kept_password;
pub mod lan_pick;
pub mod likely_os;
pub mod lldp;
pub mod locating;
pub mod measuring;
pub mod mobile;
pub mod moves;
pub mod name_lists;
pub mod observations;
pub mod open_door;
pub mod own_file;
pub mod plan;
pub mod plugins;
pub mod radius;
pub mod random;
pub mod readings;
pub mod recovery;
pub mod refusal;
pub mod releases;
pub mod resources;
pub mod revert_notice;
pub mod rules;
pub mod sealed;
pub mod sites;
pub mod snapshot;
pub mod snmp;
pub mod state;
pub mod store;
pub mod traffic;
pub mod uploads;
pub mod usage;
pub mod wan_pick;
pub mod web;
pub mod wiring;
