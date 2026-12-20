//! dnsmasq: its configuration file and its hosts file written only when they differ, and its unit
//! started through PID 1 when it isn't running. dnsmasq reads its configuration only when it starts,
//! so a new file means a restart; and since the file follows only the LAN subnet and the group
//! subnets, dnsmasq is restarted only when one of them changes. The hosts file, which changes with
//! every device moved between groups, it reads again on SIGHUP, which the HAL sends through PID 1.
//! Leases live through a restart anyway, in the lease file on `/var`.
//!
//! The unit isn't tied to the HAL: a HAL that stops or restarts leaves DHCP running.

use std::time::Duration;

use crate::{
    readback::{self, SeenDhcp},
    render::{
        Os,
        dnsmasq::{CONFIG, HOSTS, UNIT, host_lines, moves, settings},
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
    /// Whether to write the hosts file.
    pub write_hosts: bool,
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
    /// Have it read the hosts file again (SIGHUP): only the hosts changed.
    Reload,
}

/// What to change, with the files `on_disk` (each if it is there: the configuration, then the hosts
/// file), the `rendered` ones, and whether the unit is `active` now.
pub fn plan(on_disk: (Option<&str>, Option<&str>), rendered: (&str, &str), active: bool) -> Plan {
    let write = on_disk.0.is_none_or(|now| settings(now) != settings(rendered.0));
    let write_hosts = on_disk.1.is_none_or(|now| host_lines(now) != host_lines(rendered.1));
    let unit = match (active, write, write_hosts) {
        (false, _, _) => Unit::Start,
        (true, true, _) => Unit::Restart,
        (true, false, true) => Unit::Reload,
        (true, false, false) => Unit::Leave,
    };
    Plan { write, write_hosts, unit }
}

/// Brings dnsmasq to `os`, then reads it back. Fails, saying how it still differs, when it doesn't
/// match.
pub async fn converge(os: &Os) -> Result<(), String> {
    let before = seen().await?;
    let on_disk = (before.config.as_deref(), before.hosts.as_deref());
    let plan = plan(on_disk, (&os.dnsmasq, &os.dnsmasq_hosts), before.unit == "active");
    // The hosts file first: dnsmasq reads it as it starts.
    if plan.write_hosts {
        tracing::info!("dnsmasq: writing {HOSTS}");
        write(HOSTS, &os.dnsmasq_hosts)?;
    }
    if plan.write {
        tracing::info!("dnsmasq: writing {CONFIG}");
        write(CONFIG, &os.dnsmasq)?;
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
        Unit::Reload => {
            tracing::info!("{UNIT}: reading its hosts again");
            tools::run("systemctl", &["kill", "--signal=SIGHUP", "--kill-whom=main", UNIT]).await?;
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

/// A file at `at`, written aside and renamed, so dnsmasq never reads half of it.
fn write(at: &str, text: &str) -> Result<(), String> {
    let path = std::path::Path::new(at);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let aside = format!("{at}.new");
    std::fs::write(&aside, text).map_err(|e| format!("{aside}: {e}"))?;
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

/// The configuration and hosts files as they are, and the unit's state.
async fn seen() -> Result<SeenDhcp, String> {
    let (config, hosts) = (read(CONFIG)?, read(HOSTS)?);
    let unit = tools::run("systemctl", &["show", "--property=ActiveState", "--value", UNIT]).await?;
    Ok(SeenDhcp { config, hosts, unit: unit.trim().into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{
        dnsmasq::{Quiet, config},
        networkd::Lan,
    };

    fn on(address: &str) -> String {
        config(&Lan { address: address.parse().unwrap(), prefix: 24 }, &[], &[], None, Default::default(), Quiet::No)
    }

    const HOSTS: &str = "02:00:00:00:00:01,set:group-home\n";

    #[test]
    fn the_same_files_with_dnsmasq_running_change_nothing() {
        let rendered = on("192.168.37.1");

        assert_eq!(
            plan((Some(&format!("# a note\n{rendered}")), Some(HOSTS)), (&rendered, HOSTS), true),
            Plan { write: false, write_hosts: false, unit: Unit::Leave }
        );
    }

    #[test]
    fn a_new_lan_subnet_rewrites_the_file_and_restarts_dnsmasq() {
        assert_eq!(
            plan((Some(&on("192.168.37.1")), Some(HOSTS)), (&on("192.168.38.1"), HOSTS), true),
            Plan { write: true, write_hosts: false, unit: Unit::Restart }
        );
    }

    #[test]
    fn a_device_moved_between_groups_rewrites_only_the_hosts_which_dnsmasq_reads_again_on_sighup() {
        let rendered = on("192.168.37.1");

        assert_eq!(
            plan((Some(&rendered), Some("")), (&rendered, HOSTS), true),
            Plan { write: false, write_hosts: true, unit: Unit::Reload }
        );
    }

    #[test]
    fn dnsmasq_that_isnt_running_is_started_with_its_files_written_first_when_they_differ() {
        let rendered = on("192.168.37.1");

        assert_eq!(
            plan((None, None), (&rendered, HOSTS), false),
            Plan { write: true, write_hosts: true, unit: Unit::Start }
        );
        assert_eq!(
            plan((Some(&rendered), Some(HOSTS)), (&rendered, HOSTS), false),
            Plan { write: false, write_hosts: false, unit: Unit::Start }
        );
    }
}
