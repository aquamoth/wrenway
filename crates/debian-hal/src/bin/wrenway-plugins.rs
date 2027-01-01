//! `wrenway-plugins`: unpacks a plugin into the store on `/var`, checks one there, erases one, or saves
//! or restores what one keeps, as the HAL asks. It runs in the image's `wrenway-plugins.service`, which the HAL starts with its request
//! (`/run/wrenway-hal/plugins.json`) and waits for: one request, one run. What it does is in
//! `wrenway_debian_hal::plugin_store`; when it refuses, the unit's status says why, and the unit fails.
//! Linux only.
//!
//! Exit codes: 0 when it did what was asked, 1 when not.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use std::path::Path;

    use wrenway_debian_hal::{
        plugin_store,
        plugins::{self, Request},
    };
    use wrenway_plugin_file::{Refusal, Trust};

    tracing_subscriber::fmt().without_time().with_writer(std::io::stderr).with_ansi(false).init();
    let request = || -> Result<Request, String> {
        let text = std::fs::read(plugins::REQUEST).map_err(|e| e.to_string())?;
        serde_json::from_slice(&text).map_err(|e| e.to_string())
    };
    let done = request().map_err(|e| Refusal::Failed(format!("{}: {e}", plugins::REQUEST))).and_then(|request| {
        let (store, states) = (Path::new(plugins::STORE), Path::new(plugins::PRIVATE));
        plugin_store::carry_out(store, states, &request, &Trust::of_the_image())
    });
    match done {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(refusal) => {
            let _ = sd_notify::notify(&[sd_notify::NotifyState::Status(&plugins::refused(&refusal))]);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("wrenway-plugins runs on Linux only");
    std::process::ExitCode::FAILURE
}
