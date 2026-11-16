//! The REST API at the HTTP and WebSocket level: the real core, with the mock HAL and an
//! in-memory store, behind a real listener. One module per resource.

mod support;

mod devices;
mod events;
mod openapi;
mod wans;
