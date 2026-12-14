//! Running `podman`, and commands inside a container.

use std::process::{Command, Stdio};

/// The suite's own podman settings, `container/containers.conf`: no kernel keyring per container.
const SETTINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/container/containers.conf");

/// `podman`, with the suite's own settings. Every podman command of the suite starts here.
pub(crate) fn command() -> Command {
    let mut podman = Command::new("podman");
    podman.env("CONTAINERS_CONF_OVERRIDE", SETTINGS);
    podman
}

/// The same, for the async runtime.
pub(crate) fn async_command() -> tokio::process::Command {
    let mut podman = tokio::process::Command::new("podman");
    podman.env("CONTAINERS_CONF_OVERRIDE", SETTINGS);
    podman
}

/// `podman ARGS`, waited for: its output, or why it failed.
pub(crate) fn podman(args: &[&str]) -> Result<String, String> {
    let out = command().args(args).stdin(Stdio::null()).output().map_err(|e| format!("can't run podman: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "podman {} failed ({}): {}",
            args.join(" "),
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// A shell script run in `container`'s own namespaces (the box's), waited for: its output, or why
/// it failed.
pub(crate) async fn exec(container: &str, script: &str) -> Result<String, String> {
    let out = async_command()
        .args(["exec", container, "sh", "-c", script])
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("can't run podman: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "in {container}: {script}\nfailed ({}): {}{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// The same, waited for without a runtime, for use while a failed test unwinds.
pub(crate) fn exec_blocking(container: &str, script: &str) -> Result<String, String> {
    podman(&["exec", container, "sh", "-c", script])
}
