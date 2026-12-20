//! `cargo xtask lab`: the hands-on lab. The box with an empty disk and the newest build as its USB
//! stick, and a desktop client on its LAN port, in QEMU/KVM on the developer's computer, with real
//! internet and without root.
//!
//! - `lab up [--shipped]` boots the box and the client, then opens the client's window. It returns
//!   once both are running. The box's USB stick is the newest build of the debug image (or the
//!   shipped one), plugged in only while the box's disk holds no install: a box with an empty disk
//!   boots live from its stick, an installed one from its disk.
//! - `lab up --pi [--shipped]` boots the Raspberry Pi box instead, the newest build of the Pi image
//!   as its card, under emulation, and the client (see `lab/pi.rs`). Every command works with it,
//!   but those for what such a box doesn't have: its USB stick, its screen, its radio.
//! - `lab desktop [2]` opens the client's window again, or client 2's; closing it leaves it running.
//! - `lab screen` opens a window on the box's screen, as a display plugged into the box shows it.
//! - `lab down` switches the switches off, shuts the box and the clients down (the power button,
//!   then QEMU's own quit) and closes the windows.
//! - `lab cable <port> up|down` plugs or pulls the cable of one of the box's ports, and `lab isp
//!   <port>` moves the ISP's cable to that port and the client's to the other (see `lab/cables.rs`).
//! - `lab stick out|in` pulls the box's USB stick or plugs it in again, while the box runs.
//! - `lab switch [1|2] in|out|reset` boots an OpenWrt switch at its first boot and cables it in:
//!   switch 1 between the box's LAN port and the client, switch 2 behind switch 1. It takes it out
//!   again, or resets it. `lab client 2 in|out` boots a second desktop behind them or shuts it down,
//!   and `lab chain` cables in both switches and both clients at once (see `lab/chain.rs`).
//! - `lab reset [--pi] [--shipped]` empties the box's disk and its firmware's variables and plugs its stick
//!   in, so the box boots live from its stick, as a new box does: under a running lab it shuts the
//!   box down, empties them and starts it again. A new build does the same at the next `lab up`.
//!   The Raspberry Pi box gets its card written with its image again, as a new box.
//! - `lab deploy` builds the core, the HAL and the web UI as the image does and puts them onto the
//!   running debug box, which restarts them and keeps its state (see `lab/deploy.rs`).
//! - `lab password [--reset]` prints the router's admin password, which only the debug image keeps
//!   readable, or sets a new random one and prints it (see `lab/password.rs`).
//!
//! Exit codes: 0 when done, 1 when it couldn't be done (it says why), 2 when the command line is
//! wrong. Only the station join prompts for input.
//!
//! **How it is wired.** One unprivileged user and network namespace, made by `pasta`, holds
//! everything. pasta's interface there, `uplink`, reaches the real internet through the computer's
//! own sockets: pasta's outbound NAT is all the lab does to the computer's network. Inside:
//!
//! - a bridge per box port, `port1` and `port2`, each a cable, with the box's NICs as taps on them
//!   (`box1`, `box2`) and the client's (`client`) on `port2`, and IPv6 off on all of them, so they
//!   send nothing of their own and the box hears only the machines cabled to it;
//! - the ISP, its cable (a veth pair) plugged into `port1`: `203.0.113.1`, dnsmasq handing the box
//!   a lease and forwarding DNS to the computer's own DNS servers, and NAT out of `uplink`, which
//!   reaches no private address;
//! - the box: q35, one PCIe root port per NIC, so port 1 (the WAN side) and port 2 (the LAN) are
//!   numbered by their PCI addresses; its disk an empty virtio disk of 32 GB, kept from run to run
//!   with its firmware's variables; its USB stick a copy of the image, read-only, on an xHCI
//!   controller; its screen served over SPICE on a Unix socket, as the client's display is;
//! - the client, built from `lab/client/` the first time, with a fixed hardware address, its
//!   display served over SPICE on a Unix socket, which `remote-viewer` opens;
//! - once `lab switch in` boots it, an OpenWrt switch, its taps on bridges of their own, its uplink
//!   in the box's LAN port and the client's cable in its `lan1`; once `lab switch 2 in` boots it, a
//!   second one, its uplink in switch 1's `lan2`; and once `lab client 2 in` boots it, a second
//!   client, in switch 2's `lan1` or switch 1's `lan3`.
//!
//! What persists is in `target/lab/` (the disks, the stick, the firmware's variables, the logs);
//! the sockets and process IDs of the running lab are in `$XDG_RUNTIME_DIR/wrenway-lab/`.

mod agent;
mod cables;
mod chain;
mod client;
mod console;
pub(crate) mod deploy;
mod namespace;
mod password;
pub(crate) mod pi;
pub(crate) mod qmp;
mod radio;
mod smoke;
mod wifi;
// The core's own sealing, so the lab opens what the box seals with the same code (ADR 0008).
#[path = "../../crates/core/src/sealed.rs"]
mod sealed;
mod switch;

use std::{
    fs,
    os::unix::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

const USAGE: &str =
    "usage: cargo xtask lab up [--shipped]      boot the box (the debug image, or the shipped one) and the client
       cargo xtask lab up --pi [--shipped] boot the Raspberry Pi box under emulation (the debug Pi image, or the shipped one) and the client
       cargo xtask lab desktop [1|2]       open the client's window again, or client 2's
       cargo xtask lab screen              open a window on the box's screen
       cargo xtask lab down                stop everything
       cargo xtask lab cable 1|2 up|down   plug or pull the cable of the box's port 1 or 2
       cargo xtask lab isp 1|2             move the ISP's cable to that port, and the client's to the other
       cargo xtask lab stick out|in        pull the box's USB stick, or plug it in again
       cargo xtask lab switch [N] in|out   put OpenWrt switch N in (1, the default: between the box's LAN port and the client; 2: behind 1), or take it out
       cargo xtask lab switch [N] reset    reset OpenWrt switch N: it boots at its first boot again
       cargo xtask lab client 2 in|out     boot a second desktop behind the switches, or shut it down
       cargo xtask lab chain               both switches in, the client on switch 1 and client 2 on switch 2
       cargo xtask lab wifi join [NAME]    join the simulated station to the household Wi-Fi
       cargo xtask lab wifi join --setup   join the simulated station to the box's own setup Wi-Fi, and reach the wizard
       cargo xtask lab wifi cable up|down  plug or pull both access points on the switches
       cargo xtask lab wifi radio          give the box its own radio, on the Wi-Fi lab's medium
       cargo xtask lab wifi activate [--unconfirmed|--other-address]  set the box up from the station, Activate, join the household Wi-Fi and confirm
       cargo xtask lab reset [--shipped]   empty the box's disk and plug its stick in: it boots live, as a new box
       cargo xtask lab reset --pi [--shipped]  write the Raspberry Pi box's card again: it boots as a new box
       cargo xtask lab deploy              build the core, the HAL and the web UI, and run them on the debug box
       cargo xtask lab password [--reset]  print the router's admin password (debug image only), or set a new one and print it";

/// The box's images, by their profile: the debug one, which the lab boots unless told, and the
/// shipped one, as owners run it.
const DEBUG: &str = "debug";
const SHIPPED: &str = "shipped";

/// The box's ports.
const PORTS: [u8; 2] = [1, 2];

/// The firmware: OVMF, where Debian and Ubuntu put it.
pub(crate) const OVMF_CODE: &str = "/usr/share/OVMF/OVMF_CODE_4M.fd";
pub(crate) const OVMF_VARS: &str = "/usr/share/OVMF/OVMF_VARS_4M.fd";

/// The box's SMBIOS UUID, so its machine ID (`systemd.machine_id=firmware`) is the same on every
/// boot. The clients' and the switches' are next to it (`lab/client.rs`, `lab/switch.rs`).
const BOX_UUID: &str = "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c01";

/// The box's hardware addresses: fixed, as the clients' are.
const BOX_PORT1_MAC: &str = "52:54:00:00:01:01";
const BOX_PORT2_MAC: &str = "52:54:00:00:01:02";

/// The box's own disk, which the installer writes: 32 GB, room for ADR 0001's layout with `/var` at
/// its 16 GiB cap.
const BOX_DISK: u64 = 32_000_000_000;

/// The box's USB stick, as QEMU names it: its device (which `lab stick` plugs and pulls) and the
/// image behind it (which stays while the stick is out).
const STICK: &str = "stick";
const STICK_IMAGE: &str = "stick-image";

/// How long `lab down` waits for the machines to shut down by themselves.
const SHUTDOWN: Duration = Duration::from_secs(90);

/// A window on a machine's display, in `remote-viewer` on the computer's desktop: its title, what
/// it is called in messages, its machine as messages call it, the machine's SPICE socket, and the
/// files of its viewer's process ID and log.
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
    machine: "the client",
    spice: "client.spice",
    pid: "viewer.pid",
    log: "viewer.log",
};

/// Client 2's desktop, which `lab client 2 in` opens.
const DESKTOP2: Window = Window {
    title: "Wrenway lab: client 2",
    what: "client 2's window",
    machine: "client 2",
    spice: "client2.spice",
    pid: "viewer2.pid",
    log: "viewer2.log",
};

/// The box's screen, as a display plugged into the box shows it: only `lab screen` opens it.
const SCREEN: Window = Window {
    title: "Wrenway lab: the box's screen",
    what: "the box's screen",
    machine: "the box",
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
        ["up", flags @ ..] if BoxImage::named(flags).is_some() => up(BoxImage::named(flags).expect("checked")),
        // Run by `lab up`, inside the lab's namespace.
        ["namespace", plan] => return namespace::run(Path::new(plan)),
        // Run by the lab's namespace as the Raspberry Pi box's machine.
        ["pi-firmware", spec] => return pi::firmware::run(Path::new(spec)),
        ["down"] => down(),
        ["stick", "out" | "in"] if pi_box_runs() => {
            Err("the Raspberry Pi box runs from its card: it has no USB stick".into())
        }
        ["screen"] if pi_box_runs() => Err("the Raspberry Pi box has no screen in the lab".into()),
        ["wifi", "radio"] if pi_box_runs() => Err("the Raspberry Pi box has no radio in the lab".into()),
        ["desktop"] | ["desktop", "1"] => window(&DESKTOP),
        ["desktop", "2"] => window(&DESKTOP2),
        ["screen"] => window(&SCREEN),
        ["cable", port, state @ ("up" | "down")] if port_number(port).is_some() => {
            Lab::here().and_then(|lab| cables::cable(&lab, port_number(port).expect("checked"), *state == "up"))
        }
        ["isp", port] if port_number(port).is_some() => {
            Lab::here().and_then(|lab| cables::isp(&lab, port_number(port).expect("checked")))
        }
        ["stick", state @ ("out" | "in")] => stick(*state == "in"),
        ["switch", action @ ("in" | "out" | "reset")] => {
            Lab::here().and_then(|lab| chain::switch(&lab, &switch::ONE, action))
        }
        ["switch", number, action @ ("in" | "out" | "reset")] if switch_number(number).is_some() => {
            Lab::here().and_then(|lab| chain::switch(&lab, switch_number(number).expect("checked"), action))
        }
        ["client", "2", state @ ("in" | "out")] => Lab::here().and_then(|lab| chain::client2(&lab, *state == "in")),
        ["chain"] => Lab::here().and_then(|lab| chain::chain(&lab)),
        ["wifi", "join", "--setup"] => Lab::here().and_then(|lab| wifi::join_setup(&lab)),
        ["wifi", "join", name @ ..] if name.len() <= 1 => {
            Lab::here().and_then(|lab| wifi::join(&lab, name.first().copied()))
        }
        ["wifi", "cable", state @ ("up" | "down")] => Lab::here().and_then(|lab| wifi::cable(&lab, *state == "up")),
        ["wifi", "radio"] => Lab::here().and_then(|lab| radio::radio(&lab)),
        ["wifi", "activate"] => Lab::here().and_then(|lab| wifi::activate(&lab, true, false)),
        ["wifi", "activate", "--unconfirmed"] => Lab::here().and_then(|lab| wifi::activate(&lab, false, false)),
        ["wifi", "activate", "--other-address"] => Lab::here().and_then(|lab| wifi::activate(&lab, true, true)),
        ["reset"] => reset(None),
        ["reset", flags @ ..] if BoxImage::named(flags).is_some() => reset(BoxImage::named(flags)),
        ["deploy"] => Lab::here().and_then(|lab| deploy::deploy(&lab)),
        ["password"] => Lab::here().and_then(|lab| password::password(&lab, false)),
        ["password", "--reset"] => Lab::here().and_then(|lab| password::password(&lab, true)),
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

/// `cargo xtask pi-smoke`, which the `pi` suite runs (see `lab/smoke.rs`).
pub fn smoke() -> ExitCode {
    smoke::run()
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

/// Whether the running lab's box is the Raspberry Pi's (`lab up --pi`).
fn pi_box_runs() -> bool {
    Lab::here().is_ok_and(|lab| running_box(&lab).is_some_and(|the_box| the_box.pi))
}

/// The box the running lab boots, as `lab up` wrote it in the run directory. None when the lab
/// isn't up, or that can't be read.
fn running_box(lab: &Lab) -> Option<BoxImage> {
    lab.running()?;
    BoxImage::parse(&fs::read_to_string(lab.run.join("profile")).ok()?)
}

/// What `lab up --pi` writes before the profile in the running lab's `profile` file.
const PI: &str = "pi-";

/// Which box the lab boots, and from which image: the first platform's (q35, with KVM) or the
/// Raspberry Pi's under emulation (`--pi`), the debug image or the shipped one (`--shipped`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoxImage {
    pi: bool,
    profile: &'static str,
}

impl BoxImage {
    const DEBUG: BoxImage = BoxImage { pi: false, profile: DEBUG };

    /// As the command line names it after `lab up` or `lab reset`: `--pi` and `--shipped`, each at
    /// most once, in any order.
    fn named(flags: &[&str]) -> Option<BoxImage> {
        let pi = flags.iter().filter(|&&f| f == "--pi").count();
        let shipped = flags.iter().filter(|&&f| f == "--shipped").count();
        (pi <= 1 && shipped <= 1 && pi + shipped == flags.len())
            .then_some(BoxImage { pi: pi == 1, profile: if shipped == 1 { SHIPPED } else { DEBUG } })
    }

    /// As the running lab's `profile` file has it: `debug`, `shipped`, `pi-debug` or `pi-shipped`.
    fn parse(text: &str) -> Option<BoxImage> {
        let (pi, profile) = match text.trim().strip_prefix(PI) {
            Some(profile) => (true, profile),
            None => (false, text.trim()),
        };
        [DEBUG, SHIPPED].into_iter().find(|&p| p == profile).map(|profile| BoxImage { pi, profile })
    }

    /// What the running lab's `profile` file says.
    fn tag(self) -> String {
        if self.pi { format!("{PI}{}", self.profile) } else { self.profile.to_string() }
    }

    fn debug(self) -> bool {
        self.profile == DEBUG
    }

    /// The flags `lab up` and `lab reset` name it with: ` --pi --shipped`.
    fn flags(self) -> String {
        format!("{}{}", if self.pi { " --pi" } else { "" }, lab_flag(self.profile))
    }

    /// As messages call it: "the debug image", "the shipped Pi image".
    fn what(self) -> String {
        format!("the {} {}image", self.profile, if self.pi { "Pi " } else { "" })
    }

    /// The newest build of its image.
    fn image(self, lab: &Lab) -> PathBuf {
        let platform = if self.pi { crate::image::Platform::Pi } else { crate::image::Platform::X86_64 };
        lab.root.join(format!("target/image/{}.raw", platform.image_name(self.profile)))
    }

    /// Why there is no image to boot, and what builds it.
    fn missing(self) -> String {
        format!(
            "there is no {} yet: `cargo xtask image{}{}` builds it",
            self.what().trim_start_matches("the "),
            if self.pi { " --pi" } else { "" },
            image_flag(self.profile)
        )
    }
}

/// A box port named on the command line.
fn port_number(word: &str) -> Option<u8> {
    word.parse().ok().filter(|port| PORTS.contains(port))
}

/// A switch named on the command line.
fn switch_number(word: &str) -> Option<&'static switch::Switch> {
    word.parse().ok().and_then(switch::Switch::numbered)
}

/// The process in a PID file, if it still runs the program named.
fn alive(pid_file: &Path, program: &str) -> Option<u32> {
    let pid: u32 = fs::read_to_string(pid_file).ok()?.trim().parse().ok()?;
    let comm = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    runs(comm.trim(), program).then_some(pid)
}

/// Whether a process named `comm` (as `/proc/<pid>/comm` has it, cut at 15 bytes) runs `program`.
/// A process [`detach`] started in a scope of its own is `systemd-run` until the scope is made and
/// it runs the program in its place: a moment, which counts as running it already.
fn runs(comm: &str, program: &str) -> bool {
    comm.starts_with(&program[..program.len().min(15)]) || comm == "systemd-run"
}

fn say(what: &str) {
    println!("xtask: lab: {what}");
}

/// `cargo xtask image`'s flag for a profile's image.
fn image_flag(profile: &str) -> &'static str {
    if profile == DEBUG { " --debug" } else { "" }
}

/// `lab up`'s and `lab reset`'s flag for a profile's image.
fn lab_flag(profile: &str) -> &'static str {
    if profile == SHIPPED { " --shipped" } else { "" }
}

fn up(the_box: BoxImage) -> Result<(), String> {
    let lab = Lab::here()?;
    if lab.running().is_some() {
        return Err("the lab is already up; `cargo xtask lab down` stops it".into());
    }
    needs(the_box.pi)?;
    let profile = the_box.profile;
    let image = the_box.image(&lab);
    if !image.exists() {
        return Err(the_box.missing());
    }
    let client_image = client::image(&lab)?;

    for dir in [&lab.state, &lab.run] {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Whatever a lab that was killed left behind.
    for entry in fs::read_dir(&lab.run).map_err(|e| format!("{}: {e}", lab.run.display()))?.flatten() {
        let _ = fs::remove_file(entry.path());
    }
    let (box_argv, booting) = if the_box.pi {
        let card = pi::prepare(&lab, profile, &image)?;
        (
            pi::box_argv(&card)?,
            format!("booting the Raspberry Pi box under emulation from its card ({profile} image), and the client"),
        )
    } else {
        let disks = box_disks(&lab, profile, &image)?;
        let stick_in = !holds_install(&disks.disk)?;
        let booting = if stick_in {
            format!("booting the box live from its USB stick ({profile} image, its disk empty) and the client")
        } else {
            format!(
                "booting the box from its disk, which holds an install, with no USB stick ({profile} image), and the client"
            )
        };
        (box_qemu(&lab, &disks, stick_in), booting)
    };
    let client_disk = disk(&lab, client::ONE.name, &client_image)?;
    let machines = vec![("box", box_argv), ("client", client::qemu_argv(&lab, &client::ONE, &client_disk))];
    start(&lab, &the_box.tag(), machines, || say(&booting))?;
    match open_window(&lab, &DESKTOP) {
        Ok(()) => say("the client's window is open; closing it leaves the client running"),
        Err(e) => say(&format!("the client's window didn't open ({e}); `cargo xtask lab desktop` opens it")),
    }
    let console = lab.socket("box.console");
    say(&format!("the box's serial console is logged to {}", lab.state.join("box-serial.log").display()));
    if the_box.debug() {
        say(&format!(
            "the box's root console: `socat -,rawer,escape=0x1d UNIX-CONNECT:{}` (Ctrl-] leaves it); from the client's terminal: `ssh router.local`",
            console.display()
        ));
        say("`cargo xtask lab deploy` puts new code onto the box");
    }
    if the_box.pi {
        say("`cargo xtask lab desktop` opens the client's window again, `cargo xtask lab down` stops everything");
    } else {
        say(
            "`cargo xtask lab desktop` opens the client's window again, `cargo xtask lab screen` the box's screen, `cargo xtask lab down` stops everything",
        );
    }
    Ok(())
}

/// Starts the lab's namespace with these machines, by name and command line, and returns once each
/// runs. `profile` is the box's image, as `lab reset` reads it; `booting` says what boots, once the
/// namespace is about to start.
fn start(lab: &Lab, profile: &str, machines: Vec<(&str, Vec<String>)>, booting: impl FnOnce()) -> Result<(), String> {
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
    let machines: Vec<serde_json::Value> = machines.into_iter().map(|(name, argv)| machine(name, argv)).collect();
    let plan = serde_json::json!({
        "dns": upstream_dns()?,
        "ready": lab.socket("ready"),
        "machines": machines,
    });
    let plan_file = lab.run.join("plan.json");
    fs::write(&plan_file, serde_json::to_string_pretty(&plan).expect("JSON"))
        .map_err(|e| format!("{}: {e}", plan_file.display()))?;
    // Which of the box's images runs, for `lab reset`.
    let profile_file = lab.run.join("profile");
    fs::write(&profile_file, profile).map_err(|e| format!("{}: {e}", profile_file.display()))?;

    booting();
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
    Ok(())
}

/// `lab desktop` and `lab screen`: opens the window, unless it is open already.
fn window(window: &Window) -> Result<(), String> {
    let lab = Lab::here()?;
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    if window.spice == DESKTOP2.spice && !client::running(&lab) {
        return Err("client 2 isn't in; `cargo xtask lab client 2 in` boots it".into());
    }
    if lab.viewer(window).is_some() {
        say(&format!("{} is already open", window.what));
        return Ok(());
    }
    open_window(&lab, window)?;
    say(&format!("{} is open; closing it leaves {} running", window.what, window.machine));
    Ok(())
}

fn down() -> Result<(), String> {
    let lab = Lab::here()?;
    for window in [&DESKTOP, &DESKTOP2, &SCREEN] {
        if let Some(viewer) = lab.viewer(window) {
            signal(viewer, rustix::process::Signal::TERM);
        }
    }
    let Some(pasta) = lab.running() else {
        say("the lab isn't up");
        let _ = fs::remove_dir_all(&lab.run);
        return Ok(());
    };
    for switch in [&switch::TWO, &switch::ONE] {
        if switch::stop(&lab, switch) {
            say(&format!("{} is off", switch.what()));
        }
    }
    let client2 = client::running(&lab);
    say(if client2 {
        "shutting the box and both clients down"
    } else if lab.socket("client.qmp").exists() {
        "shutting the box and the client down"
    } else {
        "shutting the box down"
    });
    for machine in ["client", "box"] {
        let _ = qmp::execute(&lab.socket(&format!("{machine}.qmp")), "system_powerdown");
    }
    // Client 2 isn't one of the machines the namespace waits for: it shuts down meanwhile, before
    // the namespace ends and takes it with it.
    let since = Instant::now();
    if client2 {
        client::stop(&lab, SHUTDOWN);
    }
    if !gone(pasta, SHUTDOWN.saturating_sub(since.elapsed())) {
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

/// `lab reset [--pi] [--shipped]`: the box as a new box, its disk empty and its firmware's variables
/// new, with the newest build of its image as its USB stick, plugged in: it boots live from the
/// stick, without whatever `lab deploy` put on it. The Raspberry Pi box, which runs from its card,
/// gets its card written with the newest build of its image again. With the lab down it does so for
/// the box and image named (the x86 box's debug one by default), for the next `lab up`. With the
/// lab up it resets the box that runs: it shuts it down while holding it, empties its disk (or
/// writes its card), and lets the lab start it again with its stick in and its cables as they were.
/// The client runs on, but its carrier drops while the box is down, as a device cabled into it
/// sees, so it asks the new box for an address (`lab/cables.rs`).
fn reset(named: Option<BoxImage>) -> Result<(), String> {
    let lab = Lab::here()?;
    let running = lab.running().map(|_| fs::read_to_string(lab.run.join("profile")).unwrap_or_default());
    let the_box = reset_box(running.as_deref(), named)?;
    let profile = the_box.profile;
    let image = the_box.image(&lab);
    if !image.exists() {
        return Err(the_box.missing());
    }
    let name = format!("box-{profile}");
    if running.is_none() {
        fs::create_dir_all(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?;
        if the_box.pi {
            pi::new_card(&lab, profile, &image)?;
            say(&format!("the box's card is written with {} again", image.display()));
            say(&format!("`cargo xtask lab up{}` boots it as a new box", the_box.flags()));
        } else {
            wipe(&lab, &name);
            box_disks(&lab, profile, &image)?;
            say(&format!("the box's disk is empty, and its stick is {}", image.display()));
            say(&format!("`cargo xtask lab up{}` boots it live from its stick", the_box.flags()));
        }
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
    // The lab starts the box again as the plan says: a new box.
    let argv = if the_box.pi {
        pi::wipe(&lab, profile);
        let card = pi::prepare(&lab, profile, &image)?;
        say(&format!("the box's card is written with {} again", image.display()));
        pi::box_argv(&card)?
    } else {
        wipe(&lab, &name);
        let disks = box_disks(&lab, profile, &image)?;
        say(&format!("the box's disk is empty, and its stick is {}", image.display()));
        box_qemu(&lab, &disks, true)
    };
    replan(&lab, "box", argv)?;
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
    say(if the_box.pi {
        "the box starts again from its card, as a new box"
    } else {
        "the box starts again, live from its stick"
    });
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

/// Which box and image `lab reset` resets: the running box's, whatever it is, unless another is
/// named; with the lab down, the one named, or the x86 box's debug image.
fn reset_box(running: Option<&str>, named: Option<BoxImage>) -> Result<BoxImage, String> {
    let Some(running) = running else { return Ok(named.unwrap_or(BoxImage::DEBUG)) };
    let running =
        BoxImage::parse(running).ok_or("can't tell which image the box runs; `cargo xtask lab down` first")?;
    match named {
        Some(named) if named != running => {
            Err(format!("the lab runs {}; `cargo xtask lab reset{}` resets it", running.what(), running.flags()))
        }
        _ => Ok(running),
    }
}

/// `lab stick out|in`: pulls the box's USB stick, or plugs it in again, as a person does while the
/// box runs. The box sees it go or come at once; a box that reboots meanwhile keeps it as it is.
fn stick(plug: bool) -> Result<(), String> {
    let lab = Lab::here()?;
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    let qmp = lab.socket("box.qmp");
    let plugged = stick_plugged(&qmp)?;
    match (plug, plugged) {
        (true, true) => say("the stick is already in"),
        (false, false) => say("the stick is already out"),
        (true, false) => {
            qmp::execute_with(
                &qmp,
                "device_add",
                serde_json::json!({
                    "driver": "usb-storage", "id": STICK, "bus": "xhci.0", "drive": STICK_IMAGE, "removable": true,
                }),
            )?;
            say("the stick is in");
        }
        (false, true) => {
            qmp::execute_with(&qmp, "device_del", serde_json::json!({ "id": STICK }))?;
            say("the stick is out");
        }
    }
    Ok(())
}

/// Whether the box's USB stick is plugged in, as its QEMU says.
fn stick_plugged(qmp: &Path) -> Result<bool, String> {
    let devices = qmp::execute_with(qmp, "qom-list", serde_json::json!({ "path": "/machine/peripheral" }))
        .map_err(|e| format!("the box isn't running ({e})"))?;
    Ok(devices.as_array().into_iter().flatten().any(|device| device["name"] == STICK))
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
///
/// With a systemd user manager, the program runs in a transient scope of its own (`systemd-run
/// --user --scope`, which runs it in the same process, so the ID is the program's). Without one, a
/// machine the lab starts stays in the control group of whatever ran this command. A terminal, an
/// editor's task or an agent's shell is often a scope that systemd stops as a whole when it ends,
/// and that would stop the machine with it.
fn detach(command: &mut Command, log: &Path) -> Result<u32, String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let mut scoped = in_own_scope(command);
    let command = scoped.as_mut().unwrap_or(command);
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

/// The user's own runtime directory, where its systemd user manager listens: `$XDG_RUNTIME_DIR`, or the
/// one above it, since the Wi-Fi lab (`lab/wifi/demo`) keeps its lab one directory deeper. None
/// with no user manager.
pub(crate) fn user_runtime() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    [runtime.as_path(), runtime.parent()?]
        .into_iter()
        .find(|dir| dir.join("systemd/private").exists())
        .map(Path::to_path_buf)
}

/// `command` run in a transient systemd user scope of its own, or `None` with no user manager to
/// ask (no `systemd-run`, or no manager listening in `$XDG_RUNTIME_DIR`). Its environment and
/// directory go with it.
fn in_own_scope(command: &Command) -> Option<Command> {
    let manager = user_runtime()?;
    let systemd_run = ["/usr/bin/systemd-run", "/bin/systemd-run"].into_iter().map(Path::new).find(|p| p.exists())?;
    let mut scoped = Command::new(systemd_run);
    scoped.env("XDG_RUNTIME_DIR", manager);
    scoped.args(scope_args(command.get_program())).arg(command.get_program()).args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => scoped.env(key, value),
            None => scoped.env_remove(key),
        };
    }
    if let Some(dir) = command.get_current_dir() {
        scoped.current_dir(dir);
    }
    Some(scoped)
}

/// `systemd-run`'s arguments before the program: a scope of the user manager's, gone once the
/// program ends, whether it failed or not, and named for the lab in `systemctl --user`.
fn scope_args(program: &std::ffi::OsStr) -> Vec<String> {
    let name = Path::new(program).file_name().unwrap_or(program).to_string_lossy();
    vec![
        "--user".into(),
        "--scope".into(),
        "--quiet".into(),
        "--collect".into(),
        format!("--description=Wrenway lab: {name}"),
        "--".into(),
    ]
}

/// The last lines of a log.
fn tail(log: &Path, lines: usize) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
}

/// The programs and files the lab needs on the computer: QEMU with KVM and the firmware, for the
/// clients and the x86 box, and for the Raspberry Pi box QEMU for arm64 too, and podman (for its
/// virtio modules).
fn needs(pi: bool) -> Result<(), String> {
    let lab = [("pasta", "passt"), ("dnsmasq", "dnsmasq-base"), ("ip", "iproute2"), ("nft", "nftables")];
    let x86 = [("qemu-system-x86_64", "qemu-system-x86"), ("qemu-img", "qemu-utils"), ("remote-viewer", "virt-viewer")];
    let arm = [("qemu-system-aarch64", "qemu-system-arm"), ("podman", "podman")];
    let programs: Vec<(&str, &str)> =
        lab.into_iter().chain(x86).chain(if pi { arm.to_vec() } else { vec![] }).collect();
    installed(&programs)?;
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

/// Each program, by the Debian and Ubuntu package it comes in, answers `--version`.
fn installed(programs: &[(&str, &str)]) -> Result<(), String> {
    for &(program, package) in programs {
        let mut command = if program == "podman" { crate::image::podman() } else { Command::new(program) };
        if command.arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return Err(format!(
                "{program} is missing (on Debian and Ubuntu, package {package}); see docs/development/lab.md"
            ));
        }
    }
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
/// variables next to it. A new build of the image starts both again.
fn disk(lab: &Lab, name: &str, image: &Path) -> Result<PathBuf, String> {
    let disk = lab.state.join(format!("{name}.qcow2"));
    let vars = lab.state.join(format!("{name}.vars.fd"));
    let stamp = lab.state.join(format!("{name}.base"));
    let build = build_of(image)?;
    if disk.exists() && vars.exists() && fs::read_to_string(&stamp).ok().as_deref() == Some(build.as_str()) {
        return Ok(disk);
    }
    if disk.exists() {
        say(&format!("{name}: {} is a new build, so its disk starts again from it", image.display()));
    }
    wipe(lab, name);
    crate::image::execute(
        Command::new("qemu-img").args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(image).arg(&disk),
    )?;
    fs::copy(OVMF_VARS, &vars).map_err(|e| format!("{}: {e}", vars.display()))?;
    fs::write(&stamp, build).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(disk)
}

/// Which build an image is, to tell a new one: its path, size, time and inode.
fn build_of(image: &Path) -> Result<String, String> {
    let meta = fs::metadata(image).map_err(|e| format!("{}: {e}", image.display()))?;
    Ok(format!("{}\n{} {} {} {}\n", image.display(), meta.len(), meta.mtime(), meta.mtime_nsec(), meta.ino()))
}

/// The box's own disk, its firmware's variables and its USB stick, for one profile.
struct BoxDisks {
    /// Its disk, as a raw file, sparse: empty until an install writes it.
    disk: PathBuf,
    vars: PathBuf,
    /// A copy of the image it was made with, which QEMU only reads.
    stick: PathBuf,
}

/// The box's disk, its firmware's variables and its stick, kept from run to run. A new build of the
/// image starts them again, as a new box: an empty disk, new variables, and the build as its stick.
fn box_disks(lab: &Lab, profile: &str, image: &Path) -> Result<BoxDisks, String> {
    let name = format!("box-{profile}");
    let the_box = BoxDisks {
        disk: lab.state.join(format!("{name}.raw")),
        vars: lab.state.join(format!("{name}.vars.fd")),
        stick: lab.state.join(format!("{name}.stick.raw")),
    };
    let stamp = lab.state.join(format!("{name}.base"));
    let build = build_of(image)?;
    let kept = [&the_box.disk, &the_box.vars, &the_box.stick].iter().all(|file| file.exists());
    if kept && fs::read_to_string(&stamp).ok().as_deref() == Some(build.as_str()) {
        return Ok(the_box);
    }
    if the_box.disk.exists() {
        say(&format!("{} is a new build: the box's disk is emptied, and the build is its stick", image.display()));
    }
    wipe(lab, &name);
    fs::copy(image, &the_box.stick).map_err(|e| format!("{}: {e}", the_box.stick.display()))?;
    fs::File::create(&the_box.disk)
        .and_then(|disk| disk.set_len(BOX_DISK))
        .map_err(|e| format!("{}: {e}", the_box.disk.display()))?;
    fs::copy(OVMF_VARS, &the_box.vars).map_err(|e| format!("{}: {e}", the_box.vars.display()))?;
    fs::write(&stamp, build).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(the_box)
}

/// Whether the box's disk holds an install: a `/var` partition, as the installer writes.
fn holds_install(disk: &Path) -> Result<bool, String> {
    let mut first = vec![0u8; 34 * 512];
    fs::File::open(disk)
        .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut first))
        .map_err(|e| format!("{}: {e}", disk.display()))?;
    Ok(crate::layout::holds_install(&first))
}

/// Deletes a machine's disk, with its firmware's variables (and the box's stick), so it is made
/// again. A box's disk from before it had a stick, a layer over the image, goes too.
fn wipe(lab: &Lab, name: &str) {
    for suffix in ["qcow2", "raw", "stick.raw", "vars.fd", "base"] {
        let _ = fs::remove_file(lab.state.join(format!("{name}.{suffix}")));
    }
}

/// Puts another command line in the running lab's plan for one machine, which the lab starts it
/// with when `lab reset` lets it start again.
fn replan(lab: &Lab, name: &str, argv: Vec<String>) -> Result<(), String> {
    let file = lab.run.join("plan.json");
    let text = fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut plan: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    for machine in plan["machines"].as_array_mut().into_iter().flatten() {
        if machine["name"] == name {
            machine["argv"] = serde_json::json!(argv);
        }
    }
    fs::write(&file, serde_json::to_string_pretty(&plan).expect("JSON")).map_err(|e| format!("{}: {e}", file.display()))
}

/// What every machine has: KVM on q35, UEFI with its own variables, entropy, its QMP socket, and
/// nothing QEMU would add by itself. Its disks are its own.
fn machine(lab: &Lab, name: &str, uuid: &str, memory: &str, vars: &Path) -> Vec<String> {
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
        "-device".into(),
        "virtio-rng-pci".into(),
        "-qmp".into(),
        format!("unix:{},server=on,wait=off", lab.socket(&format!("{name}.qmp")).display()),
    ]);
    argv
}

/// The box: its own disk, a virtio disk; its USB stick on an xHCI controller, read-only, plugged in
/// when `stick_in` says (`lab stick` plugs and pulls it later, and the image behind it stays); two
/// virtio-net NICs, each behind a PCIe root port of its own, so port 1 (the WAN side, on `port1`)
/// comes before port 2 (the LAN, on `port2`) in PCI order. Its serial console, which gets systemd's
/// messages, is logged and can be attached to on a socket. Its screen, a plain VGA display with the
/// PS/2 keyboard q35 has, is served over SPICE, for `lab screen` and QMP's `screendump`.
fn box_qemu(lab: &Lab, the_box: &BoxDisks, stick_in: bool) -> Vec<String> {
    let mut argv = machine(lab, "box", BOX_UUID, "2048", &the_box.vars);
    argv.extend([
        "-drive".into(),
        format!("if=virtio,format=raw,discard=unmap,file={}", the_box.disk.display()),
        "-device".into(),
        "qemu-xhci,id=xhci".into(),
        "-blockdev".into(),
        format!(
            "driver=raw,node-name={STICK_IMAGE},read-only=on,file.driver=file,file.filename={}",
            the_box.stick.display()
        ),
    ]);
    if stick_in {
        argv.extend(["-device".into(), format!("usb-storage,id={STICK},bus=xhci.0,drive={STICK_IMAGE},removable=on")]);
    }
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
    // A spare root port, empty, for the cable to the Wi-Fi lab's medium, which `lab wifi radio` plugs in
    // once the HAL has numbered the ports (`lab/radio.rs`).
    argv.extend([
        "-device".into(),
        format!("pcie-root-port,id={},chassis=3,bus=pcie.0,addr=0x12", radio::AIR_ROOT_PORT),
    ]);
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
        // Plymouth, which never quits, takes what is written to the kernel's console for its boot
        // log: systemd's status lines would never reach the serial console.
        // `plymouth.nolog` leaves them there; the UKI's stub adds it to the kernel command line
        // from the firmware's SMBIOS (Secure Boot is off), so the image stays as built.
        "-smbios".into(),
        "type=11,value=io.systemd.stub.kernel-cmdline-extra=plymouth.nolog".into(),
    ]);
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIPPED_BOX: BoxImage = BoxImage { pi: false, profile: SHIPPED };
    const PI_DEBUG: BoxImage = BoxImage { pi: true, profile: DEBUG };
    const PI_SHIPPED: BoxImage = BoxImage { pi: true, profile: SHIPPED };

    #[test]
    fn with_the_lab_down_reset_empties_the_debug_box_unless_another_is_named() {
        assert_eq!(reset_box(None, None), Ok(BoxImage::DEBUG));
        assert_eq!(reset_box(None, Some(SHIPPED_BOX)), Ok(SHIPPED_BOX));
        assert_eq!(reset_box(None, Some(PI_DEBUG)), Ok(PI_DEBUG));
    }

    #[test]
    fn with_the_lab_up_reset_resets_the_box_that_runs() {
        assert_eq!(reset_box(Some("debug"), None), Ok(BoxImage::DEBUG));
        assert_eq!(reset_box(Some("shipped"), None), Ok(SHIPPED_BOX));
        assert_eq!(reset_box(Some("shipped"), Some(SHIPPED_BOX)), Ok(SHIPPED_BOX));
        assert_eq!(reset_box(Some("pi-debug"), None), Ok(PI_DEBUG));
        assert_eq!(reset_box(Some("pi-shipped"), Some(PI_SHIPPED)), Ok(PI_SHIPPED));
    }

    #[test]
    fn reset_refuses_to_name_another_image_than_the_one_that_runs() {
        assert_eq!(
            reset_box(Some("debug"), Some(SHIPPED_BOX)),
            Err("the lab runs the debug image; `cargo xtask lab reset` resets it".into())
        );
        assert_eq!(
            reset_box(Some("pi-shipped"), Some(BoxImage::DEBUG)),
            Err("the lab runs the shipped Pi image; `cargo xtask lab reset --pi --shipped` resets it".into())
        );
        assert!(reset_box(Some(""), None).is_err());
    }

    #[test]
    fn the_box_is_named_by_pi_and_shipped_in_any_order_each_once() {
        assert_eq!(BoxImage::named(&[]), Some(BoxImage::DEBUG));
        assert_eq!(BoxImage::named(&["--shipped"]), Some(SHIPPED_BOX));
        assert_eq!(BoxImage::named(&["--pi"]), Some(PI_DEBUG));
        assert_eq!(BoxImage::named(&["--pi", "--shipped"]), Some(PI_SHIPPED));
        assert_eq!(BoxImage::named(&["--shipped", "--pi"]), Some(PI_SHIPPED));
        assert_eq!(BoxImage::named(&["--pi", "--pi"]), None);
        assert_eq!(BoxImage::named(&["--debug"]), None);
    }

    #[test]
    fn the_running_box_is_read_back_as_lab_up_wrote_it() {
        for the_box in [BoxImage::DEBUG, SHIPPED_BOX, PI_DEBUG, PI_SHIPPED] {
            assert_eq!(BoxImage::parse(&the_box.tag()), Some(the_box));
        }
        assert_eq!(PI_SHIPPED.tag(), "pi-shipped");
        assert_eq!(BoxImage::parse("pi-"), None);
    }

    #[test]
    fn a_missing_image_says_what_builds_it() {
        assert_eq!(BoxImage::DEBUG.missing(), "there is no debug image yet: `cargo xtask image --debug` builds it");
        assert_eq!(PI_SHIPPED.missing(), "there is no shipped Pi image yet: `cargo xtask image --pi` builds it");
    }

    #[test]
    fn the_lab_names_the_shipped_image_and_the_image_build_the_debug_one() {
        assert_eq!((lab_flag(DEBUG), lab_flag(SHIPPED)), ("", " --shipped"));
        assert_eq!((image_flag(DEBUG), image_flag(SHIPPED)), (" --debug", ""));
    }

    #[test]
    fn a_process_runs_its_program_from_the_moment_systemd_run_starts_it_in_its_scope() {
        assert!(runs("pasta", "pasta"));
        assert!(runs("qemu-system-x86", "qemu-system-x86_64"));
        assert!(runs("systemd-run", "pasta"), "the scope isn't made yet");
        assert!(runs("systemd-run", "remote-viewer"));
        assert!(!runs("bash", "pasta"), "the process ID went to another program");
        assert!(!runs("remote-viewer", "pasta"));
    }

    #[test]
    fn a_lab_process_runs_in_a_user_scope_of_its_own_that_goes_once_it_ends() {
        let args = scope_args(std::ffi::OsStr::new("/usr/bin/qemu-system-x86_64"));

        assert_eq!(
            args,
            ["--user", "--scope", "--quiet", "--collect", "--description=Wrenway lab: qemu-system-x86_64", "--"]
        );
    }
}
