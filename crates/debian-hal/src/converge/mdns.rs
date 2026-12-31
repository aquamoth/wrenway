//! The mDNS responder's converger: its file and its unit (`wrenway-mdns.service`).
//!
//! - The file is written only when it differs, whole, in one rename.
//! - The responder is started through PID 1 when it isn't running. It reads a changed file by itself. It
//!   runs in the image's unit, not tied to the HAL, so a HAL restart doesn't stop it.
//!
//! Then its unit is read back: active, with the HAL's file.

use crate::{
    discovery::Group,
    mdns::Held,
    readback::files::settings,
    render::mdns::{CONFIG, UNIT, groups, unlisted},
    services,
};

/// What the converger does to the responder's file and unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Write the file.
    Write,
    /// Start the responder, which isn't running.
    Start,
}

/// The steps that bring the responder to `config`, given the file `on_disk` now and whether it is
/// `running`.
pub fn plan(config: &str, on_disk: Option<&str>, running: bool) -> Vec<Step> {
    let same = on_disk.is_some_and(|text| settings(text) == settings(config));
    let write = (!same).then_some(Step::Write);
    write.into_iter().chain((!running).then_some(Step::Start)).collect()
}

/// Converges the responder to `config`, then reads it back. Fails, saying how it still differs.
pub async fn converge(config: &str) -> Result<(), String> {
    let on_disk = on_disk()?;
    for step in plan(config, on_disk.as_deref(), services::state(UNIT).await? == "active") {
        match step {
            Step::Write => write(config)?,
            Step::Start => {
                tracing::info!("starting the mDNS responder");
                services::start(UNIT).await?;
            }
        }
    }
    let differences = drifted(config).await?;
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("the mDNS responder didn't converge: {}", differences.join("; ")))
    }
}

/// How the responder differs from `config` now: its unit, and its file. Nothing while systemd starts
/// or stops it on its own (as after a crash), which the next readback looks at again.
pub async fn drifted(config: &str) -> Result<Vec<String>, String> {
    let state = services::state(UNIT).await?;
    if crate::drift::unit_settling(&state) {
        return Ok(Vec::new());
    }
    let mut differences = Vec::new();
    if state != "active" {
        differences.push(format!("{UNIT} is {state}"));
    }
    match on_disk()? {
        Some(text) if settings(&text) != settings(config) => {
            differences.push(format!("{CONFIG} isn't as the HAL wrote it"))
        }
        Some(_) => {}
        None => differences.push(format!("{CONFIG} is missing")),
    }
    Ok(differences)
}

/// The groups the file on disk names, and the subnets the box isn't listed for: none without one.
pub fn groups_now() -> Result<(Vec<Group>, Vec<Held>), String> {
    Ok(on_disk()?.map(|text| (groups(&text), unlisted(&text))).unwrap_or_default())
}

fn on_disk() -> Result<Option<String>, String> {
    match std::fs::read_to_string(CONFIG) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{CONFIG}: {e}")),
    }
}

/// Writes the file whole: a restart never reads half of it.
fn write(config: &str) -> Result<(), String> {
    let path = std::path::Path::new(CONFIG);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let new = path.with_extension("conf.new");
    std::fs::write(&new, config).map_err(|e| format!("{}: {e}", new.display()))?;
    std::fs::rename(&new, path).map_err(|e| format!("{CONFIG}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::mdns::config;

    #[test]
    fn its_first_file_is_written_and_it_is_started_and_a_new_one_only_written() {
        let lan = config(&["lan".into()], &[], &[]);
        let vlans = config(&["lan".into(), "lan.10".into()], &[], &[]);

        assert_eq!(plan(&lan, None, false), [Step::Write, Step::Start]);
        assert_eq!(plan(&lan, Some(&format!("# a note\n{lan}")), true), []);
        assert_eq!(plan(&lan, Some(&lan), false), [Step::Start], "one that crashed is started");
        assert_eq!(plan(&vlans, Some(&lan), true), [Step::Write]);
    }
}
