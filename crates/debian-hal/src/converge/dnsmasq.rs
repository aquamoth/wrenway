//! dnsmasq: its configuration file written only when it differs, and its unit started through PID 1
//! when it isn't running. dnsmasq reads its configuration only when it starts, so a new file means
//! a restart; and since the file follows only the LAN subnet, dnsmasq is restarted only when the
//! subnet changes. Leases live through a restart anyway, in the lease file on `/var`.
//!
//! The unit isn't tied to the HAL: a HAL that stops or restarts leaves DHCP running.

use std::time::Duration;

use crate::{
    readback::{self, SeenDhcp},
    render::{
        Os,
        dnsmasq::{CONFIG, UNIT, moves, settings},
    },
    tools,
};

/// How long the HAL waits for systemd to start dnsmasq: inside the core's 10 seconds.
const START_WITHIN: Duration = Duration::from_secs(5);

/// What to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Whether to write the configuration file.
    pub write: bool,
    /// What to have systemd do with dnsmasq's unit.
    pub unit: Unit,
}

/// What to have systemd do with dnsmasq's unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Leave it running.
    Leave,
    /// Start it: it isn't running.
    Start,
    /// Restart it: it runs on a configuration that is no longer the HAL's.
    Restart,
}

/// What to change, with the file `on_disk` (if there is one), the `rendered` one, and whether the
/// unit is `active` now.
pub fn plan(on_disk: Option<&str>, rendered: &str, active: bool) -> Plan {
    let write = on_disk.is_none_or(|now| settings(now) != settings(rendered));
    let unit = match (active, write) {
        (false, _) => Unit::Start,
        (true, true) => Unit::Restart,
        (true, false) => Unit::Leave,
    };
    Plan { write, unit }
}

/// Brings dnsmasq to `os`, then reads it back. Fails, saying how it still differs, when it doesn't
/// match.
pub async fn converge(os: &Os) -> Result<(), String> {
    let before = seen().await?;
    let plan = plan(before.config.as_deref(), &os.dnsmasq, before.unit == "active");
    if plan.write {
        tracing::info!("dnsmasq: writing {CONFIG}");
        write(&os.dnsmasq)?;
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
            tracing::info!("restarting {UNIT}: its configuration changed");
            systemctl("restart").await?;
        }
    }
    let differences = readback::dhcp(os, &seen().await?);
    if differences.is_empty() {
        Ok(())
    } else {
        Err(format!("the DHCP area didn't converge: {}", differences.join("; ")))
    }
}

/// Whether converging to `os` moves the LAN dnsmasq serves ([`moves`]): a new subnet, or a new
/// address for the appliance, where dnsmasq served before.
pub fn moves_lan(os: &Os) -> bool {
    moves(std::fs::read_to_string(CONFIG).ok().as_deref(), &os.dnsmasq)
}

/// How dnsmasq differs from `os` now, for the drift loop: nothing while systemd starts or stops it
/// on its own (as after a crash), which the next readback looks at again.
pub async fn drifted(os: &Os) -> Result<Vec<String>, String> {
    let seen = seen().await?;
    if crate::drift::unit_settling(&seen.unit) {
        return Ok(Vec::new());
    }
    Ok(readback::dhcp(os, &seen))
}

/// `systemctl VERB` on dnsmasq's unit, waiting for systemd to carry it out: once started, dnsmasq is
/// on the bus (`Type=dbus`).
async fn systemctl(verb: &str) -> Result<(), String> {
    match tokio::time::timeout(START_WITHIN, tools::run("systemctl", &[verb, UNIT])).await {
        Ok(done) => done.map(|_| ()),
        Err(_) => Err(format!("systemctl {verb} {UNIT} took more than {} s", START_WITHIN.as_secs())),
    }
}

/// The file, written aside and renamed, so dnsmasq never reads half of it.
fn write(text: &str) -> Result<(), String> {
    let path = std::path::Path::new(CONFIG);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let aside = format!("{CONFIG}.new");
    std::fs::write(&aside, text).map_err(|e| format!("{aside}: {e}"))?;
    std::fs::rename(&aside, CONFIG).map_err(|e| format!("{CONFIG}: {e}"))
}

/// The configuration file as it is, and the unit's state.
async fn seen() -> Result<SeenDhcp, String> {
    let config = match std::fs::read_to_string(CONFIG) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{CONFIG}: {e}")),
    };
    let unit = tools::run("systemctl", &["show", "--property=ActiveState", "--value", UNIT]).await?;
    Ok(SeenDhcp { config, unit: unit.trim().into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::dnsmasq::config;

    fn on(address: &str) -> String {
        config(address.parse().unwrap(), 24)
    }

    #[test]
    fn the_same_file_with_dnsmasq_running_changes_nothing() {
        let rendered = on("192.168.37.1");

        assert_eq!(
            plan(Some(&format!("# a note\n{rendered}")), &rendered, true),
            Plan { write: false, unit: Unit::Leave }
        );
    }

    #[test]
    fn a_new_lan_subnet_rewrites_the_file_and_restarts_dnsmasq() {
        assert_eq!(
            plan(Some(&on("192.168.37.1")), &on("192.168.38.1"), true),
            Plan { write: true, unit: Unit::Restart }
        );
    }

    #[test]
    fn dnsmasq_that_isnt_running_is_started_with_its_file_written_first_when_it_differs() {
        let rendered = on("192.168.37.1");

        assert_eq!(plan(None, &rendered, false), Plan { write: true, unit: Unit::Start });
        assert_eq!(plan(Some(&rendered), &rendered, false), Plan { write: false, unit: Unit::Start });
    }
}
