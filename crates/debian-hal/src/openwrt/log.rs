//! What the daemons log: logd's ring, read with `logread`. procd hands it what each writes to its
//! output, with the program's name, and those that log to syslog do themselves.

use std::process::Stdio;

use tokio::process::{Child, Command};

use crate::tools::run;

/// A line of `logread -t`: when it was logged (seconds since the epoch), the program, and what it said.
fn line(line: &str) -> Option<(u64, &str, &str)> {
    let (_, rest) = line.split_once(" [")?;
    let (at, rest) = rest.split_once("] ")?;
    let at = at.split('.').next()?.parse().ok()?;
    let (_, rest) = rest.split_once(' ')?;
    let (program, said) = rest.split_once(": ")?;
    Some((at, program.split('[').next()?, said))
}

/// What `program` said in `log` since `since` (seconds since the epoch), a line each.
fn said(log: &str, program: &str, since: u64) -> String {
    let lines = log.lines().filter_map(line).filter(|(at, by, _)| *at >= since && *by == program);
    lines.map(|(_, _, said)| format!("{said}\n")).collect()
}

/// What `program` said since `since`, seconds since the epoch.
pub async fn said_since(program: &str, since: u64) -> String {
    said(&run("logread", &["-t"]).await.unwrap_or_default(), program, since)
}

/// The last line what `command` runs said, if it said any.
pub async fn last_said(command: &[String]) -> Option<String> {
    let program = command.first()?.rsplit('/').next()?;
    said_since(program, 0).await.lines().last().map(String::from)
}

/// `logread`, following every new line that holds `pattern`.
pub fn follow(pattern: &str) -> std::io::Result<Child> {
    Command::new("logread")
        .args(["-f", "-e", pattern])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "Wed Dec 23 22:29:43 2026 [1798064983.206] daemon.info radiusd: ready\n\
        Wed Dec 23 22:29:44 2026 [1798064984.001] daemon.err hostapd[2196]: Failed to set beacon parameters\n\
        Wed Dec 23 22:29:50 2026 [1798064990.500] daemon.info hostapd[2201]: phy0-ap0: AP-ENABLED\n";

    #[test]
    fn a_program_said_only_its_own_lines_since_it_was_started() {
        assert_eq!(said(LOG, "hostapd", 0), "Failed to set beacon parameters\nphy0-ap0: AP-ENABLED\n");
        assert_eq!(said(LOG, "hostapd", 1_798_064_990), "phy0-ap0: AP-ENABLED\n");
        assert_eq!(said(LOG, "unbound", 0), "");
    }
}
