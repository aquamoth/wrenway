//! The resolver's converger: Unbound's file, its unit, and where it forwards.
//!
//! - The file is written only when it differs, whole, in one rename.
//! - Unbound is started through PID 1 when it isn't running, and restarted only when the part of
//!   the file that isn't the forwarders changed (the LAN subnet, or a group subnet). It runs in Debian's unit, not
//!   tied to the HAL, so a HAL restart doesn't stop it, and the unit restarts it after a crash.
//! - New forwarders reach a running Unbound through `unbound-control forward`, which keeps the
//!   cache.
//!
//! Then it reads Unbound back over its control socket (its forwarders, its local data, its captive
//! view's and each group view's), and a difference fails the convergence.

use std::collections::BTreeSet;

use crate::{
    readback,
    render::unbound::{CONFIG, UNIT, Unbound, VIEW, restarting_part},
    tools,
};

/// What the converger does to Unbound's file and unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Write the file.
    Write,
    /// Start Unbound, which isn't running.
    Start,
    /// Restart Unbound, whose listeners or local data changed.
    Restart,
}

/// The steps that bring Unbound's file and unit to `unbound`, given the file `on_disk` now and
/// whether Unbound is `running`. Forwarders alone never restart it.
pub fn plan(unbound: &Unbound, on_disk: Option<&str>, running: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    if on_disk != Some(unbound.config.as_str()) {
        steps.push(Step::Write);
    }
    let same_listeners = on_disk.is_some_and(|text| restarting_part(text) == restarting_part(&unbound.config));
    if !running {
        steps.push(Step::Start);
    } else if !same_listeners {
        steps.push(Step::Restart);
    }
    steps
}

/// Converges Unbound to `unbound`, then reads it back. Fails, saying how it still differs.
pub async fn converge(unbound: &Unbound) -> Result<(), String> {
    let on_disk = match std::fs::read_to_string(CONFIG) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{CONFIG}: {e}")),
    };
    let state = tools::run("systemctl", &["show", "--property=ActiveState", "--value", UNIT]).await?;
    for step in plan(unbound, on_disk.as_deref(), state.trim() == "active") {
        match step {
            Step::Write => write(&unbound.config)?,
            Step::Start => {
                tracing::info!("starting Unbound");
                tools::run("systemctl", &["start", UNIT]).await?;
            }
            Step::Restart => {
                tracing::info!("restarting Unbound: its listeners changed");
                tools::run("systemctl", &["restart", UNIT]).await?;
            }
        }
    }

    let forwarders = readback::unbound::forwarders(&control(&["forward"]).await?)?;
    if forwarders != unbound.forwarders {
        tracing::info!("Unbound forwards to {}", describe(&unbound.forwarders));
        let mut forward = vec!["forward".to_string()];
        if unbound.forwarders.is_empty() {
            forward.push("off".into());
        } else {
            forward.extend(unbound.forwarders.iter().map(ToString::to_string));
        }
        control(&forward).await?;
    }

    let differences = read_back(unbound).await?;
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("the resolver didn't converge: {}", differences.join("; ")))
    }
}

/// How Unbound differs from `unbound` now, over its control socket.
async fn read_back(unbound: &Unbound) -> Result<Vec<String>, String> {
    let forwarders = readback::unbound::forwarders(&control(&["forward"]).await?)?;
    let local_data = readback::unbound::local_data(&control(&["list_local_data"]).await?)?;
    let captive_data = readback::unbound::local_data(&control(&["view_list_local_data", VIEW]).await?)?;
    let mut group_data = std::collections::BTreeMap::new();
    for view in unbound.group_data.keys() {
        let listed = readback::unbound::local_data(&control(&["view_list_local_data", view]).await?)?;
        group_data.insert(view.clone(), listed);
    }
    Ok(readback::unbound::resolver(unbound, &forwarders, &local_data, &captive_data, &group_data))
}

/// How Unbound differs from `unbound` now, for the drift loop: its unit, its file (edited but not
/// loaded yet counts too), and what it says over its control socket. Nothing while systemd starts
/// or stops it on its own (as after a crash), which the next readback looks at again.
pub async fn drifted(unbound: &Unbound) -> Result<Vec<String>, String> {
    let state = tools::run("systemctl", &["show", "--property=ActiveState", "--value", UNIT]).await?;
    let state = state.trim();
    if crate::drift::unit_settling(state) {
        return Ok(Vec::new());
    }
    if state != "active" {
        return Ok(vec![format!("{UNIT} is {state}")]);
    }
    let mut differences = Vec::new();
    match std::fs::read_to_string(CONFIG) {
        Ok(text) if readback::unbound::settings(&text) != readback::unbound::settings(&unbound.config) => {
            differences.push(format!("{CONFIG} isn't as the HAL wrote it"));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => differences.push(format!("{CONFIG} is missing")),
        Err(e) => return Err(format!("{CONFIG}: {e}")),
    }
    differences.extend(read_back(unbound).await?);
    Ok(differences)
}

/// `unbound-control` with the HAL's file, which names the control socket.
async fn control<S: AsRef<str>>(args: &[S]) -> Result<String, String> {
    let mut all = vec!["-c", CONFIG];
    all.extend(args.iter().map(AsRef::as_ref));
    tools::run("unbound-control", &all).await
}

/// Writes the file whole: a restart of Unbound never reads half of it.
fn write(config: &str) -> Result<(), String> {
    let path = std::path::Path::new(CONFIG);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let new = path.with_extension("conf.new");
    std::fs::write(&new, config).map_err(|e| format!("{}: {e}", new.display()))?;
    std::fs::rename(&new, path).map_err(|e| format!("{CONFIG}: {e}"))
}

fn describe(forwarders: &BTreeSet<std::net::Ipv4Addr>) -> String {
    if forwarders.is_empty() {
        return "nothing: it resolves from the root itself".into();
    }
    forwarders.iter().map(ToString::to_string).collect::<Vec<_>>().join(" and ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::unbound::render;

    fn unbound(lan: &str, forwarder: u8) -> Unbound {
        render(lan.parse().unwrap(), &[], &[std::net::Ipv4Addr::new(198, 51, 100, forwarder)])
    }

    #[test]
    fn before_its_first_file_unbound_is_written_and_started() {
        assert_eq!(plan(&unbound("192.168.37.1", 53), None, false), [Step::Write, Step::Start]);
    }

    #[test]
    fn a_running_unbound_with_its_file_is_left_alone_and_one_that_crashed_is_started() {
        let now = unbound("192.168.37.1", 53);

        assert_eq!(plan(&now, Some(&now.config), true), []);
        assert_eq!(plan(&now, Some(&now.config), false), [Step::Start]);
    }

    #[test]
    fn new_forwarders_rewrite_the_file_without_a_restart() {
        let before = unbound("192.168.37.1", 53);

        assert_eq!(plan(&unbound("192.168.37.1", 54), Some(&before.config), true), [Step::Write]);
    }

    #[test]
    fn a_new_lan_subnet_restarts_unbound() {
        let before = unbound("192.168.37.1", 53);

        assert_eq!(plan(&unbound("192.168.38.1", 53), Some(&before.config), true), [Step::Write, Step::Restart]);
    }
}
