//! `cargo xtask lab`: the hands-on lab. The box's image, unchanged, and a desktop client on its LAN
//! port, in QEMU/KVM on the developer's computer, with real internet and without root.
//!
//! - `lab up [--debug]` boots the newest build of the shipped image (or the debug one) and the
//!   client, then opens the client's window. It returns once both are running.
//! - `lab desktop` opens the client's window again; closing it leaves the client running.
//! - `lab screen` opens a window on the box's screen, as a display plugged into the box shows it.
//! - `lab down` shuts both down (the power button, then QEMU's own quit) and closes the window.
//! - `lab cable <port> up|down` plugs or pulls the cable of one of the box's ports, and `lab isp
//!   <port>` moves the ISP's cable to that port and the client's to the other (see `lab/cables.rs`).
//! - `lab reset [--debug]` writes the box's disk again from the newest build, so first boot comes
//!   again: under a running lab it shuts the box down, writes its disk and starts it again.
//!
//! Exit codes: 0 when done, 1 when it couldn't be done (it says why), 2 when the command line is
//! wrong. Nothing waits for a keypress.
//!
//! **How it is wired.** One unprivileged user and network namespace, made by `pasta`, holds
//! everything. pasta's interface there, `uplink`, reaches the real internet through the computer's
//! own sockets: pasta's outbound NAT is all the lab does to the computer's network. Inside:
//!
//! - a bridge per box port, `port1` and `port2`, each a cable, with the box's NICs as taps on them
//!   (`box1`, `box2`) and the client's (`client`) on `port2`;
//! - the ISP, its cable (a veth pair) plugged into `port1`: `203.0.113.1`, dnsmasq handing the box
//!   a lease and forwarding DNS to the computer's own DNS servers, and NAT out of `uplink`, which
//!   reaches no private address;
//! - the box: q35, one PCIe root port per NIC, so port 1 (the WAN side) and port 2 (the LAN) are
//!   numbered by their PCI addresses; its disk a copy-on-write layer over the image; its screen
//!   served over SPICE on a Unix socket, as the client's display is;
//! - the client, built from `lab/client/` the first time, with a fixed hardware address, its
//!   display served over SPICE on a Unix socket, which `remote-viewer` opens.
//!
//! What persists is in `target/lab/` (the disks, the firmware's variables, the logs); the sockets
//! and process IDs of the running lab are in `$XDG_RUNTIME_DIR/wrenway-lab/`.

mod cables;
mod client;
mod namespace;
mod qmp;

use std::{
    fs,
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

const USAGE: &str =
    "usage: cargo xtask lab up [--debug]        boot the box (the shipped image, or the debug one) and the client
       cargo xtask lab desktop             open the client's window again
       cargo xtask lab screen              open a window on the box's screen
       cargo xtask lab down                stop everything
       cargo xtask lab cable 1|2 up|down   plug or pull the cable of the box's port 1 or 2
       cargo xtask lab isp 1|2             move the ISP's cable to that port, and the client's to the other
       cargo xtask lab reset [--debug]     write the box's disk again from the newest build: first boot again";

/// The box's ports.
const PORTS: [u8; 2] = [1, 2];

/// The firmware: OVMF, where Debian and Ubuntu put it.
const OVMF_CODE: &str = "/usr/share/OVMF/OVMF_CODE_4M.fd";
const OVMF_VARS: &str = "/usr/share/OVMF/OVMF_VARS_4M.fd";

/// Each machine's SMBIOS UUID, so the box's machine ID (`systemd.machine_id=firmware`) is the same
/// on every boot.
const BOX_UUID: &str = "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c01";
const CLIENT_UUID: &str = "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c02";

/// The hardware addresses: fixed, so the box knows the client again from run to run.
const BOX_PORT1_MAC: &str = "52:54:00:00:01:01";
const BOX_PORT2_MAC: &str = "52:54:00:00:01:02";
const CLIENT_MAC: &str = "52:54:00:00:02:01";

/// The box's disk: room for `/var` to grow to its 16 GiB cap at first boot.
const BOX_DISK: &str = "20G";

/// How long `lab down` waits for the machines to shut down by themselves.
const SHUTDOWN: Duration = Duration::from_secs(90);

/// A window on a machine's display, in `remote-viewer` on the computer's desktop: its title, what
/// it is called in messages, its machine, the machine's SPICE socket, and the files of its
/// viewer's process ID and log.
struct Window {
    title: &'static str,
    what: &'static str,
    machine: &'static str,
    spice: &'static str,
    pid: &'static str,
    log: &'static str,
}

/// The client's desktop, which `lab up` opens.
const DESKTOP: Window = Window {
    title: "Wrenway lab: the client",
    what: "the client's window",
    machine: "client",
    spice: "client.spice",
    pid: "viewer.pid",
    log: "viewer.log",
};

/// The box's screen, as a display plugged into the box shows it: only `lab screen` opens it.
const SCREEN: Window = Window {
    title: "Wrenway lab: the box's screen",
    what: "the box's screen",
    machine: "box",
    spice: "box.spice",
    pid: "screen.pid",
    log: "screen.log",
};

/// The lab's places: the repository, what persists (`target/lab/`), and what the running lab
/// keeps (`$XDG_RUNTIME_DIR/wrenway-lab/`, short enough for Unix socket paths).
pub struct Lab {
    root: PathBuf,
    state: PathBuf,
    run: PathBuf,
}

pub fn run(args: &[String]) -> ExitCode {
    if !cfg!(target_os = "linux") {
        eprintln!("xtask: lab: the lab runs on Linux only");
        return ExitCode::from(2);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["up"] => up(false),
        ["up", "--debug"] => up(true),
        ["desktop"] => window(&DESKTOP),
        ["screen"] => window(&SCREEN),
        ["down"] => down(),
        ["cable", port, state @ ("up" | "down")] if port_number(port).is_some() => {
            Lab::here().and_then(|lab| cables::cable(&lab, port_number(port).expect("checked"), *state == "up"))
        }
        ["isp", port] if port_number(port).is_some() => {
            Lab::here().and_then(|lab| cables::isp(&lab, port_number(port).expect("checked")))
        }
        ["reset"] => reset(false),
        ["reset", "--debug"] => reset(true),
        // Run by `lab up`, inside the lab's namespace.
        ["namespace", plan] => return namespace::run(Path::new(plan)),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("xtask: lab: {e}");
            ExitCode::FAILURE
        }
    }
}

impl Lab {
    fn here() -> Result<Lab, String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
        let runtime = match std::env::var_os("XDG_RUNTIME_DIR") {
            Some(dir) if !dir.is_empty() => PathBuf::from(dir),
            _ => std::env::temp_dir(),
        };
        Ok(Lab { state: root.join("target/lab"), run: runtime.join("wrenway-lab"), root })
    }

    /// The process ID of the running lab: pasta, which holds its namespace. None when it isn't up.
    fn running(&self) -> Option<u32> {
        alive(&self.run.join("lab.pid"), "pasta")
    }

    /// The process ID of a window's `remote-viewer`, if it is open.
    fn viewer(&self, window: &Window) -> Option<u32> {
        alive(&self.run.join(window.pid), "remote-viewer")
    }

    /// The first process inside the lab's namespaces: pasta's child. None when the lab isn't up.
    fn inside(&self) -> Option<u32> {
        let pasta = self.running()?;
        let children = fs::read_to_string(format!("/proc/{pasta}/task/{pasta}/children")).ok()?;
        children.split_whitespace().find_map(|child| child.parse().ok())
    }

    fn socket(&self, name: &str) -> PathBuf {
        self.run.join(name)
    }
}

/// A box port named on the command line.
fn port_number(word: &str) -> Option<u8> {
    word.parse().ok().filter(|port| PORTS.contains(port))
}

/// The process in a PID file, if it still runs the program named.
fn alive(pid_file: &Path, program: &str) -> Option<u32> {
    let pid: u32 = fs::read_to_string(pid_file).ok()?.trim().parse().ok()?;
    let comm = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    comm.trim().starts_with(&program[..program.len().min(15)]).then_some(pid)
}

fn say(what: &str) {
    println!("xtask: lab: {what}");
}

fn up(debug: bool) -> Result<(), String> {
    let lab = Lab::here()?;
    if lab.running().is_some() {
        return Err("the lab is already up; `cargo xtask lab down` stops it".into());
    }
    needs()?;
    let profile = if debug { "debug" } else { "shipped" };
    let image = lab.root.join(format!("target/image/wrenway-{profile}.raw"));
    if !image.exists() {
        let flag = if debug { " --debug" } else { "" };
        return Err(format!("there is no {profile} image yet: `cargo xtask image{flag}` builds it"));
    }
    let client_image = client::image(&lab)?;

    for dir in [&lab.state, &lab.run] {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Whatever a lab that was killed left behind.
    for entry in fs::read_dir(&lab.run).map_err(|e| format!("{}: {e}", lab.run.display()))?.flatten() {
        let _ = fs::remove_file(entry.path());
    }
    let box_disk = disk(&lab, &format!("box-{profile}"), &image, Some(BOX_DISK))?;
    let client_disk = disk(&lab, "client", &client_image, None)?;

    let machine = |name: &str, argv: Vec<String>| {
        serde_json::json!({
            "name": name,
            "argv": argv,
            "log": lab.state.join(format!("{name}-qemu.log")),
            "qmp": lab.socket(&format!("{name}.qmp")),
            "hold": lab.socket(&format!("{name}.hold")),
            "stopped": lab.socket(&format!("{name}.stopped")),
        })
    };
    let plan = serde_json::json!({
        "dns": upstream_dns()?,
        "ready": lab.socket("ready"),
        "machines": [machine("box", box_qemu(&lab, &box_disk)), machine("client", client_qemu(&lab, &client_disk))],
    });
    let plan_file = lab.run.join("plan.json");
    fs::write(&plan_file, serde_json::to_string_pretty(&plan).expect("JSON"))
        .map_err(|e| format!("{}: {e}", plan_file.display()))?;
    // Which of the box's images runs, for `lab reset`.
    let profile_file = lab.run.join("profile");
    fs::write(&profile_file, profile).map_err(|e| format!("{}: {e}", profile_file.display()))?;

    say(&format!("booting the box ({profile} image) and the client"));
    let log = lab.state.join("lab.log");
    let xtask = std::env::current_exe().map_err(|e| format!("can't find this program: {e}"))?;
    // pasta may only run programs in /usr/bin (its AppArmor profile), so a shell starts this one.
    let mut pasta = Command::new("pasta");
    pasta
        .args(["--foreground", "--quiet", "--config-net", "--ipv4-only", "--ns-ifname", "uplink", "--dns", "none"])
        // Nothing of the computer's reaches in, and nothing in reaches the computer's own ports.
        .args(["--tcp-ports", "none", "--udp-ports", "none", "--tcp-ns", "none", "--udp-ns", "none", "--no-map-gw"])
        .args(["--", "/bin/sh", "-c", r#"exec "$0" lab namespace "$1""#])
        .arg(&xtask)
        .arg(&plan_file);
    let pid = detach(&mut pasta, &log)?;
    fs::write(lab.run.join("lab.pid"), pid.to_string()).map_err(|e| format!("{}: {e}", lab.run.display()))?;

    let started = Instant::now();
    while !lab.socket("ready").exists() {
        if lab.running().is_none() {
            return Err(format!("the lab stopped while starting:\n{}", tail(&log, 15)));
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!(
                "the lab didn't start within a minute; `cargo xtask lab down` cleans up:\n{}",
                tail(&log, 15)
            ));
        }
        thread::sleep(Duration::from_millis(200));
    }
    match open_window(&lab, &DESKTOP) {
        Ok(()) => say("the client's window is open; closing it leaves the client running"),
        Err(e) => say(&format!("the client's window didn't open ({e}); `cargo xtask lab desktop` opens it")),
    }
    let console = lab.socket("box.console");
    say(&format!("the box's serial console is logged to {}", lab.state.join("box-serial.log").display()));
    if debug {
        say(&format!(
            "the box's root console: `socat -,rawer,escape=0x1d UNIX-CONNECT:{}` (Ctrl-] leaves it); from the client's terminal: `ssh router.local`",
            console.display()
        ));
    }
    say(
        "`cargo xtask lab desktop` opens the client's window again, `cargo xtask lab screen` the box's screen, `cargo xtask lab down` stops everything",
    );
    Ok(())
}

/// `lab desktop` and `lab screen`: opens the window, unless it is open already.
fn window(window: &Window) -> Result<(), String> {
    let lab = Lab::here()?;
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    if lab.viewer(window).is_some() {
        say(&format!("{} is already open", window.what));
        return Ok(());
    }
    open_window(&lab, window)?;
    say(&format!("{} is open; closing it leaves the {} running", window.what, window.machine));
    Ok(())
}

fn down() -> Result<(), String> {
    let lab = Lab::here()?;
    for window in [&DESKTOP, &SCREEN] {
        if let Some(viewer) = lab.viewer(window) {
            signal(viewer, rustix::process::Signal::TERM);
        }
    }
    let Some(pasta) = lab.running() else {
        say("the lab isn't up");
        let _ = fs::remove_dir_all(&lab.run);
        return Ok(());
    };
    say("shutting the box and the client down");
    for machine in ["client", "box"] {
        let _ = qmp::execute(&lab.socket(&format!("{machine}.qmp")), "system_powerdown");
    }
    if !gone(pasta, SHUTDOWN) {
        say("they didn't shut down in time; stopping them");
        for machine in ["client", "box"] {
            let _ = qmp::execute(&lab.socket(&format!("{machine}.qmp")), "quit");
        }
    }
    if !gone(pasta, Duration::from_secs(10)) {
        // pasta's child is the first process of the lab's own PID namespace: when it is killed,
        // the kernel kills everything else in there, the machines too.
        if let Some(inside) = lab.inside() {
            signal(inside, rustix::process::Signal::KILL);
        }
        signal(pasta, rustix::process::Signal::KILL);
    }
    if !gone(pasta, Duration::from_secs(5)) {
        return Err(format!("pasta ({pasta}) still runs"));
    }
    let _ = fs::remove_dir_all(&lab.run);
    say("the lab is down");
    Ok(())
}

/// `lab reset [--debug]`: the box's disk again from the newest build of its image, as installing a
/// new build on the box wipes it, so first boot comes again. With the lab down it writes the disk
/// of the image named (the shipped one by default) for the next `lab up`. With the lab up it resets
/// the box that runs: it shuts it down while holding it, writes its disk, and lets the lab start it
/// again with its cables as they were. The client runs on, but its carrier drops while the box is
/// down, as a device cabled into it sees, so it asks the new box for an address (`lab/cables.rs`).
fn reset(debug: bool) -> Result<(), String> {
    let lab = Lab::here()?;
    let running = lab.running().map(|_| fs::read_to_string(lab.run.join("profile")).unwrap_or_default());
    let profile = match running.as_deref() {
        Some(profile @ ("shipped" | "debug")) if debug && profile != "debug" => {
            return Err(format!("the lab runs the {profile} image; `cargo xtask lab reset` resets it"));
        }
        Some(profile @ ("shipped" | "debug")) => profile,
        Some(_) => return Err("can't tell which image the box runs; `cargo xtask lab down` first".into()),
        None if debug => "debug",
        None => "shipped",
    };
    let flag = if profile == "debug" { " --debug" } else { "" };
    let image = lab.root.join(format!("target/image/wrenway-{profile}.raw"));
    if !image.exists() {
        return Err(format!("there is no {profile} image: `cargo xtask image{flag}` builds it"));
    }
    let name = format!("box-{profile}");
    if running.is_none() {
        fs::create_dir_all(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?;
        wipe(&lab, &name);
        disk(&lab, &name, &image, Some(BOX_DISK))?;
        say(&format!("the box's disk is written again from {}", image.display()));
        say(&format!("`cargo xtask lab up{flag}` boots it to first boot"));
        return Ok(());
    }

    // A window on the box's screen closes when the box stops: it is opened again on the new boot.
    let screen = lab.viewer(&SCREEN).is_some();
    let held = Held(lab.socket("box.hold"));
    fs::write(&held.0, "").map_err(|e| format!("{}: {e}", held.0.display()))?;
    let cables = cables::box_stopping(&lab)?;
    say("shutting the box down");
    let qmp = lab.socket("box.qmp");
    qmp::execute(&qmp, "system_powerdown").map_err(|e| format!("the box isn't running ({e})"))?;
    let stopped = lab.socket("box.stopped");
    if !appears(&stopped, SHUTDOWN) {
        say("it didn't shut down in time; stopping it");
        let _ = qmp::execute(&qmp, "quit");
        if !appears(&stopped, Duration::from_secs(10)) {
            return Err("the box didn't stop".into());
        }
    }
    wipe(&lab, &name);
    disk(&lab, &name, &image, Some(BOX_DISK))?;
    say(&format!("the box's disk is written again from {}", image.display()));
    // The sockets the box's QEMU made.
    for file in ["box.qmp", "box.console", "box.spice"] {
        let _ = fs::remove_file(lab.socket(file));
    }
    drop(held);
    if !appears(&qmp, Duration::from_secs(30)) {
        return Err(format!(
            "the box didn't start again; see {} and {}",
            lab.state.join("box-qemu.log").display(),
            lab.state.join("lab.log").display()
        ));
    }
    cables::box_started(&lab, &cables)?;
    say("the box starts again, to first boot");
    if screen {
        if let Some(viewer) = lab.viewer(&SCREEN) {
            signal(viewer, rustix::process::Signal::TERM);
        }
        match open_window(&lab, &SCREEN) {
            Ok(()) => say("the box's screen is open again"),
            Err(e) => say(&format!("the box's screen didn't open again ({e}); `cargo xtask lab screen` opens it")),
        }
    }
    Ok(())
}

/// A machine held by `lab reset`: its hold file, removed when this is dropped, which lets the lab
/// start it again.
struct Held(PathBuf);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Whether the file exists, waiting up to `within` for it.
fn appears(file: &Path, within: Duration) -> bool {
    let started = Instant::now();
    while !file.exists() {
        if started.elapsed() > within {
            return false;
        }
        thread::sleep(Duration::from_millis(250));
    }
    true
}

/// Whether the process is gone, waiting up to `within` for it.
fn gone(pid: u32, within: Duration) -> bool {
    let started = Instant::now();
    while Path::new(&format!("/proc/{pid}")).exists() {
        if started.elapsed() > within {
            return false;
        }
        thread::sleep(Duration::from_millis(250));
    }
    true
}

fn signal(pid: u32, signal: rustix::process::Signal) {
    if let Some(pid) = rustix::process::Pid::from_raw(pid as i32) {
        let _ = rustix::process::kill_process(pid, signal);
    }
}

/// Opens a machine's display in `remote-viewer`, on the computer's desktop, and leaves it there.
fn open_window(lab: &Lab, window: &Window) -> Result<(), String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_none() {
        return Err("there is no graphical session here".into());
    }
    let log = lab.state.join(window.log);
    let mut viewer = Command::new("remote-viewer");
    viewer.args(["--title", window.title]).arg(format!("spice+unix://{}", lab.socket(window.spice).display()));
    let pid = detach(&mut viewer, &log)?;
    fs::write(lab.run.join(window.pid), pid.to_string()).map_err(|e| format!("{}: {e}", lab.run.display()))?;
    // A viewer that can't open its window stops at once.
    thread::sleep(Duration::from_secs(2));
    if lab.viewer(window).is_none() {
        return Err(format!("remote-viewer stopped:\n{}", tail(&log, 5)));
    }
    Ok(())
}

/// Starts a program that outlives this one: its own process group, no terminal, its output in `log`.
/// Gives its process ID.
fn detach(command: &mut Command, log: &Path) -> Result<u32, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let out = fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| format!("{}: {e}", log.display()))?;
    let child = command
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()
        .map_err(|e| format!("can't run {program}: {e}"))?;
    Ok(child.id())
}

/// The last lines of a log.
fn tail(log: &Path, lines: usize) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
}

/// The programs and files the lab needs on the computer.
fn needs() -> Result<(), String> {
    let programs = [
        ("qemu-system-x86_64", "qemu-system-x86"),
        ("qemu-img", "qemu-utils"),
        ("pasta", "passt"),
        ("dnsmasq", "dnsmasq-base"),
        ("remote-viewer", "virt-viewer"),
        ("ip", "iproute2"),
        ("nft", "nftables"),
    ];
    for (program, package) in programs {
        if Command::new(program).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return Err(format!(
                "{program} is missing (on Debian and Ubuntu, package {package}); see \"The hands-on lab\" in docs/development.md"
            ));
        }
    }
    for file in [OVMF_CODE, OVMF_VARS] {
        if !Path::new(file).exists() {
            return Err(format!("{file} is missing (on Debian and Ubuntu, package ovmf)"));
        }
    }
    fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/kvm")
        .map_err(|e| format!("/dev/kvm: {e} (your user needs to be in the kvm group)"))?;
    Ok(())
}

/// The computer's DNS servers, for the ISP's dnsmasq to forward to. systemd-resolved's own list
/// when it runs, since its stub on the loopback isn't reachable from the lab.
fn upstream_dns() -> Result<Vec<String>, String> {
    for file in ["/run/systemd/resolve/resolv.conf", "/etc/resolv.conf"] {
        let Ok(text) = fs::read_to_string(file) else { continue };
        let servers: Vec<String> = text
            .lines()
            .filter_map(|line| line.trim().strip_prefix("nameserver"))
            .filter_map(|address| address.trim().parse::<std::net::Ipv4Addr>().ok())
            .filter(|address| !address.is_loopback())
            .map(|address| address.to_string())
            .collect();
        if !servers.is_empty() {
            return Ok(servers);
        }
    }
    Err("found no IPv4 DNS server off the loopback in /run/systemd/resolve/resolv.conf or /etc/resolv.conf".into())
}

/// A machine's disk: a copy-on-write layer over `image`, kept from run to run, with the firmware's
/// variables next to it. A new build of the image starts both again, as installing a new build on
/// the box wipes it.
fn disk(lab: &Lab, name: &str, image: &Path, size: Option<&str>) -> Result<PathBuf, String> {
    let disk = lab.state.join(format!("{name}.qcow2"));
    let vars = lab.state.join(format!("{name}.vars.fd"));
    let stamp = lab.state.join(format!("{name}.base"));
    let meta = fs::metadata(image).map_err(|e| format!("{}: {e}", image.display()))?;
    let build = format!("{}\n{} {} {} {}\n", image.display(), meta.len(), meta.mtime(), meta.mtime_nsec(), meta.ino());
    if disk.exists() && vars.exists() && fs::read_to_string(&stamp).ok().as_deref() == Some(build.as_str()) {
        return Ok(disk);
    }
    if disk.exists() {
        say(&format!("{name}: {} is a new build, so its disk starts again from it", image.display()));
    }
    wipe(lab, name);
    let mut create = Command::new("qemu-img");
    create.args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(image).arg(&disk);
    if let Some(size) = size {
        create.arg(size);
    }
    crate::image::execute(&mut create)?;
    fs::copy(OVMF_VARS, &vars).map_err(|e| format!("{}: {e}", vars.display()))?;
    fs::write(&stamp, build).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(disk)
}

/// Deletes a machine's disk, with its firmware's variables, so `disk` writes it again.
fn wipe(lab: &Lab, name: &str) {
    for file in [format!("{name}.qcow2"), format!("{name}.vars.fd"), format!("{name}.base")] {
        let _ = fs::remove_file(lab.state.join(file));
    }
}

/// What every machine has: KVM on q35, UEFI with its own variables, its disk, entropy, its QMP
/// socket, and nothing QEMU would add by itself.
fn machine(lab: &Lab, name: &str, uuid: &str, memory: &str, disk: &Path) -> Vec<String> {
    let vars = lab.state.join(format!("{}.vars.fd", disk.file_stem().unwrap_or_default().to_string_lossy()));
    let mut argv: Vec<String> =
        ["qemu-system-x86_64", "-name", name, "-uuid", uuid, "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "2"]
            .map(String::from)
            .into();
    argv.extend(["-m".into(), memory.into(), "-nodefaults".into(), "-display".into(), "none".into()]);
    argv.extend([
        "-drive".into(),
        format!("if=pflash,format=raw,readonly=on,file={OVMF_CODE}"),
        "-drive".into(),
        format!("if=pflash,format=raw,file={}", vars.display()),
        "-drive".into(),
        format!("if=virtio,format=qcow2,discard=unmap,file={}", disk.display()),
        "-device".into(),
        "virtio-rng-pci".into(),
        "-qmp".into(),
        format!("unix:{},server=on,wait=off", lab.socket(&format!("{name}.qmp")).display()),
    ]);
    argv
}

/// The box: two virtio-net NICs, each behind a PCIe root port of its own, so port 1 (the WAN side,
/// on `port1`) comes before port 2 (the LAN, on `port2`) in PCI order. Its serial console, which
/// gets systemd's messages, is logged and can be attached to on a socket. Its screen, a plain VGA
/// display with the PS/2 keyboard q35 has, is served over SPICE, for `lab screen` and QMP's
/// `screendump`.
fn box_qemu(lab: &Lab, disk: &Path) -> Vec<String> {
    let mut argv = machine(lab, "box", BOX_UUID, "2048", disk);
    for (port, mac) in [(1, BOX_PORT1_MAC), (2, BOX_PORT2_MAC)] {
        argv.extend([
            "-device".into(),
            format!("pcie-root-port,id=root{port},chassis={port},bus=pcie.0,addr=0x{:x}", 0x10 + port - 1),
            "-netdev".into(),
            format!("tap,id=net{port},ifname=box{port},script=no,downscript=no"),
            "-device".into(),
            format!("virtio-net-pci,id=nic{port},netdev=net{port},bus=root{port},mac={mac}"),
        ]);
    }
    argv.extend([
        "-chardev".into(),
        format!(
            "socket,id=console,path={},server=on,wait=off,logfile={}",
            lab.socket("box.console").display(),
            lab.state.join("box-serial.log").display()
        ),
        "-serial".into(),
        "chardev:console".into(),
        "-device".into(),
        "VGA".into(),
        "-spice".into(),
        format!("unix=on,addr={},disable-ticketing=on", lab.socket("box.spice").display()),
        // While the boot screen shows, Plymouth takes what is written to the kernel's console, to
        // show it when Esc is pressed: systemd's status lines would never reach the serial console.
        // `plymouth.nolog` leaves them there; the UKI's stub adds it to the kernel command line
        // from the firmware's SMBIOS (Secure Boot is off), so the image stays as built.
        "-smbios".into(),
        "type=11,value=io.systemd.stub.kernel-cmdline-extra=plymouth.nolog".into(),
    ]);
    argv
}

/// The client: one NIC on `port2`, a display served over SPICE with its agent (the clipboard, the
/// window's size), QEMU's guest agent, and a tablet, so the pointer follows the window's.
fn client_qemu(lab: &Lab, disk: &Path) -> Vec<String> {
    let mut argv = machine(lab, "client", CLIENT_UUID, "4096", disk);
    argv.extend([
        "-netdev".into(),
        "tap,id=lan,ifname=client,script=no,downscript=no".into(),
        "-device".into(),
        format!("virtio-net-pci,id=nic,netdev=lan,mac={CLIENT_MAC}"),
        "-device".into(),
        "virtio-vga".into(),
        "-spice".into(),
        format!("unix=on,addr={},disable-ticketing=on", lab.socket("client.spice").display()),
        "-device".into(),
        "virtio-serial-pci".into(),
        "-chardev".into(),
        "spicevmc,id=vdagent,name=vdagent".into(),
        "-device".into(),
        "virtserialport,chardev=vdagent,name=com.redhat.spice.0".into(),
        "-chardev".into(),
        format!("socket,id=agent,path={},server=on,wait=off", lab.socket("client.agent").display()),
        "-device".into(),
        "virtserialport,chardev=agent,name=org.qemu.guest_agent.0".into(),
        "-device".into(),
        "qemu-xhci".into(),
        "-device".into(),
        "usb-tablet".into(),
        "-serial".into(),
        format!("file:{}", lab.state.join("client-serial.log").display()),
    ]);
    argv
}
