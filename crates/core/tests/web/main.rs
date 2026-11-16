//! The web server at the HTTP level: HTTPS with the appliance's own certificate for the REST API,
//! its live updates and the built web UI, and the doorway on plain HTTP. One module per concern.

mod support;

mod doorway;
mod https;
mod ui;
