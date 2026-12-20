//! The Pi smoke suite (`cargo xtask test pi`, which runs `cargo xtask pi-smoke`): the Raspberry Pi
//! image, end to end, under emulation. It builds the debug Pi image from the checkout as it is, and
//! boots it as a new box, as `lab up --pi` does (`lab/pi.rs`: the same card, boot files and QEMU
//! command line), with the ISP on port 1 and a client on port 2. From the client it claims the box,
//! saves the admin password, walks the wizard and activates, as a phone's browser does through the
//! REST API; then it checks that the client gets a lease and reaches the internet, restarts the box,
//! and checks that the setup is still there, the client gets its lease again and reaches the internet.
//!
//! **It is no hands-on lab.** It has a namespace of its own, as `lab up` makes one (pasta, `lab
//! namespace`: the bridges, the ISP, the box), with its sockets in `$XDG_RUNTIME_DIR/wrenway-pi-smoke/`
//! and its card and boot files in `target/pi-smoke/`, so it runs while the lab is up and touches
//! nothing of it. Its client is no desktop: a network namespace of its own, inside the suite's, with
//! a veth cable into port 2's bridge, BusyBox's `udhcpc` for its lease and `curl` for the API, run
//! there with `nsenter`. Every run is a new box: the card is written with the image again.
//!
//! Each wait has a limit, and a run that hits one fails saying what didn't happen, with the end of
//! the box's serial console. The first boot's (`BOOT`, about two minutes as measured, the card laid
//! out and the box restarted) can be set with `WRENWAY_PI_BOOT_LIMIT`, in seconds. Its logs (the
//! box's serial console, its QEMU's and the namespace's) are copied to `test-results/pi/`.
//!
//! It runs alone: it holds the heavy test runs' lock (`heavy_lock` in `main.rs`) for its boot, so
//! it never runs while a heavy suite runs in any checkout, nor beside itself.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{Lab, cables, gone, pi, qmp, signal, start, tail};
use crate::image::{self, Platform};

/// The image it boots: the debug one, whose console is a root shell, for looking into a failure.
const PROFILE: &str = super::DEBUG;

/// How long the first boot may take, from QEMU's start to the client's lease and the core answering
/// on it: about two minutes as measured, the card laid out and the box restarted in between; five
/// times that leaves room for a busy computer. `WRENWAY_PI_BOOT_LIMIT` sets another, in seconds.
const BOOT: Duration = Duration::from_secs(600);

/// How long the core may take to know the client as a device, once it answers it: it hears the
/// lease from the HAL.
const CLAIM: Duration = Duration::from_secs(120);

/// How long the client may take after Activate to get its lease and reach the internet.
const SETTLE: Duration = Duration::from_secs(180);

/// How long the box may take to go down once asked to restart, and to come back after.
const GOING_DOWN: Duration = Duration::from_secs(120);
const RESTART: Duration = Duration::from_secs(480);

/// The client: its hardware address, its NIC in its own namespace, and the far end of its cable,
/// on port 2's bridge.
const CLIENT_MAC: &str = "52:54:00:00:06:01";
const CLIENT_NIC: &str = "client0";
const CLIENT_CABLE: &str = "smoke-client";

/// The internet, as the client reaches it through the box: the ISP's speed test, beyond the box's
/// WAN port and its NAT, `BYTES` long.
const BYTES: u32 = 100_000;

pub fn run() -> ExitCode {
    let started = Instant::now();
    match smoke() {
        Ok(()) => {
            say(&format!("passed, in {} s", started.elapsed().as_secs()));
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xtask: pi: FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    println!("xtask: pi: {what}");
}

fn smoke() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from);
    let lab = Lab { state: root.join("target/pi-smoke"), run: runtime.join("wrenway-pi-smoke"), root };
    let boot = boot_limit(std::env::var("WRENWAY_PI_BOOT_LIMIT").ok().as_deref())?;
    super::installed(&[
        ("pasta", "passt"),
        ("dnsmasq", "dnsmasq-base"),
        ("ip", "iproute2"),
        ("nft", "nftables"),
        ("qemu-system-aarch64", "qemu-system-arm"),
        ("podman", "podman"),
        ("nsenter", "util-linux"),
        ("unshare", "util-linux"),
        ("busybox", "busybox"),
        ("curl", "curl"),
    ])?;

    say("building the debug Pi image from this checkout");
    let image = image::build(Platform::Pi, true)?;
    let _lock = crate::heavy_lock(true, "the Pi smoke suite")?;

    clear(&lab)?;
    pi::wipe(&lab, PROFILE);
    let card = pi::prepare(&lab, PROFILE, &image)?;
    let mut running = Running { lab: &lab, results: lab.root.join("test-results/pi"), client: None };
    start(&lab, &format!("{}{PROFILE}", super::PI), vec![("box", pi::qemu_argv(&lab, &card))], || {
        say(&format!(
            "booting the Pi box under emulation as a new box; its serial console: {}",
            lab.state.join("box-serial.log").display()
        ))
    })?;
    let booted = Instant::now();
    let client = running.client.insert(Client::plug(&lab)?);

    // First boot: the box lays its card out and restarts, then hands the client a lease, and its
    // core answers there.
    let router = until(&lab, boot, "the box didn't come up", || {
        let router = client.lease()?;
        match client.api(&router, "GET", "setup", None)? {
            (200, setup) if setup["status"]["password_saved"] == false => Ok(router),
            (200, _) => Err(format!("the box at {router} isn't new: its admin password is saved")),
            (code, _) => Err(format!("the client has a lease from {router}, but the core answered {code}")),
        }
    })?;
    say(&format!(
        "the box is up: the client got a lease from {router} and the wizard answered, {} s after QEMU started",
        booted.elapsed().as_secs()
    ));

    // Claim, the wizard and Activate, as a phone's browser does. The client takes setup, and drives
    // it once the core has heard its lease and knows it as a device: until then the core can't tell
    // who drives setup, and a client that activated then would be a newcomer after Activate, in
    // Untrusted, with no way to the management. A person is never that quick; the suite waits.
    let claiming = Instant::now();
    let setup = until(&lab, CLAIM, "the box didn't take the client for the device driving setup", || {
        expect(client.api(&router, "POST", "setup/takeover", None)?, 200, "taking setup")?;
        match client.api(&router, "GET", "setup", None)? {
            (200, setup) if setup["status"]["driven_by_this_device"] == true => Ok(setup),
            (200, setup) => Err(format!("the core knows no device driving setup ({})", setup["status"])),
            (code, body) => Err(format!("reading setup answered {code}: {body}")),
        }
    })?;
    if claiming.elapsed() > Duration::from_secs(2) {
        say(&format!("the core knew the client as a device {} s after it answered", claiming.elapsed().as_secs()));
    }
    let password = super::wifi::password()?;
    let steps: Vec<String> = setup["status"]["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(String::from))
        .collect();
    let at = steps.iter().position(|s| setup["spec"]["step"] == s.as_str()).unwrap_or(0);
    for step in &steps[at + 1..] {
        let moved = client.api(&router, "PATCH", "setup", Some(json!({ "spec": { "step": step } })))?;
        expect(moved, 200, &format!("moving the wizard to {step}"))?;
        if step == "password" {
            let saved = json!({ "spec": { "password": password, "time_zone": "UTC" } });
            expect(client.api(&router, "POST", "accounts", Some(saved))?, 201, "saving the admin password")?;
        }
    }
    say(&format!("claimed; the admin password saved; the wizard went through {}", steps.join(", ")));
    expect(client.api(&router, "POST", "setup/activate", None)?, 201, "Activate")?;
    let activated = Instant::now();
    say("activated");

    // The client may be moved to its group's own subnet: it asks for its lease again, as a computer
    // does when the box bounces its port, and the core answers at the router's address there.
    let (router, system) = until(&lab, SETTLE, "the client didn't settle after Activate", || {
        let router = client.lease()?;
        client.internet()?;
        match client.signed_in(&router, &password, "system")? {
            (200, system) => Ok((router, system)),
            (code, body) => Err(format!("reading the system at {router} answered {code}: {body}")),
        }
    })?;
    say(&format!(
        "the client has a lease from {router}, reaches the internet and signs in there, {} s after Activate",
        activated.elapsed().as_secs()
    ));
    if system["status"]["live"] != false {
        return Err(format!("the box runs live, so nothing is kept: its card took no /var ({system})"));
    }

    // A restart keeps the setup.
    expect(client.api(&router, "POST", "system/restart", None)?, 202, "restarting the box")?;
    until(&lab, GOING_DOWN, "the box didn't go down when asked to restart", || {
        match client.api(&router, "GET", "setup", None)?.0 {
            0 => Ok(()),
            code => Err(format!("its core still answers ({code})")),
        }
    })?;
    let restarted = Instant::now();
    say("the box restarts");
    let router = until(&lab, RESTART, "the box didn't come back after its restart", || {
        let router = client.lease()?;
        match client.signed_in(&router, &password, "setup")? {
            (200, setup) if setup["status"]["activated"] == true => {}
            (200, setup) => return Err(format!("the box came back at its first boot: {setup}")),
            (code, _) => return Err(format!("the client has a lease from {router}, but the core answered {code}")),
        }
        client.internet()?;
        Ok(router)
    })?;
    say(&format!(
        "the box came back {} s after it went down, activated, with the admin password; the client has a lease from {router} and reaches the internet",
        restarted.elapsed().as_secs()
    ));
    Ok(())
}

/// The first boot's limit: `WRENWAY_PI_BOOT_LIMIT` seconds, or [`BOOT`].
fn boot_limit(set: Option<&str>) -> Result<Duration, String> {
    match set {
        None | Some("") => Ok(BOOT),
        Some(seconds) => seconds
            .parse()
            .map(Duration::from_secs)
            .map_err(|_| format!("WRENWAY_PI_BOOT_LIMIT is {seconds:?}, not a number of seconds")),
    }
}

/// Fails unless the API answered `code`, saying what was asked.
fn expect((got, body): (u16, Value), code: u16, what: &str) -> Result<(), String> {
    match got {
        _ if got == code => Ok(()),
        0 => Err(format!("{what}: the box didn't answer: {}", body.as_str().unwrap_or_default())),
        _ => Err(format!("{what} answered {got}, not {code}: {body}")),
    }
}

/// Tries `attempt` until it gives something, or `limit` has passed since the first try: then it
/// fails, saying `what` and why the last try didn't, with the end of the box's serial console.
fn until<T>(
    lab: &Lab,
    limit: Duration,
    what: &str,
    mut attempt: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let started = Instant::now();
    loop {
        if lab.running().is_none() {
            return Err(format!("{what}: the suite's namespace ended\n{}", tail(&lab.state.join("lab.log"), 15)));
        }
        match attempt() {
            Ok(done) => return Ok(done),
            Err(why) if started.elapsed() >= limit => {
                return Err(format!(
                    "{what} within {} s: {why}\n  the box's serial console ends ({}):\n{}",
                    limit.as_secs(),
                    lab.state.join("box-serial.log").display(),
                    plain(&tail(&lab.state.join("box-serial.log"), 20))
                ));
            }
            Err(_) => thread::sleep(Duration::from_secs(2)),
        }
    }
}

/// Text from a console without its terminal's control sequences (colours, modes): `ESC [`, its
/// parameters, up to its final letter.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        } else if c != '\r' {
            out.push(c);
        }
    }
    out
}

/// What a run that was killed left: its namespace, which goes with everything in it, and its
/// sockets.
fn clear(lab: &Lab) -> Result<(), String> {
    if let Some(pasta) = lab.running() {
        say("stopping what an earlier run left running");
        stop(lab, pasta);
    }
    let _ = fs::remove_dir_all(&lab.run);
    for dir in [&lab.state, &lab.run] {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    Ok(())
}

/// Stops the namespace: QEMU's quit, then pasta's child, the first process of its PID namespace,
/// which takes everything in there with it, then pasta.
fn stop(lab: &Lab, pasta: u32) {
    let _ = qmp::execute(&lab.socket("box.qmp"), "quit");
    if !gone(pasta, Duration::from_secs(10)) {
        if let Some(inside) = lab.inside() {
            signal(inside, rustix::process::Signal::KILL);
        }
        signal(pasta, rustix::process::Signal::KILL);
        gone(pasta, Duration::from_secs(5));
    }
}

/// The running suite: when it ends, however, the client and the namespace stop, and the logs are
/// copied to the test results.
struct Running<'a> {
    lab: &'a Lab,
    results: PathBuf,
    client: Option<Client>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.client.take();
        if let Some(pasta) = self.lab.running() {
            stop(self.lab, pasta);
        }
        let _ = fs::remove_dir_all(&self.lab.run);
        let _ = fs::remove_dir_all(&self.results);
        if fs::create_dir_all(&self.results).is_ok() {
            for log in ["box-serial.log", "box-qemu.log", "lab.log"] {
                let _ = fs::copy(self.lab.state.join(log), self.results.join(log));
            }
        }
        say(&format!("logs in {}", self.results.display()));
    }
}

/// The client: a network namespace of its own, held by a process that sleeps there, inside the
/// suite's user namespace, with its NIC cabled into port 2's bridge.
struct Client {
    holder: Child,
    script: PathBuf,
    jar: PathBuf,
}

impl Client {
    fn plug(lab: &Lab) -> Result<Client, String> {
        let inside = lab.inside().ok_or("the suite's namespace isn't running")?;
        let netns = |pid: u32| fs::read_link(format!("/proc/{pid}/ns/net")).ok();
        let holder = Command::new("nsenter")
            .arg(format!("--target={inside}"))
            .args(["--user", "--net", "--preserve-credentials", "--", "unshare", "--net", "--", "sleep", "infinity"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("can't run nsenter: {e}"))?;
        let script = lab.state.join("client-dhcp.sh");
        let mut client = Client { holder, script, jar: lab.state.join("client-cookies") };
        let pid = client.holder.id();
        let started = Instant::now();
        while netns(pid).is_none() || netns(pid) == netns(inside) {
            if started.elapsed() > Duration::from_secs(10) || client.holder.try_wait().ok().flatten().is_some() {
                return Err("the client's namespace didn't start".into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        fs::write(&client.script, include_str!("smoke-dhcp.sh"))
            .map_err(|e| format!("{}: {e}", client.script.display()))?;
        fs::set_permissions(&client.script, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("{}: {e}", client.script.display()))?;
        let _ = fs::remove_file(&client.jar);
        cables::in_namespace(inside, &["link", "add", CLIENT_CABLE, "type", "veth", "peer", "name", CLIENT_NIC])?;
        cables::in_namespace(inside, &["link", "set", CLIENT_NIC, "netns", &pid.to_string()])?;
        cables::in_namespace(inside, &["link", "set", CLIENT_CABLE, "master", "port2", "up"])?;
        // IPv4 only, as the lab: nothing the box would hear but the client's own DHCP and traffic.
        client.run(&[
            "sh",
            "-c",
            "echo 1 > /proc/sys/net/ipv6/conf/all/disable_ipv6 && echo 1 > /proc/sys/net/ipv6/conf/default/disable_ipv6",
        ])?;
        client.run(&["ip", "link", "set", "lo", "up"])?;
        client.run(&["ip", "link", "set", CLIENT_NIC, "address", CLIENT_MAC, "up"])?;
        Ok(client)
    }

    /// Runs a command in the client's namespace and gives its output, or why it failed.
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new("nsenter")
            .arg(format!("--target={}", self.holder.id()))
            .args(["--user", "--net", "--preserve-credentials", "--"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("can't run nsenter: {e}"))?;
        if !out.status.success() {
            // Its command line, which may carry the admin password, stays out of it.
            return Err(format!("{} failed in the client: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// Asks for a lease afresh, as a computer cabled in does, for about ten seconds: gives the
    /// router's address it names.
    fn lease(&self) -> Result<String, String> {
        let script = self.script.to_string_lossy();
        let out = self
            .run(&[
                "busybox",
                "udhcpc",
                "-i",
                CLIENT_NIC,
                "-f",
                "-q",
                "-n",
                "-t",
                "4",
                "-T",
                "2",
                "-x",
                "hostname:pi-smoke",
                "-s",
                &script,
            ])
            .map_err(|_| "the client got no lease on port 2".to_string())?;
        out.lines()
            .find_map(|line| line.strip_prefix("LEASE "))
            .and_then(|lease| lease.split_whitespace().nth(1))
            .map(String::from)
            .ok_or_else(|| "the client got no lease on port 2".into())
    }

    /// Asks the router's REST API over HTTPS, as the web UI does (its session in a cookie jar, the
    /// anti-forgery header): its status and the JSON it answered, or 0 and why when it didn't answer.
    fn api(&self, router: &str, method: &str, path: &str, body: Option<Value>) -> Result<(u16, Value), String> {
        let jar = self.jar.to_string_lossy();
        let url = format!("https://{router}/api/v1/{path}");
        let mut args = vec!["curl", "-sSk", "--max-time", "15", "-b", &jar, "-c", &jar];
        args.extend(["-H", "wrenway-anti-forgery: 1", "-w", "\n%{http_code}", "-X", method]);
        let body = body.map(|b| b.to_string());
        if let Some(body) = &body {
            args.extend(["-H", "content-type: application/json", "-d", body]);
        }
        args.push(&url);
        // curl fails when the router doesn't answer: then why, as curl says it.
        let out = match self.run(&args) {
            Ok(out) => out,
            Err(why) => return Ok((0, Value::String(why))),
        };
        let (answer, code) = out.rsplit_once('\n').unwrap_or(("", &out));
        Ok((code.trim().parse().unwrap_or(0), serde_json::from_str(answer).unwrap_or(Value::Null)))
    }

    /// Signs in with the admin password, then asks for `path`.
    fn signed_in(&self, router: &str, password: &str, path: &str) -> Result<(u16, Value), String> {
        let sign_in = json!({ "password": password });
        match self.api(router, "POST", "accounts/root/sessions", Some(sign_in))? {
            (204, _) => self.api(router, "GET", path, None),
            (0, why) => Err(format!("the core at {router} didn't answer: {}", why.as_str().unwrap_or_default())),
            (code, body) => Err(format!("signing in at {router} answered {code}: {body}")),
        }
    }

    /// Whether the client reaches the internet: the ISP's speed test, `BYTES` of it.
    fn internet(&self) -> Result<(), String> {
        let url = format!("http://{}/__down?bytes={BYTES}", super::namespace::ISP);
        let got = self
            .run(&["curl", "-s", "--max-time", "10", "-o", "/dev/null", "-w", "%{http_code} %{size_download}", &url])
            .unwrap_or_default();
        if got.trim() == format!("200 {BYTES}") {
            Ok(())
        } else {
            Err(format!("the client doesn't reach the internet ({url} gave {:?})", got.trim()))
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.holder.kill();
        let _ = self.holder.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_limit_is_ten_minutes_unless_set_in_seconds() {
        assert_eq!(boot_limit(None), Ok(Duration::from_secs(600)));
        assert_eq!(boot_limit(Some("")), Ok(Duration::from_secs(600)));
        assert_eq!(boot_limit(Some("30")), Ok(Duration::from_secs(30)));
        assert!(boot_limit(Some("soon")).is_err());
    }

    #[test]
    fn the_consoles_colours_and_modes_are_left_out() {
        let line =
            "[\x1b[0;32m  OK  \x1b[0m] Reached target \x1b[0;1;39mreboot.target\x1b[0m\r\n\x1b[?2004hroot@router:~# ";

        assert_eq!(plain(line), "[  OK  ] Reached target reboot.target\nroot@router:~# ");
    }

    #[test]
    fn an_answer_other_than_the_one_expected_says_what_was_asked() {
        assert_eq!(expect((201, Value::Null), 201, "Activate"), Ok(()));
        assert_eq!(
            expect((0, json!("curl: (28) Connection timed out")), 201, "Activate"),
            Err("Activate: the box didn't answer: curl: (28) Connection timed out".into())
        );
        assert_eq!(
            expect((409, json!({ "code": "activated" })), 201, "Activate"),
            Err("Activate answered 409, not 201: {\"code\":\"activated\"}".into())
        );
    }
}
