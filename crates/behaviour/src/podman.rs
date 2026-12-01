//! Running `podman`, and commands inside a container.

use std::process::{Command, Stdio};

/// `podman ARGS`, waited for: its output, or why it failed.
pub(crate) fn podman(args: &[&str]) -> Result<String, String> {
    let out = Command::new("podman")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run podman: {e}"))?;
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
    let out = tokio::process::Command::new("podman")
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
