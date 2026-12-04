//! FreeRADIUS: its files written only when they differ, and its unit started through PID 1 when it
//! isn't running, or restarted when a file changed. FreeRADIUS reads its configuration and its
//! clients only when it starts, and its users file again on SIGHUP at most once every 5 seconds, and
//! only when the file's time of change, in whole seconds, moved: so a device moved twice in a row
//! would keep its first move's VLAN. A restart takes a fraction of a second, and a switch whose
//! request went unanswered meanwhile asks again.
//!
//! The unit isn't tied to the HAL: a HAL that stops or restarts leaves RADIUS answering.
//!
//! A RADIUS Disconnect ([`disconnect`]) is sent here too: `radclient` signs it with the secret, which
//! it reads from a file of its own.

use std::{io::Write, process::Stdio, time::Duration};

use crate::{
    radius_disconnect::{self, Answer, Disconnect, SECRET},
    readback::{self, SeenRadius},
    render::radius::{CLIENTS, CONFIG, DIR, FreeRadius, UNIT, USERS},
    tools,
};

/// How long the HAL waits for systemd to start FreeRADIUS: inside the core's 10 seconds.
const START_WITHIN: Duration = Duration::from_secs(5);

/// What to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Whether to write `radiusd.conf`.
    pub write_config: bool,
    /// Whether to write the clients.
    pub write_clients: bool,
    /// Whether to write the users file.
    pub write_users: bool,
    /// What to have systemd do with the unit.
    pub unit: Unit,
}

/// What to have systemd do with FreeRADIUS's unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Leave it running.
    Leave,
    /// Start it: it isn't running.
    Start,
    /// Restart it: it runs on files that are no longer the HAL's.
    Restart,
}

/// What to change, with the files `on_disk` (each when it is there) and the `rendered` ones, and
/// whether the unit is `active` now.
pub fn plan(on_disk: &SeenRadius, rendered: &FreeRadius, active: bool) -> Plan {
    let differs = |now: &Option<String>, wanted: &str| now.as_deref() != Some(wanted);
    let write_config = differs(&on_disk.config, &rendered.config);
    let write_clients = differs(&on_disk.clients, &rendered.clients);
    let write_users = differs(&on_disk.users, &rendered.users);
    let unit = match (active, write_config || write_clients || write_users) {
        (false, _) => Unit::Start,
        (true, true) => Unit::Restart,
        (true, false) => Unit::Leave,
    };
    Plan { write_config, write_clients, write_users, unit }
}

/// Brings FreeRADIUS to `rendered`, then reads it back. Fails, saying how it still differs, when it
/// doesn't match.
pub async fn converge(rendered: &FreeRadius) -> Result<(), String> {
    let before = seen().await?;
    let plan = plan(&before, rendered, before.unit == "active");
    // The users and the clients first, so FreeRADIUS never starts on half of a change.
    if plan.write_users {
        tracing::info!("FreeRADIUS: writing {USERS}");
        write(USERS, &rendered.users, 0o644)?;
    }
    if plan.write_clients {
        // Never the secret itself in the log.
        tracing::info!("FreeRADIUS: writing its clients");
        write(CLIENTS, &rendered.clients, 0o600)?;
    }
    if plan.write_config {
        tracing::info!("FreeRADIUS: writing {CONFIG}");
        write(CONFIG, &rendered.config, 0o644)?;
    }
    match plan.unit {
        Unit::Leave => {}
        Unit::Start => {
            tracing::info!("starting {UNIT}");
            // A unit that failed too often in a row refuses to start until it is reset.
            if before.unit == "failed" {
                tools::run("systemctl", &["reset-failed", UNIT]).await?;
            }
            systemctl("start").await?;
        }
        Unit::Restart => {
            tracing::info!("restarting {UNIT}: its files changed");
            systemctl("restart").await?;
        }
    }
    let differences = readback::radius(rendered, &seen().await?);
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("the RADIUS area didn't converge: {}", differences.join("; ")))
    }
}

/// How FreeRADIUS differs from `rendered` now, for the drift loop: nothing while systemd starts or
/// stops it on its own (as after a crash), which the next readback looks at again.
pub async fn drifted(rendered: &FreeRadius) -> Result<Vec<String>, String> {
    let seen = seen().await?;
    if crate::drift::unit_settling(&seen.unit) {
        return Ok(Vec::new());
    }
    Ok(readback::radius(rendered, &seen))
}

/// `systemctl VERB` on FreeRADIUS's unit, waiting for systemd to carry it out: once started,
/// FreeRADIUS has said it is ready (`Type=notify`).
async fn systemctl(verb: &str) -> Result<(), String> {
    match tokio::time::timeout(START_WITHIN, tools::run("systemctl", &[verb, UNIT])).await {
        Ok(done) => done.map(|_| ()),
        Err(_) => Err(format!("systemctl {verb} {UNIT} took more than {} s", START_WITHIN.as_secs())),
    }
}

/// How long `radclient` is given to fail before it is taken to have sent its request: it fails at
/// once on what it can't send (its secret, its arguments), and otherwise waits a second for each
/// answer.
const FAILS_WITHIN: Duration = Duration::from_millis(300);

/// Has `radclient` send `disconnect` ([`crate::radius_disconnect`]): the secret written for root alone
/// ([`SECRET`]), the attributes on its standard input. Answers once `radclient` has the request and
/// hasn't failed at once, or once it is done; fails with what it said when it sent nothing. Its
/// output reaches the HAL only when it ends (a pipe holds it back until then), so a task of its own
/// waits for what the switch answered, which `radclient` tries a few times for, and logs it.
pub async fn disconnect(disconnect: &Disconnect) -> Result<(), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    write(SECRET, &disconnect.secret, 0o600)?;
    let to = format!("{} for {}", disconnect.client, disconnect.hardware_address);
    let mut child = tokio::process::Command::new("radclient")
        .args(disconnect.args())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("can't run radclient: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(disconnect.attributes().as_bytes()).await.map_err(|e| format!("radclient: {e}"))?;
    }
    let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("radclient has no output".into());
    };
    let said = async move {
        let (mut output, mut errors) = (String::new(), String::new());
        let _ = tokio::join!(stdout.read_to_string(&mut output), stderr.read_to_string(&mut errors));
        (output, errors)
    };
    let done = async move {
        let said = said.await;
        let _ = child.wait().await;
        said
    };
    let mut done = Box::pin(done);
    let early = tokio::time::timeout(FAILS_WITHIN, &mut done).await;
    match early {
        Ok((output, errors)) => {
            if !output.lines().any(radius_disconnect::sent) {
                return Err(format!("radclient sent no Disconnect to {to}: {}", errors.trim()));
            }
            tracing::info!("sent a RADIUS Disconnect to {to}");
            log_answer(&to, &output, &errors);
        }
        Err(_) => {
            tracing::info!("sent a RADIUS Disconnect to {to}");
            tokio::spawn(async move {
                let (output, errors) = done.await;
                log_answer(&to, &output, &errors);
            });
        }
    }
    Ok(())
}

/// Logs what the switch or access point answered a Disconnect `to` it, by `radclient`'s `output`
/// and `errors`.
fn log_answer(to: &str, output: &str, errors: &str) {
    match radius_disconnect::answer(output) {
        Answer::Acknowledged => tracing::info!("{to}: the RADIUS Disconnect was acknowledged"),
        Answer::Refused(cause) => tracing::warn!(
            "{to}: the RADIUS Disconnect was refused ({}); the device follows at its next renewal",
            cause.as_deref().unwrap_or("no cause given")
        ),
        Answer::Unanswered => tracing::warn!(
            "{to}: nothing answered the RADIUS Disconnect{}; the device follows at its next renewal",
            if errors.trim().is_empty() { String::new() } else { format!(" ({})", errors.trim()) }
        ),
    }
}

/// A file at `at` with `mode`, written aside and renamed, so FreeRADIUS never reads half of it.
fn write(at: &str, text: &str, mode: u32) -> Result<(), String> {
    std::fs::create_dir_all(DIR).map_err(|e| format!("{DIR}: {e}"))?;
    let aside = format!("{at}.new");
    let _ = std::fs::remove_file(&aside);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = options.open(&aside).map_err(|e| format!("{aside}: {e}"))?;
    file.write_all(text.as_bytes()).map_err(|e| format!("{aside}: {e}"))?;
    std::fs::rename(&aside, at).map_err(|e| format!("{at}: {e}"))
}

/// The file at `at`, or `None` when it isn't there.
fn read(at: &str) -> Result<Option<String>, String> {
    match std::fs::read_to_string(at) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{at}: {e}")),
    }
}

/// FreeRADIUS's files as they are, and its unit's state.
async fn seen() -> Result<SeenRadius, String> {
    let unit = tools::run("systemctl", &["show", "--property=ActiveState", "--value", UNIT]).await?;
    Ok(SeenRadius { config: read(CONFIG)?, clients: read(CLIENTS)?, users: read(USERS)?, unit: unit.trim().into() })
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{Radius, RadiusDevice};

    use super::*;
    use crate::render::radius::render;

    fn rendered(vlan: u16, clients: &[&str]) -> FreeRadius {
        render(&Radius {
            secret: "an-example-secret".into(),
            clients: clients.iter().map(|c| c.to_string()).collect(),
            devices: vec![RadiusDevice { hardware_address: "02:00:00:00:00:01".into(), vlan: Some(vlan) }],
            default_vlan: Some(30),
        })
        .unwrap()
    }

    fn on_disk(files: &FreeRadius) -> SeenRadius {
        SeenRadius {
            config: Some(files.config.clone()),
            clients: Some(files.clients.clone()),
            users: Some(files.users.clone()),
            unit: "active".into(),
        }
    }

    #[test]
    fn the_same_files_with_freeradius_running_change_nothing() {
        let files = rendered(10, &["192.0.2.20"]);

        assert_eq!(
            plan(&on_disk(&files), &files, true),
            Plan { write_config: false, write_clients: false, write_users: false, unit: Unit::Leave }
        );
    }

    #[test]
    fn a_device_moved_to_another_group_rewrites_only_the_users_and_restarts_freeradius() {
        let before = rendered(10, &["192.0.2.20"]);

        assert_eq!(
            plan(&on_disk(&before), &rendered(20, &["192.0.2.20"]), true),
            Plan { write_config: false, write_clients: false, write_users: true, unit: Unit::Restart }
        );
    }

    #[test]
    fn a_new_client_rewrites_the_clients_and_restarts_freeradius() {
        let before = rendered(10, &["192.0.2.20"]);

        assert_eq!(
            plan(&on_disk(&before), &rendered(10, &["192.0.2.20", "192.0.2.21"]), true),
            Plan { write_config: false, write_clients: true, write_users: false, unit: Unit::Restart }
        );
    }

    #[test]
    fn freeradius_that_isnt_running_is_started_with_its_files_written_first() {
        let files = rendered(10, &[]);
        let nothing = SeenRadius { config: None, clients: None, users: None, unit: "inactive".into() };

        assert_eq!(
            plan(&nothing, &files, false),
            Plan { write_config: true, write_clients: true, write_users: true, unit: Unit::Start }
        );
    }
}
