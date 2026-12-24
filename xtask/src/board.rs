//! `cargo xtask board`: a Raspberry Pi 5 on the physical lab, running the debug Pi image, reached
//! from the dev host, or a PC there running the debug image (`docs/development/lab.md`, "A board on the physical lab").
//!
//! - `board deploy <host>` puts the core, the HAL and the web UI as they are in the checkout onto
//!   the running board, as `lab deploy` does for the lab's box ([`deploy::build`] builds and packs
//!   them for both, for the machine the board runs on, as its `uname -m` says), but over SSH
//!   straight from the dev host: as root, with the developer's key,
//!   which `cargo xtask image --debug` lets into the debug image. `<host>` is the board's LAN side
//!   as the dev host reaches it, such as `router.local` on the board's served port: the debug
//!   image's sshd listens on the LAN bridge only.
//! - `board console <host>` logs the board's console on the dev host until it is stopped: the
//!   kernel's messages, which the debug Pi image's netconsole broadcasts out of the board's
//!   Ethernet from the initrd on (`image/raspberry-pi/mkosi.profiles/debug/`), and the journal,
//!   followed over SSH, and followed again once the board is back after a restart. Both go into
//!   `target/board/console.log`, each line timestamped by the dev host and marked by where it came
//!   from. With a Raspberry Pi Debug Probe on the board's debug connector and in the dev host's
//!   USB, the board's serial console goes in too, from power on with the bootloader.
//!
//! A board flashed again has new SSH host keys, so SSH here keeps none, as the lab's client keeps
//! none.
//!
//! Exit codes: 0 when done, 1 when it couldn't be done (it says why), 2 when the command line is
//! wrong.

use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, UdpSocket},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    sync::mpsc::{self, Sender},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

use crate::lab::deploy::{self, APPLY, CHECK, ON_BOX, seconds};

const USAGE: &str = "usage: cargo xtask board deploy <host>    put the core, the HAL and the web UI as they are now onto the board
       cargo xtask board console <host>   log the board's serial console, kernel messages and journal to target/board/console.log, until stopped";

/// Where the debug Pi image's netconsole sends from: a link-local address, since it sends before
/// the board's port has an address (`90-wrenway-netconsole.rules`).
const NETCONSOLE_SOURCE: Ipv4Addr = Ipv4Addr::new(169, 254, 0, 1);

/// The UDP port it broadcasts to: netconsole's own.
const NETCONSOLE_PORT: u16 = 6666;

/// How long a line of the kernel's may grow, unended, before it is logged as it is.
const PENDING_MAX: usize = 16 * 1024;

/// How long `board console` waits before it tries the journal, or the Debug Probe, again.
const AGAIN: Duration = Duration::from_secs(5);

/// Where udev names the dev host's serial ports by what they are.
const SERIAL_BY_ID: &str = "/dev/serial/by-id";

/// How udev names a Raspberry Pi Debug Probe's serial port there: by its USB vendor and product,
/// its serial number and the interface, `usb-Raspberry_Pi_Debug_Probe__CMSIS-DAP__<serial>-if01`.
const PROBE: &str = "usb-Raspberry_Pi_Debug_Probe";

/// The board's serial console: its bootloader's and the kernel's `console=serial0,115200`.
const BAUD: &str = "115200";

pub fn run(args: &[String]) -> ExitCode {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
    let result = match args.as_slice() {
        ["deploy", host] if is_host(host) => deploy(&root, host),
        ["console", host] if is_host(host) => console(&root, host),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: board: {e}");
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    println!("xtask: board: {what}");
}

/// Whether `host` names a host and nothing else: a name, or an IPv4 or IPv6 address. Never an
/// option for SSH.
fn is_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
}

/// SSH's arguments, to `root@host`: batch mode, short time limits, and no host keys kept. With
/// the developer's private key when `identity` names it.
fn ssh_args(host: &str, identity: Option<&Path>) -> Vec<String> {
    let mut args: Vec<String> = [
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=5",
        "-o",
        "ServerAliveCountMax=3",
        "-o",
        "StrictHostKeyChecking=no",
        "-o",
        "UserKnownHostsFile=/dev/null",
        "-o",
        "LogLevel=ERROR",
    ]
    .map(String::from)
    .into();
    if let Some(key) = identity {
        args.extend(["-i".into(), key.display().to_string()]);
    }
    args.push(format!("root@{host}"));
    args
}

/// The developer's private key, when `WRENWAY_SSH_KEY` names its public half, as for `cargo xtask
/// image --debug`. Otherwise SSH takes its own, as the image took the first of `~/.ssh/id_*.pub`.
fn identity(public: Option<&str>) -> Option<PathBuf> {
    let public = public.filter(|p| !p.is_empty())?;
    Some(PathBuf::from(public.strip_suffix(".pub").unwrap_or(public)))
}

/// SSH to `root@host`, running `remote` there.
fn ssh(host: &str, remote: &str) -> Command {
    let key = std::env::var("WRENWAY_SSH_KEY").ok();
    let mut command = Command::new("ssh");
    command.args(ssh_args(host, identity(key.as_deref()).as_deref())).arg(remote);
    command
}

/// The board's web UI, where the core answers.
fn url(host: &str) -> String {
    if host.contains(':') { format!("https://[{host}]/") } else { format!("https://{host}/") }
}

fn deploy(root: &Path, host: &str) -> Result<(), String> {
    let began = Instant::now();
    say(&format!("checking that root@{host} takes SSH and runs a debug image"));
    // SSH's own limits (ConnectTimeout, ServerAlive…) bound this: it answers in a second or fails.
    let reached = ssh(host, &format!("test -x {ON_BOX} && uname -m"))
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run ssh: {e}"))?;
    ready(host, reached.status.code())?;
    let arm64 = arm64(host, &String::from_utf8_lossy(&reached.stdout))?;

    let tar = deploy::build(root, arm64)?;
    let built = began.elapsed();

    say(&format!("handing them to root@{host}, which restarts the HAL and the core on them"));
    let input = File::open(&tar).map_err(|e| format!("{}: {e}", tar.display()))?;
    let ran = deploy::limited("the deploy on the board", ssh(host, &format!("{ON_BOX} apply")).stdin(input), APPLY)?;
    applied(host, ran.code())?;
    let restarted = began.elapsed();

    answers(host)?;
    let answered = began.elapsed();
    say(&format!(
        "the core answers at {}, {} after `board deploy` began (building {}, restarting {}, the check {})",
        url(host),
        seconds(answered),
        seconds(built),
        seconds(restarted - built),
        seconds(answered - restarted),
    ));
    Ok(())
}

/// Whether the board is arm64, from its `uname -m`: the deploy builds for what it runs, a Pi
/// (`aarch64`) or a PC on the physical lab (`x86_64`), the first platform.
fn arm64(host: &str, machine: &str) -> Result<bool, String> {
    match machine.trim() {
        "aarch64" => Ok(true),
        "x86_64" => Ok(false),
        other => Err(format!("root@{host} runs on {other:?}, which no image is built for")),
    }
}

/// Whether the board can take a deploy, from how `test -x` on it ended over SSH.
fn ready(host: &str, code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        Some(255) => Err(format!(
            "can't SSH to root@{host}; the board takes SSH on its LAN side only, running the debug Pi image built with your key (`cargo xtask image --pi --debug`)"
        )),
        Some(1) => Err(format!(
            "root@{host} has no {ON_BOX}; write a new debug Pi image to its card (`cargo xtask image --pi --debug`)"
        )),
        _ => Err(format!("SSH to root@{host} failed")),
    }
}

/// Whether the board took the deploy, from how SSH ended.
fn applied(host: &str, code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        Some(255) => Err(format!("SSH to root@{host} broke off during the deploy")),
        Some(_) => Err("the deploy failed on the board (it says why above)".into()),
        None => Err("SSH was stopped by a signal".into()),
    }
}

/// Whether the core answers the dev host at the board's web UI, within [`CHECK`].
fn answers(host: &str) -> Result<(), String> {
    let since = Instant::now();
    while since.elapsed() < CHECK {
        let code = Command::new("curl")
            .args(["--silent", "--insecure", "--output", "/dev/null", "--write-out", "%{http_code}", "--max-time", "3"])
            .arg(url(host))
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("can't run curl: {e}"))?;
        if !code.stdout.is_empty() && code.stdout != b"000" {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(500));
    }
    Err(format!("the core runs on the board, but doesn't answer at {} within {}", url(host), seconds(CHECK)))
}

/// Where a line of the console's log came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    /// The board's serial console, through the Debug Probe.
    Serial,
    /// The board's kernel, by netconsole.
    Kernel,
    /// The board's journal, over SSH.
    Journal,
    /// `board console` itself: what it heard and lost.
    Xtask,
}

impl Source {
    fn label(self) -> &'static str {
        match self {
            Source::Serial => "serial",
            Source::Kernel => "kernel",
            Source::Journal => "journal",
            Source::Xtask => "xtask",
        }
    }
}

fn console(root: &Path, host: &str) -> Result<(), String> {
    let dir = root.join("target/board");
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join("console.log");
    let mut log =
        OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, NETCONSOLE_PORT))
        .map_err(|e| format!("can't listen on UDP port {NETCONSOLE_PORT} for the board's kernel: {e}"))?;
    say(&format!("logging the board's console to {}; Ctrl-C stops", path.display()));

    let (lines, logged) = mpsc::channel();
    let kernel = lines.clone();
    thread::spawn(move || hear_kernel(&socket, &kernel));
    let serial = lines.clone();
    thread::spawn(move || follow_serial(Path::new(SERIAL_BY_ID), &serial));
    let journal_host = host.to_string();
    thread::spawn(move || follow_journal(&journal_host, &lines));
    for (source, text) in logged {
        let line = log_line(SystemTime::now(), source, &text);
        println!("{line}");
        writeln!(log, "{line}").map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// One line of the console's log: the dev host's time, where it came from, and what it says.
fn log_line(time: SystemTime, source: Source, text: &str) -> String {
    format!("{} {:<7} {text}", utc(time), source.label())
}

/// A time as UTC, to the millisecond: `2026-12-20T10:11:12.345Z`.
fn utc(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (secs, millis) = (since.as_secs(), since.subsec_millis());
    // Days to the civil date (Howard Hinnant's `civil_from_days`).
    let z = (secs / 86_400) as i64 + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let rest = secs % 86_400;
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

/// Hears the board's netconsole: each line of the kernel's, from the address it sends from.
fn hear_kernel(socket: &UdpSocket, out: &Sender<(Source, String)>) {
    let mut lines = Lines::default();
    let mut buffer = [0u8; 2048];
    loop {
        let (size, from) = match socket.recv_from(&mut buffer) {
            Ok(heard) => heard,
            Err(e) => {
                let _ = out.send((Source::Xtask, format!("stopped hearing the kernel: {e}")));
                return;
            }
        };
        if from.ip() != IpAddr::V4(NETCONSOLE_SOURCE) {
            continue;
        }
        for line in lines.push(&buffer[..size]) {
            if out.send((Source::Kernel, line)).is_err() {
                return;
            }
        }
    }
}

/// The kernel's lines as netconsole sends them: a datagram holds a line, or part of one, or more.
#[derive(Default)]
struct Lines {
    /// What came after the last line's end.
    pending: String,
}

impl Lines {
    /// The lines `datagram` ends, without their ends, empty ones left out.
    fn push(&mut self, datagram: &[u8]) -> Vec<String> {
        self.pending.push_str(&String::from_utf8_lossy(datagram));
        let mut ended = Vec::new();
        while let Some(end) = self.pending.find('\n') {
            let line: String = self.pending.drain(..=end).collect();
            let line = line.trim_end_matches(['\n', '\r']);
            if !line.is_empty() {
                ended.push(line.to_string());
            }
        }
        if self.pending.len() > PENDING_MAX {
            ended.push(std::mem::take(&mut self.pending));
        }
        ended
    }
}

/// The Debug Probe's serial port among the dev host's (`by_id`, udev's names for them), the first
/// by name if there are several. None when no probe is plugged in.
fn probe(by_id: &Path) -> Option<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(by_id)
        .ok()?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with(PROBE)))
        .map(|entry| entry.path())
        .collect();
    found.sort();
    found.into_iter().next()
}

/// Follows the board's serial console through the Debug Probe, until `board console` is stopped:
/// at 115200 baud, 8N1, as the board's bootloader and kernel send it. When the probe is unplugged,
/// or not plugged in yet, it looks for it again every [`AGAIN`].
fn follow_serial(by_id: &Path, out: &Sender<(Source, String)>) {
    // Whether the last look found it: Some(false) once it is said that it didn't.
    let mut following: Option<bool> = None;
    loop {
        let note = match probe(by_id) {
            None => (following != Some(false))
                .then(|| "no Debug Probe is plugged in; the serial console comes when one is".to_string()),
            Some(port) => match read_serial(&port, out) {
                Ok(()) => return,
                Err((opened, why)) => {
                    if opened {
                        following = Some(true);
                    }
                    (following != Some(false)).then_some(why)
                }
            },
        };
        following = Some(false);
        if let Some(note) = note
            && out.send((Source::Xtask, note)).is_err()
        {
            return;
        }
        thread::sleep(AGAIN);
    }
}

/// Reads the serial console from `port` until it is gone: Ok when `board console` is stopped;
/// otherwise whether it was read at all, and why it stopped.
fn read_serial(port: &Path, out: &Sender<(Source, String)>) -> Result<(), (bool, String)> {
    // stty opens the port without waiting for a carrier, and `clocal` lets the open below not wait
    // either.
    let set = Command::new("stty")
        .arg("-F")
        .arg(port)
        .args([BAUD, "cs8", "-cstopb", "-parenb", "-crtscts", "clocal", "raw", "-echo"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| (false, format!("can't run stty: {e}")))?;
    if !set.status.success() {
        let why = String::from_utf8_lossy(&set.stderr).trim().to_string();
        return Err((
            false,
            format!(
                "can't use the Debug Probe at {} ({why}); docs/development/lab.md, \"A board on the physical lab\", says how to let yourself",
                port.display()
            ),
        ));
    }
    let mut serial =
        File::open(port).map_err(|e| (false, format!("can't open the Debug Probe at {}: {e}", port.display())))?;
    if out.send((Source::Xtask, format!("following the serial console through {}", port.display()))).is_err() {
        return Ok(());
    }
    let mut lines = Lines::default();
    let mut buffer = [0u8; 4096];
    loop {
        let size = match serial.read(&mut buffer) {
            Ok(0) => return Err((true, "lost the Debug Probe; looking for it again".into())),
            Ok(size) => size,
            Err(e) => return Err((true, format!("lost the Debug Probe ({e}); looking for it again"))),
        };
        for line in lines.push(&buffer[..size]) {
            let line = plain(&line);
            if !line.trim().is_empty() && out.send((Source::Serial, line)).is_err() {
                return Ok(());
            }
        }
    }
}

/// A line of the serial console as text: without the terminal's escape sequences (systemd's
/// colours, the getty's clearing of the screen) or other control characters but tabs. A carriage
/// return within it starts it again, as a terminal shows it.
fn plain(line: &str) -> String {
    let line = line.rsplit('\r').find(|part| !part.is_empty()).unwrap_or("");
    let mut text = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => {
                // CSI: `ESC [`, parameters, then a final byte from `@` to `~`. Any other escape is
                // two characters.
                if chars.next_if_eq(&'[').is_some() {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            }
            '\t' => text.push(c),
            c if c.is_control() => {}
            c => text.push(c),
        }
    }
    text
}

/// Follows the board's journal over SSH, until `board console` is stopped: from the start of the
/// boot, then, when SSH ends, again from where it left off, or from the start of the next boot.
fn follow_journal(host: &str, out: &Sender<(Source, String)>) {
    let mut last: Option<Place> = None;
    // Whether the last try followed it: Some(false) once it is said that it couldn't.
    let mut following: Option<bool> = None;
    loop {
        let child = ssh(host, &journal_command(last.as_ref()))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(e) => {
                let _ = out.send((Source::Xtask, format!("can't run ssh: {e}")));
                return;
            }
        };
        let mut stderr = child.stderr.take().expect("piped");
        let said = thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        });
        let mut heard = false;
        for line in BufReader::new(child.stdout.take().expect("piped")).lines() {
            let Ok(line) = line else { break };
            let Some(entry) = Entry::parse(&line) else { continue };
            if !heard && following != Some(true) {
                let _ = out.send((Source::Xtask, format!("following the journal of root@{host}")));
            }
            heard = true;
            following = Some(true);
            last = Some(entry.place);
            for text in entry.lines {
                if out.send((Source::Journal, text)).is_err() {
                    let _ = child.kill();
                    return;
                }
            }
        }
        let _ = child.wait();
        let said = said.join().unwrap_or_default();
        let why = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("SSH ended").to_string();
        let note = if heard || following == Some(true) {
            Some(format!("lost the journal of root@{host} ({why}); trying again every {}", seconds(AGAIN)))
        } else if following.is_none() {
            Some(format!("can't follow the journal of root@{host} ({why}); trying again every {}", seconds(AGAIN)))
        } else {
            None
        };
        if let Some(note) = note {
            following = Some(false);
            if out.send((Source::Xtask, note)).is_err() {
                return;
            }
        }
        thread::sleep(AGAIN);
    }
}

/// Where the journal was left off: the boot (journald's `_BOOT_ID`), and the last entry's cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    boot: String,
    cursor: String,
}

/// What the board runs to follow its journal, as JSON, one entry a line: the whole of this boot
/// the first time; after that, from where it was left off if the board hasn't restarted since,
/// and the whole of the new boot if it has.
fn journal_command(last: Option<&Place>) -> String {
    let follow = "journalctl --namespace='*' --follow --output=json";
    match last {
        None => format!("exec {follow} --boot --lines=all"),
        Some(place) => format!(
            "if [ \"$(tr -d - < /proc/sys/kernel/random/boot_id)\" = {} ]; then exec {follow} --after-cursor='{}'; else exec {follow} --boot --lines=all; fi",
            place.boot, place.cursor
        ),
    }
}

/// One entry of the journal, as lines of the console's log.
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    place: Place,
    /// Each line of its message, after the time since boot (as the kernel's lines have it) and
    /// what logged it: `[   12.345678] systemd[1]: Started …`.
    lines: Vec<String>,
}

impl Entry {
    /// An entry as `journalctl --output=json` gives it. None for anything else, or a cursor or
    /// boot that couldn't go back to the board in a command line.
    fn parse(json: &str) -> Option<Entry> {
        let entry: Value = serde_json::from_str(json).ok()?;
        let cursor = entry["__CURSOR"].as_str()?;
        let boot = entry["_BOOT_ID"].as_str()?;
        if cursor.is_empty()
            || !cursor.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '=' | ';'))
            || boot.is_empty()
            || !boot.chars().all(|c| c.is_ascii_hexdigit())
        {
            return None;
        }
        let micros: u64 = entry["__MONOTONIC_TIMESTAMP"].as_str()?.parse().ok()?;
        let who = entry["SYSLOG_IDENTIFIER"].as_str().or(entry["_COMM"].as_str()).unwrap_or("?");
        let pid = entry["_PID"].as_str().map(|pid| format!("[{pid}]")).unwrap_or_default();
        let message = match &entry["MESSAGE"] {
            Value::String(text) => text.clone(),
            // A message that isn't UTF-8 comes as its bytes.
            Value::Array(bytes) => {
                let bytes: Vec<u8> =
                    bytes.iter().filter_map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok())).collect();
                String::from_utf8_lossy(&bytes).into_owned()
            }
            _ => String::new(),
        };
        let stamp = format!("[{:>5}.{:06}]", micros / 1_000_000, micros % 1_000_000);
        let mut lines: Vec<String> = message.lines().map(|line| format!("{stamp} {who}{pid}: {line}")).collect();
        if lines.is_empty() {
            lines.push(format!("{stamp} {who}{pid}:"));
        }
        Some(Entry { place: Place { boot: boot.into(), cursor: cursor.into() }, lines })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The debug Pi image's netconsole rule.
    const RULE: &str = include_str!(
        "../../image/raspberry-pi/mkosi.profiles/debug/mkosi.extra/usr/lib/udev/rules.d/90-wrenway-netconsole.rules"
    );

    /// A netconsole target, `[src-port]@[src-ip]/[dev],[tgt-port]@<tgt-ip>/[tgt-mac]`: the source
    /// address, the device, the target port and the target address.
    fn netconsole_target(param: &str) -> Option<(Ipv4Addr, &str, u16, Ipv4Addr, &str)> {
        let (source, target) = param.split_once(',')?;
        let (_, source) = source.split_once('@')?;
        let (source_ip, dev) = source.split_once('/')?;
        let (port, target) = target.split_once('@')?;
        let (target_ip, mac) = target.split_once('/')?;
        Some((source_ip.parse().ok()?, dev, port.parse().ok()?, target_ip.parse().ok()?, mac))
    }

    #[test]
    fn the_debug_pi_images_netconsole_sends_what_board_console_hears() {
        let rule: Vec<&str> = RULE.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).collect();
        assert_eq!(rule.len(), 1, "{RULE}");
        let param = rule[0]
            .split_whitespace()
            .find_map(|word| word.strip_prefix("netconsole="))
            .and_then(|param| param.strip_suffix('"'))
            .expect("the rule gives netconsole its target");

        let (source, dev, port, target, mac) = netconsole_target(param).expect(param);

        assert_eq!(source, NETCONSOLE_SOURCE);
        assert!(source.is_link_local());
        assert_eq!(dev, "$attr{address}", "named by its hardware address, which a rename doesn't change");
        assert_eq!(port, NETCONSOLE_PORT);
        assert_eq!(target, Ipv4Addr::BROADCAST);
        assert_eq!(mac, "", "the broadcast hardware address");
        assert!(rule[0].starts_with("ACTION==\"add\", SUBSYSTEM==\"net\", KERNEL==\"eth0\", "), "{}", rule[0]);
    }

    #[test]
    fn the_rule_and_netconsole_go_into_the_debug_pi_images_initrd_only() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let finalize = fs::read_to_string(root.join("image/raspberry-pi/mkosi.initrd.finalize")).unwrap();
        assert!(finalize.contains("netconsole=usr/lib/udev/rules.d/90-wrenway-netconsole.rules\n"));
        let debug = fs::read_to_string(root.join("image/raspberry-pi/mkosi.profiles/debug/mkosi.conf")).unwrap();
        assert!(debug.contains("\nKernelInitrdModules=netconsole\n"), "{debug}");
        let shipped = fs::read_to_string(root.join("image/raspberry-pi/mkosi.conf")).unwrap();
        assert!(!shipped.contains("netconsole"));
    }

    #[test]
    fn a_host_is_a_name_or_an_address_never_an_option() {
        for host in ["router.local", "192.0.2.1", "fe80::1", "board-1"] {
            assert!(is_host(host), "{host}");
        }
        for host in ["", "-oProxyCommand=x", "root@router.local", "a b", "router.local;true"] {
            assert!(!is_host(host), "{host}");
        }
    }

    #[test]
    fn ssh_goes_to_root_in_batch_mode_and_keeps_no_host_keys() {
        let args = ssh_args("router.local", None);

        assert_eq!(args.last().unwrap(), "root@router.local");
        for option in ["BatchMode=yes", "StrictHostKeyChecking=no", "UserKnownHostsFile=/dev/null", "ConnectTimeout=10"]
        {
            assert!(args.windows(2).any(|w| w == ["-o", option]), "{option}: {args:?}");
        }
        assert!(!args.contains(&"-i".to_string()));
        let with_key = ssh_args("router.local", Some(Path::new("/home/dev/.ssh/lab_ed25519")));
        assert!(with_key.windows(2).any(|w| w == ["-i", "/home/dev/.ssh/lab_ed25519"]), "{with_key:?}");
        assert_eq!(with_key.last().unwrap(), "root@router.local");
    }

    #[test]
    fn the_developers_key_is_the_private_half_of_the_one_the_image_took() {
        assert_eq!(identity(Some("/k/id_ed25519.pub")), Some(PathBuf::from("/k/id_ed25519")));
        assert_eq!(identity(Some("/k/id_ed25519")), Some(PathBuf::from("/k/id_ed25519")));
        assert_eq!(identity(Some("")), None);
        assert_eq!(identity(None), None);
    }

    #[test]
    fn the_web_ui_is_at_the_host() {
        assert_eq!(url("router.local"), "https://router.local/");
        assert_eq!(url("fd00::1"), "https://[fd00::1]/");
    }

    #[test]
    fn what_ssh_says_tells_whether_the_board_takes_a_deploy() {
        assert_eq!(ready("router.local", Some(0)), Ok(()));
        assert!(ready("router.local", Some(255)).unwrap_err().contains("cargo xtask image --pi --debug"));
        assert!(ready("router.local", Some(1)).unwrap_err().contains(ON_BOX));
        assert_eq!(applied("router.local", Some(0)), Ok(()));
        assert!(applied("router.local", Some(1)).is_err());
        assert!(applied("router.local", Some(255)).is_err());
        assert!(applied("router.local", None).is_err());
    }

    #[test]
    fn the_kernels_lines_are_whole_lines_however_they_come() {
        let mut lines = Lines::default();

        assert_eq!(lines.push(b"[    1.000000] Booting Linux\n"), ["[    1.000000] Booting Linux"]);
        assert_eq!(lines.push(b"[    1.100000] mac"), Vec::<String>::new());
        assert_eq!(
            lines.push(b"b: link up\r\n[    1.2] a\n\n[    1.3] b\n"),
            ["[    1.100000] macb: link up", "[    1.2] a", "[    1.3] b"]
        );
        assert_eq!(lines.push(&vec![b'x'; PENDING_MAX + 1]).len(), 1, "an unended line doesn't grow forever");
        assert!(lines.pending.is_empty());
    }

    #[test]
    fn the_probe_is_found_by_its_name_among_the_serial_ports() {
        let by_id = std::env::temp_dir().join(format!("wrenway-board-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&by_id);
        assert_eq!(probe(&by_id), None, "no serial ports at all");
        fs::create_dir_all(&by_id).unwrap();
        File::create(by_id.join("usb-FTDI_FT232R_USB_UART_A1B2C3-if00-port0")).unwrap();
        assert_eq!(probe(&by_id), None);

        for serial in ["E6633861A3978538", "A0633861A3978538"] {
            File::create(by_id.join(format!("usb-Raspberry_Pi_Debug_Probe__CMSIS-DAP__{serial}-if01"))).unwrap();
        }

        assert_eq!(
            probe(&by_id),
            Some(by_id.join("usb-Raspberry_Pi_Debug_Probe__CMSIS-DAP__A0633861A3978538-if01")),
            "the first by name, so the same one each time"
        );
        fs::remove_dir_all(&by_id).unwrap();
    }

    #[test]
    fn the_serial_console_is_logged_as_plain_text() {
        assert_eq!(
            plain("[\u{1b}[0;32m  OK  \u{1b}[0m] Started \u{1b}[0;1;39mwrenway-core.service\u{1b}[0m."),
            "[  OK  ] Started wrenway-core.service."
        );
        assert_eq!(
            plain("\u{1b}[H\u{1b}[2J\u{1b}cwrenway login: root (automatic login)"),
            "wrenway login: root (automatic login)"
        );
        assert_eq!(plain("Trying partition: 0\rTrying partition: 1"), "Trying partition: 1");
        assert_eq!(
            plain("\u{0}\u{7}RPi: BOOTLOADER release\tVERSION:b3a9e6c4"),
            "RPi: BOOTLOADER release\tVERSION:b3a9e6c4"
        );
        assert_eq!(plain("\u{1b}[?25l"), "");
    }

    #[test]
    fn a_log_line_has_the_time_and_where_it_came_from() {
        let time = UNIX_EPOCH + Duration::from_millis(1_709_210_096_789);

        assert_eq!(
            log_line(time, Source::Kernel, "[    1.000000] x"),
            "2024-02-29T12:34:56.789Z kernel  [    1.000000] x"
        );
        assert_eq!(log_line(time, Source::Serial, "w"), "2024-02-29T12:34:56.789Z serial  w");
        assert_eq!(log_line(time, Source::Journal, "y"), "2024-02-29T12:34:56.789Z journal y");
        assert_eq!(log_line(time, Source::Xtask, "z"), "2024-02-29T12:34:56.789Z xtask   z");
    }

    #[test]
    fn times_are_utc_dates() {
        assert_eq!(utc(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(951_868_800)), "2000-03-01T00:00:00.000Z");
        assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(4_102_444_799)), "2099-12-31T23:59:59.000Z");
    }

    #[test]
    fn the_journal_is_followed_from_the_boot_then_from_where_it_was_left() {
        assert_eq!(journal_command(None), "exec journalctl --namespace='*' --follow --output=json --boot --lines=all");

        let place = Place { boot: "0123abcd".into(), cursor: "s=ab;i=1f;b=0123abcd;m=9;t=5;x=c".into() };
        assert_eq!(
            journal_command(Some(&place)),
            "if [ \"$(tr -d - < /proc/sys/kernel/random/boot_id)\" = 0123abcd ]; then exec journalctl --namespace='*' --follow --output=json --after-cursor='s=ab;i=1f;b=0123abcd;m=9;t=5;x=c'; else exec journalctl --namespace='*' --follow --output=json --boot --lines=all; fi"
        );
    }

    #[test]
    fn a_journal_entry_is_a_line_for_each_line_of_its_message() {
        let json = r#"{"__CURSOR":"s=ab;i=1f;b=0123abcd;m=9;t=5;x=c","_BOOT_ID":"0123abcd","__MONOTONIC_TIMESTAMP":"12345678","SYSLOG_IDENTIFIER":"systemd","_PID":"1","MESSAGE":"Started a.\nand b."}"#;

        let entry = Entry::parse(json).unwrap();

        assert_eq!(entry.place, Place { boot: "0123abcd".into(), cursor: "s=ab;i=1f;b=0123abcd;m=9;t=5;x=c".into() });
        assert_eq!(entry.lines, ["[   12.345678] systemd[1]: Started a.", "[   12.345678] systemd[1]: and b."]);
    }

    #[test]
    fn a_kernel_entry_and_one_in_bytes_read_as_text() {
        let kernel = r#"{"__CURSOR":"s=1","_BOOT_ID":"ab","__MONOTONIC_TIMESTAMP":"1500","SYSLOG_IDENTIFIER":"kernel","MESSAGE":"macb up"}"#;
        assert_eq!(Entry::parse(kernel).unwrap().lines, ["[    0.001500] kernel: macb up"]);

        let bytes =
            r#"{"__CURSOR":"s=1","_BOOT_ID":"ab","__MONOTONIC_TIMESTAMP":"0","_COMM":"x","MESSAGE":[104,105,255]}"#;
        assert_eq!(Entry::parse(bytes).unwrap().lines, ["[    0.000000] x: hi\u{fffd}"]);
    }

    #[test]
    fn what_isnt_an_entry_or_could_break_the_command_line_is_left_out() {
        assert_eq!(Entry::parse("Failed to open journal"), None);
        assert_eq!(Entry::parse(r#"{"_BOOT_ID":"ab","__MONOTONIC_TIMESTAMP":"0","MESSAGE":"x"}"#), None);
        let quote = r#"{"__CURSOR":"s=1';reboot;'","_BOOT_ID":"ab","__MONOTONIC_TIMESTAMP":"0","MESSAGE":"x"}"#;
        assert_eq!(Entry::parse(quote), None);
        let boot = r#"{"__CURSOR":"s=1","_BOOT_ID":"$(reboot)","__MONOTONIC_TIMESTAMP":"0","MESSAGE":"x"}"#;
        assert_eq!(Entry::parse(boot), None);
    }

    #[test]
    fn a_deploy_builds_for_the_machine_the_board_runs_on() {
        assert_eq!(arm64("router.local", "aarch64\n"), Ok(true));
        assert_eq!(arm64("router.local", "x86_64\n"), Ok(false));
        assert!(arm64("router.local", "riscv64\n").unwrap_err().contains("riscv64"));
    }
}
