//! procd's services: the daemons the HAL runs, each defined by the HAL over ubus when it starts it, so
//! nothing starts one before the HAL has written its files. procd starts one that ends again by
//! itself, for as long as it is defined, and none is tied to the HAL.
//!
//! What a unit runs is what Debian's runs ([`daemon`]). A daemon is ready once it listens on its port,
//! which is what systemd's units wait for on Debian in their own ways.

use std::{collections::BTreeMap, os::unix::fs::chown, path::Path, time::Duration};

use serde::Deserialize;
use serde_json::json;

use crate::{
    announced,
    hal::{RADIOS, WIFI},
    render::{dnsmasq, mdns, radius, unbound},
    tools::run,
};

/// The one instance each service has.
const INSTANCE: &str = "main";

/// How long a daemon may take from its start to listening, and to end once stopped. procd kills one
/// that hasn't ended in 5 seconds.
const WITHIN: Duration = Duration::from_secs(6);

/// How long a daemon that ends again and again is given.
const DOESNT_STAY_UP: Duration = Duration::from_millis(2500);

const LOOK_EVERY: Duration = Duration::from_millis(50);

/// What a service runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Daemon {
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Who runs it: root unless named.
    pub user: Option<&'static str>,
    /// The UDP port it listens on once it is ready.
    pub udp_port: Option<u16>,
    /// A command that says what is wrong with its files, run before it starts.
    pub check: Option<Vec<String>>,
}

/// The arguments in `line`, split at its spaces.
fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(String::from).collect()
}

/// What `unit` runs on OpenWrt; `radios` is the radio's `CONFIGS=` line ([`crate::hal`] writes it).
fn daemon(unit: &str, radios: Option<&str>) -> Result<Daemon, String> {
    match unit {
        dnsmasq::UNIT => Ok(Daemon {
            command: words(&format!("/usr/sbin/dnsmasq --keep-in-foreground --conf-file={}", dnsmasq::CONFIG)),
            udp_port: Some(67),
            check: Some(words(&format!("/usr/sbin/dnsmasq --test --conf-file={}", dnsmasq::CONFIG))),
            ..Daemon::default()
        }),
        unbound::UNIT => Ok(Daemon {
            command: words(&format!("/usr/sbin/unbound -d -p -c {}", unbound::CONFIG)),
            udp_port: Some(53),
            ..Daemon::default()
        }),
        radius::UNIT => Ok(Daemon {
            command: words(&format!("/usr/sbin/radiusd -f -d {}", radius::DIR)),
            udp_port: Some(radius::PORT),
            ..Daemon::default()
        }),
        mdns::UNIT => Ok(Daemon {
            command: words(&format!("/usr/libexec/wrenway/wrenway-mdns {}", mdns::CONFIG)),
            user: Some("nobody"),
            udp_port: Some(5353),
            ..Daemon::default()
        }),
        WIFI => {
            let configs = radios
                .and_then(|text| text.lines().find_map(|line| line.strip_prefix("CONFIGS=")))
                .ok_or("no radio has a configuration yet")?;
            Ok(Daemon { command: words(&format!("/usr/sbin/hostapd {configs}")), ..Daemon::default() })
        }
        _ => Err(format!("OpenWrt has no {unit}")),
    }
}

/// The name of `unit`'s service: every one of the HAL's starts with `wrenway-`, apart from what
/// OpenWrt's own packages define.
fn name(unit: &str) -> String {
    let name = unit.strip_suffix(".service").unwrap_or(unit);
    match name.starts_with("wrenway-") {
        true => name.into(),
        false => format!("wrenway-{name}"),
    }
}

/// The message that defines `service` as running `daemon`: started again a second after it ends,
/// however often it does.
fn definition(service: &str, daemon: &Daemon) -> String {
    let mut instance = json!({
        "command": daemon.command,
        "env": daemon.env,
        "respawn": ["3600", "1", "0"],
        "stdout": true,
        "stderr": true,
    });
    if let Some(user) = daemon.user {
        instance["user"] = user.into();
    }
    json!({ "name": service, "instances": { INSTANCE: instance } }).to_string()
}

/// How procd has a service now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Nothing defines it: never started, or stopped.
    Undefined,
    /// Running, as this process.
    Running(u32),
    /// It ended, and procd is about to start it again.
    Ended,
}

/// How `service` is, in what `ubus call service list` says.
fn listed(json: &str, service: &str) -> Result<State, String> {
    #[derive(Deserialize)]
    struct Service {
        #[serde(default)]
        instances: BTreeMap<String, Instance>,
    }
    #[derive(Deserialize)]
    struct Instance {
        #[serde(default)]
        running: bool,
        pid: Option<u32>,
    }
    let services: BTreeMap<String, Service> =
        serde_json::from_str(json).map_err(|e| format!("procd's list of services: {e}"))?;
    let instance = services.get(service).and_then(|s| s.instances.get(INSTANCE));
    Ok(match instance {
        None => State::Undefined,
        Some(Instance { running: true, pid: Some(pid) }) => State::Running(*pid),
        Some(_) => State::Ended,
    })
}

async fn now(service: &str) -> Result<State, String> {
    listed(&run("ubus", &["call", "service", "list", &json!({ "name": service }).to_string()]).await?, service)
}

/// `unit`'s state, in systemd's words.
pub async fn state(unit: &str) -> Result<String, String> {
    Ok(match now(&name(unit)).await? {
        State::Undefined => "inactive",
        State::Running(_) => "active",
        State::Ended => "activating",
    }
    .into())
}

/// `unit`'s current run: its process, another with each start.
pub async fn invocation(unit: &str) -> Result<String, String> {
    Ok(match now(&name(unit)).await? {
        State::Running(pid) => pid.to_string(),
        State::Undefined | State::Ended => String::new(),
    })
}

/// Starts `unit` on the files the HAL wrote, stopping it first when it runs, and waits until it is
/// ready.
pub async fn start(unit: &str) -> Result<(), String> {
    let daemon = daemon(unit, std::fs::read_to_string(RADIOS).ok().as_deref())?;
    prepare(unit)?;
    if let Some((program, args)) = daemon.check.as_deref().and_then(|c| c.split_first()) {
        run(program, args).await?;
    }
    start_as(&name(unit), &daemon).await
}

/// Starts `service` as `daemon`, stopping it first when it runs, and waits until it is ready.
pub async fn start_as(service: &str, daemon: &Daemon) -> Result<(), String> {
    stop_service(service).await?;
    run("ubus", &["call", "service", "set", &definition(service, daemon)]).await?;
    let started = tokio::time::Instant::now();
    loop {
        let state = now(service).await?;
        if matches!(state, State::Running(_)) && daemon.udp_port.is_none_or(listening) {
            return Ok(());
        }
        let within = if matches!(state, State::Running(_)) { WITHIN } else { DOESNT_STAY_UP };
        if started.elapsed() > within {
            return Err(match state {
                State::Running(_) => format!("{service} runs, and listens on nothing"),
                State::Ended | State::Undefined => {
                    let said = super::log::last_said(&daemon.command).await;
                    format!("{service} doesn't stay up: {}", said.as_deref().unwrap_or("it says nothing"))
                }
            });
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

/// What a daemon needs of the box before it starts, as Debian's packages and units see to there.
fn prepare(unit: &str) -> Result<(), String> {
    let make = |dir: &Path| std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()));
    match unit {
        dnsmasq::UNIT => make(Path::new(dnsmasq::LEASE_FILE).parent().expect("the lease file is in a directory")),
        radius::UNIT => {
            let dir = Path::new("/run/freeradius");
            make(dir)?;
            let to = dir.join("clients.conf");
            std::fs::copy(radius::CLIENTS, &to).map(drop).map_err(|e| format!("{}: {e}", to.display()))
        }
        // The responder's own directory, as `RuntimeDirectory=` makes it where systemd runs it.
        mdns::UNIT => {
            const NOBODY: u32 = 65534;
            let dir = Path::new(announced::FILE).parent().expect("the file is in a directory");
            make(dir)?;
            chown(dir, Some(NOBODY), Some(NOBODY)).map_err(|e| format!("{}: {e}", dir.display()))
        }
        _ => Ok(()),
    }
}

/// Stops `unit`, and waits for it to end.
pub async fn stop(unit: &str) -> Result<(), String> {
    stop_service(&name(unit)).await
}

/// Takes `service` away from procd, which ends it, and waits until its process is gone: its ports are
/// free then.
pub async fn stop_service(service: &str) -> Result<(), String> {
    let state = now(service).await?;
    if state == State::Undefined {
        return Ok(());
    }
    run("ubus", &["call", "service", "delete", &json!({ "name": service }).to_string()]).await?;
    let State::Running(pid) = state else { return Ok(()) };
    let process = format!("/proc/{pid}");
    let stopped = tokio::time::Instant::now();
    while Path::new(&process).exists() {
        if stopped.elapsed() > WITHIN {
            return Err(format!("{service} doesn't end"));
        }
        tokio::time::sleep(LOOK_EVERY).await;
    }
    Ok(())
}

/// SIGHUP to `unit`'s process.
pub async fn hang_up(unit: &str) -> Result<(), String> {
    signal(&name(unit), 1).await
}

/// Sends signal number `signal` to `service`'s process.
pub async fn signal(service: &str, signal: u32) -> Result<(), String> {
    run("ubus", &["call", "service", "signal", &json!({ "name": service, "signal": signal }).to_string()])
        .await
        .map(drop)
}

/// Whether anything listens on UDP `port`.
fn listening(port: u16) -> bool {
    std::fs::read_to_string("/proc/net/udp").is_ok_and(|table| bound(&table, port))
}

/// Whether a socket is bound to `port` in the kernel's `table` of UDP sockets (`/proc/net/udp`).
fn bound(table: &str, port: u16) -> bool {
    let port = format!(":{port:04X}");
    table.lines().skip(1).filter_map(|line| line.split_whitespace().nth(1)).any(|local| local.ends_with(&port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_unit_the_hal_starts_has_a_service_and_an_unknown_one_none() {
        for unit in [dnsmasq::UNIT, unbound::UNIT, radius::UNIT, mdns::UNIT] {
            assert!(daemon(unit, None).unwrap().command[0].starts_with('/'), "{unit}");
        }
        assert!(daemon("ssh.service", None).is_err());
        assert_eq!(name(unbound::UNIT), "wrenway-unbound");
        assert_eq!(name(dnsmasq::UNIT), "wrenway-dnsmasq");
    }

    #[test]
    fn the_radios_service_runs_hostapd_on_the_files_the_hal_wrote() {
        let command = daemon(WIFI, Some("CONFIGS=/run/a.hostapd /run/b.hostapd\n")).unwrap().command;

        assert_eq!(command, ["/usr/sbin/hostapd", "/run/a.hostapd", "/run/b.hostapd"]);
        assert!(daemon(WIFI, None).is_err());
    }

    #[test]
    fn a_service_is_running_ended_or_undefined_as_procd_lists_it() {
        let running = r#"{"wt":{"instances":{"main":{"running":true,"pid":2196,"command":["/bin/sh"]}}}}"#;
        let ended = r#"{"wt":{"instances":{"main":{"running":false,"command":["/bin/sh"],"exit_code":137}}}}"#;

        assert_eq!(listed(running, "wt"), Ok(State::Running(2196)));
        assert_eq!(listed(ended, "wt"), Ok(State::Ended));
        assert_eq!(listed("{}", "wt"), Ok(State::Undefined));
        assert!(listed("not JSON", "wt").is_err());
    }

    #[test]
    fn a_service_is_started_again_for_as_long_as_it_is_defined() {
        let daemon = Daemon { command: words("/usr/sbin/unbound -d"), user: Some("nobody"), ..Daemon::default() };

        let message: serde_json::Value = serde_json::from_str(&definition("wrenway-unbound", &daemon)).unwrap();

        let main = &message["instances"]["main"];
        assert_eq!(main["command"], json!(["/usr/sbin/unbound", "-d"]));
        assert_eq!(main["respawn"], json!(["3600", "1", "0"]));
        assert_eq!(main["user"], "nobody");
    }

    #[test]
    fn a_port_is_listened_on_once_a_socket_is_bound_to_it() {
        let table = "   sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid\n\
                     \x20  74: 0100007F:0035 00000000:0000 07 00000000:00000000 00:00000000 00000000   453\n";

        assert!(bound(table, 53));
        assert!(!bound(table, 67));
    }
}
