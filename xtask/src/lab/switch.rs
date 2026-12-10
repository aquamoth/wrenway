//! `lab switch in|out|reset`: an OpenWrt switch between the box's LAN port and the client. OpenWrt
//! 25.12.6's switch build, as its first boot lays it out, in a VM of its own in the lab's namespace.
//!
//! OpenWrt's switch build (the `realtek` target) is MIPS, so the switch is its x86-64 build made
//! into it by OpenWrt's ImageBuilder (its container, pinned by digest): without the router packages
//! the switch build hasn't got (no DHCP server, no router advertisements, no PPP), with LuCI over
//! HTTP and HTTPS, and with `lab/switch/files/` laid over it, whose `/etc/board.d/02_network` names
//! the NICs `lan1` to `lan4` and puts them in the bridge `switch`, so `config_generate` writes the
//! switch build's first-boot `network`. The disk is built once per change to those inputs
//! (`target/lab/switch-<hash>.raw`), and the switch runs on a copy-on-write layer over it
//! (`switch.qcow2`), kept while it is off, as a switch keeps its settings; `lab switch reset`
//! starts the layer again, as a factory reset does.
//!
//! In the namespace, each of its ports is a tap (`swlan1` to `swlan4`). `lan4`, its uplink, is
//! cabled into the box's LAN port (the client's port, `port2`), and `lan1` to `lan3` each into a
//! bridge of its own (`swport1` to `swport3`), where the client's cable goes while the switch is
//! in. Its QEMU runs in the lab's namespaces, entered with `nsenter`, so it goes with the lab.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use super::{Lab, alive, cables, detach, gone, namespace, qmp, say, tail};

/// OpenWrt's ImageBuilder for x86-64, as its container: pinned by digest, so a rebuild of the tag
/// upstream changes nothing here. It downloads its packages from OpenWrt, which signs them.
const IMAGEBUILDER: &str = "docker.io/openwrt/imagebuilder:x86-64-25.12.6@sha256:b7cc4a580367f48436f4b2c00ef4aa8f8a0024d63ffc8248900ffa4b960761b4";

/// What the switch build has that the x86-64 build hasn't, and what it hasn't that the x86-64 build
/// has: LuCI over HTTP and HTTPS (uhttpd, rpcd), and no DHCP server, router advertisements or PPP.
/// LuCI's page for PPP (`luci-proto-ppp`) stays, as LuCI needs it, without PPP itself.
const PACKAGES: &str = "luci luci-ssl -dnsmasq -odhcpd-ipv6only -ppp -ppp-mod-pppoe";

/// The image the ImageBuilder makes that the switch boots: squashfs, so `firstboot` resets it as
/// on a switch, and booted by GRUB from the BIOS.
const BUILT: &str = "openwrt-25.12.6-x86-64-generic-squashfs-combined.img.gz";

/// Its SMBIOS UUID, next to the box's and the client's.
const UUID: &str = "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c03";

/// Its four ports, `lan1` to `lan4`: their taps in the namespace and their hardware addresses.
/// The bridge, `switch`, has `lan1`'s (`lab/switch/files/etc/board.d/02_network`).
const PORTS: [u8; 4] = [1, 2, 3, 4];
const MAC_PREFIX: &str = "52:54:00:00:03";

/// Its uplink, `lan4`: cabled into the box's LAN port while the switch is in.
pub const UPLINK_PORT: u8 = 4;
pub const UPLINK: &str = "swlan4";

/// The port the client's cable goes into while the switch is in.
const CLIENT_PORT: u8 = 1;

/// How long it may take to boot until its ports forward.
const BOOT: Duration = Duration::from_secs(90);

fn tap(port: u8) -> String {
    format!("swlan{port}")
}

/// The bridge port `port`'s cable leads to, for any port but the uplink.
fn bridge(port: u8) -> String {
    format!("swport{port}")
}

/// `lab switch in|out|reset`.
pub fn run(lab: &Lab, action: &str) -> Result<(), String> {
    match action {
        "in" => plug_in(lab),
        "out" => take_out(lab),
        "reset" => reset(lab),
        _ => unreachable!("the command line is checked"),
    }
}

/// Boots the switch if it isn't running, then cables it in: its uplink into the box's port the
/// client's cable is in, and the client's cable into its `lan1`. Both see their carriers drop
/// and come back, as when a person recables them, so the client asks for an address again, now
/// through the switch.
fn plug_in(lab: &Lab) -> Result<(), String> {
    let inside = lab.inside().ok_or("the lab isn't up; `cargo xtask lab up` starts it")?;
    if let Ok(port) = cables::bridge_of(inside, UPLINK) {
        if !running(lab) {
            start(lab, inside)?;
            settle(lab, port)?;
        }
        say(&format!("the switch is in already, its lan4 in the box's port {port}"));
        return Ok(());
    }
    if !running(lab) {
        start(lab, inside)?;
    }
    let port = cables::bridge_of(inside, namespace::CLIENT_CABLE)?;
    let pulled = cables::pulled(lab).contains(&port);
    cables::client_link(lab, false)?;
    if !pulled {
        cables::box_link(lab, port, false)?;
    }
    cables::in_namespace(inside, &["link", "set", UPLINK, "master", &format!("port{port}")])?;
    cables::in_namespace(inside, &["link", "set", namespace::CLIENT_CABLE, "master", &bridge(CLIENT_PORT)])?;
    thread::sleep(cables::OUT);
    settle(lab, port)?;
    if !pulled {
        cables::box_link(lab, port, true)?;
    }
    cables::client_link(lab, true)?;
    say(&format!("the switch is in: its lan4 in the box's port {port}, and the client's cable in its lan1"));
    if pulled {
        say(&format!("port {port}'s cable is still pulled; `cargo xtask lab cable {port} up` plugs it in"));
    }
    say(&format!(
        "its console: `socat -,rawer,escape=0x1d UNIX-CONNECT:{}` (Ctrl-] leaves it)",
        lab.socket("switch.console").display()
    ));
    Ok(())
}

/// Gives the switch's ports the carriers their cables give them: `lan1` (the client's) and `lan4`
/// (the uplink, unless the box's port has its cable pulled) up, the others, with no cable, down.
fn settle(lab: &Lab, uplink_in: u8) -> Result<(), String> {
    let pulled = cables::pulled(lab).contains(&uplink_in);
    for port in PORTS {
        let up = port == CLIENT_PORT || (port == UPLINK_PORT && !pulled);
        port_link(lab, port, up)?;
    }
    Ok(())
}

/// Takes the switch out: the client's cable back into the box's port the uplink was in, and the
/// switch off.
fn take_out(lab: &Lab) -> Result<(), String> {
    let inside = lab.inside().ok_or("the lab isn't up; `cargo xtask lab up` starts it")?;
    match cables::bridge_of(inside, UPLINK) {
        Ok(port) => {
            let pulled = cables::pulled(lab).contains(&port);
            cables::client_link(lab, false)?;
            if !pulled {
                cables::box_link(lab, port, false)?;
            }
            cables::in_namespace(inside, &["link", "set", UPLINK, "nomaster"])?;
            cables::in_namespace(inside, &["link", "set", namespace::CLIENT_CABLE, "master", &format!("port{port}")])?;
            thread::sleep(cables::OUT);
            if !pulled {
                cables::box_link(lab, port, true)?;
            }
            cables::client_link(lab, !pulled)?;
            say(&format!("the switch is out, and the client's cable in the box's port {port} again"));
        }
        Err(_) => say("the switch isn't in"),
    }
    if stop(lab) {
        say("the switch is off; `cargo xtask lab switch in` boots it with its settings as it left them");
    }
    Ok(())
}

/// The switch at its first boot again, as after a factory reset: its layer starts again from its
/// image. A switch that runs is switched off for it and on again, its cables as they were.
fn reset(lab: &Lab) -> Result<(), String> {
    let Some(inside) = lab.inside().filter(|_| running(lab)) else {
        fs::create_dir_all(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?;
        wipe(lab);
        say("the switch's disk is as new: `cargo xtask lab switch in` boots it at its first boot");
        return Ok(());
    };
    let uplink = cables::bridge_of(inside, UPLINK).ok();
    let pulled = cables::pulled(lab);
    // Its carriers go with it: the client's on lan1, and the box's port its uplink is in.
    let client_behind = cables::bridge_of(inside, namespace::CLIENT_CABLE).is_err();
    if client_behind {
        cables::client_link(lab, false)?;
    }
    if let Some(port) = uplink.filter(|port| !pulled.contains(port)) {
        cables::box_link(lab, port, false)?;
    }
    say("switching the switch off");
    stop(lab);
    wipe(lab);
    start(lab, inside)?;
    if let Some(port) = uplink {
        settle(lab, port)?;
        if !pulled.contains(&port) {
            cables::box_link(lab, port, true)?;
        }
    }
    if client_behind {
        cables::client_link(lab, true)?;
    }
    say("the switch is at its first boot again");
    Ok(())
}

/// Whether the switch's QEMU runs: its QMP answers.
fn running(lab: &Lab) -> bool {
    qmp::execute(&lab.socket("switch.qmp"), "query-status").is_ok()
}

/// Switches the switch off, if it runs: QEMU's quit, as a plug pulled. Waits until its QEMU is
/// gone, so its taps are free for the next. Whether it ran.
pub fn stop(lab: &Lab) -> bool {
    let qmp = lab.socket("switch.qmp");
    if qmp::execute(&qmp, "quit").is_err() {
        return false;
    }
    // nsenter, which waits for its QEMU.
    if let Some(pid) = alive(&lab.run.join("switch.pid"), "nsenter") {
        gone(pid, Duration::from_secs(10));
    }
    for file in ["switch.qmp", "switch.console", "switch.pid"] {
        let _ = fs::remove_file(lab.socket(file));
    }
    true
}

/// Plugs or pulls the cable of the switch's port `port`, as the switch sees it: QMP's `set_link`
/// on its NIC.
pub fn port_link(lab: &Lab, port: u8, up: bool) -> Result<(), String> {
    qmp::execute_with(&lab.socket("switch.qmp"), "set_link", json!({ "name": format!("lan{port}"), "up": up }))
        .map(|_| ())
        .map_err(|e| format!("the switch isn't answering ({e})"))
}

/// Boots the switch in the lab's namespaces, with its disk as it is (built and made first if it
/// isn't there), and waits until its ports forward. Every port has its carrier until [`settle`].
fn start(lab: &Lab, inside: u32) -> Result<(), String> {
    let disk = disk(lab)?;
    wire(inside)?;
    let serial = lab.state.join("switch-serial.log");
    let _ = fs::remove_file(&serial);
    say("booting the switch");
    let mut qemu = Command::new("nsenter");
    qemu.arg(format!("--target={inside}"))
        .args(["--user", "--net", "--pid", "--preserve-credentials", "--"])
        .args(qemu_argv(lab, &disk));
    let log = lab.state.join("switch-qemu.log");
    let pid = detach(&mut qemu, &log)?;
    let pid_file = lab.run.join("switch.pid");
    fs::write(&pid_file, pid.to_string()).map_err(|e| format!("{}: {e}", pid_file.display()))?;
    let started = Instant::now();
    while !running(lab) {
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!("the switch's QEMU didn't start:\n{}", tail(&log, 10)));
        }
        thread::sleep(Duration::from_millis(250));
    }
    // Its ports forward once netifd has made the bridge, as the kernel says on the console.
    let forwarding =
        |text: &str| PORTS.iter().all(|port| text.contains(&format!("(lan{port}) entered forwarding state")));
    while !fs::read_to_string(&serial).is_ok_and(|text| forwarding(&text)) {
        if !running(lab) {
            return Err(format!("the switch stopped while booting:\n{}", tail(&log, 10)));
        }
        if started.elapsed() > BOOT {
            return Err(format!(
                "the switch's ports didn't forward within {} seconds; see {}",
                BOOT.as_secs(),
                serial.display()
            ));
        }
        thread::sleep(Duration::from_millis(500));
    }
    say("the switch is up");
    Ok(())
}

/// Its taps, and a bridge for each port but the uplink, unless they are there already.
fn wire(inside: u32) -> Result<(), String> {
    for port in PORTS {
        let tap = tap(port);
        if cables::in_namespace(inside, &["link", "show", "dev", &tap]).is_err() {
            cables::in_namespace(inside, &["tuntap", "add", &tap, "mode", "tap"])?;
            cables::in_namespace(inside, &["link", "set", &tap, "up"])?;
        }
        if port == UPLINK_PORT {
            continue;
        }
        let bridge = bridge(port);
        if cables::in_namespace(inside, &["link", "show", "dev", &bridge]).is_err() {
            cables::in_namespace(inside, &["link", "add", &bridge, "type", "bridge"])?;
            cables::in_namespace(inside, &["link", "set", &tap, "master", &bridge])?;
            cables::in_namespace(inside, &["link", "set", &bridge, "up"])?;
        }
    }
    Ok(())
}

/// The switch's QEMU: q35 booted by SeaBIOS, as a PC with OpenWrt's x86-64 image; its disk on
/// SATA; its four ports virtio-net NICs in PCI slots 0x10 to 0x13, as `02_network` finds them by
/// their paths, with nothing else on virtio; its serial console logged and on a socket.
fn qemu_argv(lab: &Lab, disk: &Path) -> Vec<String> {
    let mut argv: Vec<String> = [
        "qemu-system-x86_64",
        "-name",
        "switch",
        "-uuid",
        UUID,
        "-machine",
        "q35,accel=kvm",
        "-cpu",
        "host",
        "-smp",
        "1",
        "-m",
        "256",
        "-nodefaults",
        "-display",
        "none",
    ]
    .map(String::from)
    .into();
    argv.extend([
        "-drive".into(),
        format!("if=none,id=disk,format=qcow2,discard=unmap,file={}", disk.display()),
        "-device".into(),
        "ide-hd,drive=disk,bus=ide.0".into(),
    ]);
    for port in PORTS {
        argv.extend([
            "-netdev".into(),
            format!("tap,id=net{port},ifname={},script=no,downscript=no", tap(port)),
            "-device".into(),
            format!(
                "virtio-net-pci,id=lan{port},netdev=net{port},addr=0x{:x},mac={MAC_PREFIX}:{port:02x}",
                0x0f + port
            ),
        ]);
    }
    argv.extend([
        "-chardev".into(),
        format!(
            "socket,id=console,path={},server=on,wait=off,logfile={}",
            lab.socket("switch.console").display(),
            lab.state.join("switch-serial.log").display()
        ),
        "-serial".into(),
        "chardev:console".into(),
        "-qmp".into(),
        format!("unix:{},server=on,wait=off", lab.socket("switch.qmp").display()),
    ]);
    argv
}

/// The switch's disk: a copy-on-write layer over its image, kept while it is off. A new image starts
/// it again.
fn disk(lab: &Lab) -> Result<PathBuf, String> {
    let image = image(lab)?;
    let disk = lab.state.join("switch.qcow2");
    let stamp = lab.state.join("switch.base");
    let base = image.display().to_string();
    if disk.exists() && fs::read_to_string(&stamp).ok().as_deref() == Some(base.as_str()) {
        return Ok(disk);
    }
    if disk.exists() {
        say("the switch's image is a new build, so its disk starts again from it");
    }
    wipe(lab);
    crate::image::execute(
        Command::new("qemu-img").args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(&image).arg(&disk),
    )?;
    fs::write(&stamp, base).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(disk)
}

/// Deletes the switch's layer, so the next boot is its first.
fn wipe(lab: &Lab) {
    for file in ["switch.qcow2", "switch.base"] {
        let _ = fs::remove_file(lab.state.join(file));
    }
}

/// The switch's image, built by OpenWrt's ImageBuilder the first time and after any change to its
/// inputs, named by their hash. Older builds are deleted.
fn image(lab: &Lab) -> Result<PathBuf, String> {
    let files = lab.root.join("lab/switch/files");
    let hash = inputs_hash(&files)?;
    let raw = lab.state.join(format!("switch-{hash}.raw"));
    if raw.exists() {
        return Ok(raw);
    }
    say("building the switch's image with OpenWrt's ImageBuilder (once per change to lab/switch/; a minute or two)");
    fs::create_dir_all(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?;
    let out = lab.state.join("switch-build");
    crate::image::remove(&out)?;
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let log = lab.state.join("switch-build.log");
    let log_file = fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = log_file.try_clone().map_err(|e| format!("{}: {e}", log.display()))?;
    // The ImageBuilder runs as its user `buildbot` (1000), which this user is in the container.
    let built = Command::new("podman")
        .args(["run", "--rm", "--userns=keep-id:uid=1000,gid=1000"])
        .arg(format!("--volume={}:/files:ro", files.display()))
        .arg(format!("--volume={}:/out", out.display()))
        .arg(IMAGEBUILDER)
        .args(["make", "image", "PROFILE=generic", "FILES=/files", "BIN_DIR=/out"])
        .arg(format!("PACKAGES={PACKAGES}"))
        .stdin(Stdio::null())
        .stdout(log_file)
        .stderr(err)
        .status()
        .map_err(|e| format!("can't run podman: {e}"))?;
    if !built.success() {
        return Err(format!(
            "building the switch's image failed ({built}); the first build needs the internet, for OpenWrt's ImageBuilder and packages:\n{}",
            tail(&log, 15)
        ));
    }
    let partial = raw.with_extension("partial");
    let to = fs::File::create(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    let unzipped = Command::new("gunzip")
        .arg("--stdout")
        .arg(out.join(BUILT))
        .stdout(to)
        .status()
        .map_err(|e| format!("can't run gunzip: {e}"))?;
    // 2 is a warning: OpenWrt's images may have bytes after their gzip stream.
    if !matches!(unzipped.code(), Some(0 | 2)) {
        return Err(format!("gunzip of {} failed ({unzipped})", out.join(BUILT).display()));
    }
    fs::rename(&partial, &raw).map_err(|e| format!("{}: {e}", raw.display()))?;
    crate::image::remove(&out)?;
    for entry in fs::read_dir(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("switch-") && name.ends_with(".raw") && entry.path() != raw {
            let _ = fs::remove_file(entry.path());
        }
    }
    say(&format!("the switch's image is {}", raw.display()));
    Ok(raw)
}

/// The hash of what the switch's image is made of: the ImageBuilder, the packages, and every file
/// laid over it, by its path and contents. Its first 8 bytes, in hex.
fn inputs_hash(files: &Path) -> Result<String, String> {
    let mut inputs = Vec::new();
    for part in [IMAGEBUILDER, PACKAGES, BUILT] {
        inputs.extend_from_slice(part.as_bytes());
        inputs.push(0);
    }
    for file in files_in(files)? {
        let relative = file.strip_prefix(files).expect("under it");
        inputs.extend_from_slice(relative.to_string_lossy().as_bytes());
        inputs.push(0);
        inputs.extend(fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?);
        inputs.push(0);
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, &inputs);
    Ok(digest.as_ref()[..8].iter().map(|b| format!("{b:02x}")).collect())
}

/// Every file under `dir`, in order.
fn files_in(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .map(|entry| entry.map(|e| e.path()).map_err(|e| format!("{}: {e}", dir.display())))
        .collect::<Result<_, _>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files.extend(files_in(&path)?);
        } else {
            files.push(path);
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_ports_are_in_the_slots_and_with_the_addresses_its_board_names() {
        let lab = Lab { root: PathBuf::from("/r"), state: PathBuf::from("/s"), run: PathBuf::from("/run") };
        let argv = qemu_argv(&lab, Path::new("/s/switch.qcow2")).join(" ");
        assert!(argv.contains("virtio-net-pci,id=lan1,netdev=net1,addr=0x10,mac=52:54:00:00:03:01"));
        assert!(argv.contains("virtio-net-pci,id=lan4,netdev=net4,addr=0x13,mac=52:54:00:00:03:04"));
        assert_eq!(argv.matches("virtio").count(), 4, "only its ports are on virtio, so they are virtio0 to virtio3");
        let board = include_str!("../../../lab/switch/files/etc/board.d/02_network");
        for port in PORTS {
            let slot = 0x0f + port;
            let path = format!("lan{port} pci0000:00/0000:00:{slot:02x}.0/virtio{}", port - 1);
            assert!(board.contains(&path), "02_network names {path}");
        }
        assert!(board.contains(&format!("ucidef_set_bridge_mac {MAC_PREFIX}:01")));
    }

    #[test]
    fn its_inputs_hash_changes_with_its_files() {
        let dir = std::env::temp_dir().join(format!("wrenway-switch-hash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("etc/board.d")).unwrap();
        fs::write(dir.join("etc/board.d/02_network"), "a").unwrap();
        let first = inputs_hash(&dir).unwrap();
        assert_eq!(first, inputs_hash(&dir).unwrap());
        fs::write(dir.join("etc/board.d/02_network"), "b").unwrap();
        assert_ne!(first, inputs_hash(&dir).unwrap());
        fs::remove_dir_all(&dir).unwrap();
    }
}
