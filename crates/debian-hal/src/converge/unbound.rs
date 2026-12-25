//! The resolver's converger: Unbound's file, its unit, and where it forwards.
//!
//! - The file is written only when it differs, whole, in one rename.
//! - Unbound is started through PID 1 when it isn't running, and restarted only when the part of
//!   the file that isn't the forwarders changed (the LAN subnet, a group subnet, or the name filters).
//!   It runs in Debian's unit, not tied to the HAL, so a HAL restart doesn't stop it, and the unit
//!   restarts it after a crash.
//! - New forwarders reach a running Unbound through `unbound-control forward`, which keeps the
//!   cache.
//!
//! Then it reads Unbound back over its control socket (its forwarders, its local data, its captive
//! view's and each group view's), and a difference fails the convergence.

use std::collections::BTreeSet;

use wrenway_upgrade_file::Sha256;

use crate::{
    readback,
    render::{
        name_filters::Filtered,
        unbound::{CONFIG, CONTROL, CONTROL_CONFIG, FILTERED, UNIT, Unbound, VIEW, ZONES, restarting_part},
    },
    services, tools,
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
    for step in plan(unbound, on_disk.as_deref(), services::state(UNIT).await? == "active") {
        match step {
            Step::Write => write_whole(CONFIG, &unbound.config)?,
            Step::Start => {
                tracing::info!("starting Unbound");
                services::start(UNIT).await?;
            }
            Step::Restart => {
                tracing::info!("restarting Unbound: its listeners or the names it filters changed");
                services::restart(UNIT).await?;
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
    let state = services::state(UNIT).await?;
    if crate::drift::unit_settling(&state) {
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

/// Writes the name filters' `zones` to a file of their own, named after what is in it, unless it is there
/// already, and answers where it is.
pub fn write_zones(zones: &str) -> Result<String, String> {
    let mut sha256 = Sha256::default();
    sha256.update(zones.as_bytes());
    let path = format!("{ZONES}{}.conf", &sha256.finish()[..16]);
    if !std::path::Path::new(&path).exists() {
        write_whole(&path, zones)?;
    }
    Ok(path)
}

/// Remembers that Unbound filters as `filtered`, for a HAL that is started again ([`filtered_before`]), and
/// deletes every file of zones but its.
pub fn keep_filtered(filtered: &Filtered) -> Result<(), String> {
    write_whole(FILTERED, &serde_json::to_string(filtered).map_err(|e| e.to_string())?)?;
    let used = filtered.zones.as_str();
    let folder = std::path::Path::new(ZONES).parent().expect("the zones are in a folder");
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.to_str().is_some_and(|path| path.starts_with(ZONES) && path != used) {
            let _ = std::fs::remove_file(&path);
        }
    }
    Ok(())
}

/// The name filters an earlier run of the HAL left Unbound with: none when it has none of them now.
pub fn filtered_before() -> Filtered {
    let kept = std::fs::read_to_string(FILTERED).ok().and_then(|text| serde_json::from_str::<Filtered>(&text).ok());
    let now = std::fs::read_to_string(CONFIG).unwrap_or_default();
    kept.filter(|kept| !kept.zones.is_empty() && now.contains(&kept.zones)).unwrap_or_default()
}

/// Whether Unbound filters names now, by its file: the name filters of an earlier run of the HAL.
pub fn filters() -> bool {
    std::fs::read_to_string(CONFIG).is_ok_and(|text| text.contains(ZONES))
}

/// `unbound-control` with a file that names the control socket.
async fn control<S: AsRef<str>>(args: &[S]) -> Result<String, String> {
    if !std::path::Path::new(CONTROL_CONFIG).exists() {
        let text = format!("remote-control:\n\tcontrol-enable: yes\n\tcontrol-interface: {CONTROL}\n");
        write_whole(CONTROL_CONFIG, &text)?;
    }
    let mut all = vec!["-c", CONTROL_CONFIG];
    all.extend(args.iter().map(AsRef::as_ref));
    tools::run("unbound-control", &all).await
}

/// Writes `text` to `path` whole: a restart of Unbound never reads half of it.
fn write_whole(path: &str, text: &str) -> Result<(), String> {
    let path = std::path::Path::new(path);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let new = path.with_extension("conf.new");
    std::fs::write(&new, text).map_err(|e| format!("{}: {e}", new.display()))?;
    std::fs::rename(&new, path).map_err(|e| format!("{}: {e}", path.display()))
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
    fn other_name_filters_restart_unbound_and_the_same_again_dont() {
        let filtering = |zones: &str| {
            unbound("192.168.37.1", 53).filtering(&format!("\tdefine-tag: \"kids.no\"\n\tinclude: \"{zones}\"\n"))
        };
        let (before, after) = (filtering("/run/names-1.conf"), filtering("/run/names-2.conf"));

        assert_eq!(plan(&before, Some(&before.config), true), []);
        assert_eq!(plan(&after, Some(&before.config), true), [Step::Write, Step::Restart]);
        assert_eq!(unbound("192.168.37.1", 53).filtering(""), unbound("192.168.37.1", 53), "none change nothing");
    }

    #[test]
    fn a_new_lan_subnet_restarts_unbound() {
        let before = unbound("192.168.37.1", 53);

        assert_eq!(plan(&unbound("192.168.38.1", 53), Some(&before.config), true), [Step::Write, Step::Restart]);
    }
}
