//! The REST API at the HTTP and WebSocket level: the real core, with the mock HAL and an
//! in-memory store, behind a real listener. One module per resource.

mod support;

mod accounts;
mod adoption;
mod anomalies;
mod anti_forgery;
mod approval;
mod changesets;
mod configuration;
mod deadline;
mod device_firmware;
mod devices;
mod events;
mod firmware;
mod floor_plans;
mod forget;
mod groups;
mod icons;
mod infrastructure;
mod install;
mod jobs;
mod likely_os;
mod links;
mod merge;
mod name_filters;
mod open_door;
mod openapi;
mod openwrt;
mod plugins;
mod recovery;
mod reserved_addresses;
mod revisions;
mod schedules;
mod sessions;
mod setup;
mod sites;
mod speed_tests;
mod system;
mod traffic;
mod updates;
mod uploaded_icons;
mod usage;
mod wans;
mod wifi;
mod zyxel_nwa;
