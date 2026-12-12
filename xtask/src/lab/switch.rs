//! The lab's OpenWrt switches, as machines: OpenWrt 25.12.6's switch build, as its first boot lays
//! it out, each in a VM of its own in the lab's namespace. Switch 1 goes between the box's LAN port
//! and the client, and switch 2 behind switch 1 (`lab/chain.rs` cables them).
//!
//! OpenWrt's switch build (the `realtek` target) is MIPS, so a switch is its x86-64 build made
//! into it by OpenWrt's ImageBuilder (its container, pinned by digest): without the router packages
//! the switch build hasn't got (no DHCP server, no router advertisements, no PPP), with LuCI over
//! HTTP and HTTPS, and with `lab/switch/files/` laid over it, whose `/etc/board.d/02_network` names
//! the NICs `lan1` to `lan4` and puts them in the bridge `switch`, so `config_generate` writes the
//! switch build's first-boot `network`. The image is built once per change to those inputs
//! (`target/lab/switch-<hash>.raw`), both switches boot it, and each runs on a copy-on-write layer
//! over it of its own (`switch.qcow2`, `switch2.qcow2`), kept while it is off, as a switch keeps its
//! settings; `lab switch reset` starts the layer again, as a factory reset does.
//!
//! In the namespace, each of a switch's ports is a tap (`swlan1` to `swlan4` for switch 1,
//! `sw2lan1` to `sw2lan4` for switch 2). `lan4` is its uplink, and `lan1` to `lan3` are each cabled
//! into a bridge of their own (`swport1` to `swport3`, `sw2port1` to `sw2port3`), where whatever is
//! cabled into that port goes. Its QEMU runs in the lab's namespaces, entered with `nsenter`, so it
//! goes with the lab.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use super::{Lab, alive, cables, detach, gone, qmp, say, tail};

/// OpenWrt's ImageBuilder for x86-64, as its container: pinned by digest, so a rebuild of the tag
/// upstream changes nothing here. It downloads its packages from OpenWrt, which signs them.
const IMAGEBUILDER: &str = "docker.io/openwrt/imagebuilder:x86-64-25.12.6@sha256:b7cc4a580367f48436f4b2c00ef4aa8f8a0024d63ffc8248900ffa4b960761b4";

/// What the switch build has that the x86-64 build hasn't, and what it hasn't that the x86-64 build
/// has: LuCI over HTTP and HTTPS (uhttpd, rpcd), and no DHCP server, router advertisements or PPP.
/// LuCI's page for PPP (`luci-proto-ppp`) stays, as LuCI needs it, without PPP itself.
const PACKAGES: &str = "luci luci-ssl -dnsmasq -odhcpd-ipv6only -ppp -ppp-mod-pppoe";

/// The image the ImageBuilder makes that the switches boot: squashfs, so `firstboot` resets it as
/// on a switch, and booted by GRUB from the BIOS.
const BUILT: &str = "openwrt-25.12.6-x86-64-generic-squashfs-combined.img.gz";

/// A switch's four ports, `lan1` to `lan4`.
pub const PORTS: [u8; 4] = [1, 2, 3, 4];

/// Its uplink, `lan4`: cabled into the box's LAN port (switch 1) or switch 1's `lan2` (switch 2).
pub const UPLINK_PORT: u8 = 4;
/// Switch 1's uplink and switch 2's, as taps.
pub const UPLINK: &str = "swlan4";
pub const UPLINK2: &str = "sw2lan4";

/// How long it may take to boot until its ports forward.
const BOOT: Duration = Duration::from_secs(90);

/// One of the lab's two switches.
#[derive(Debug, PartialEq, Eq)]
pub struct Switch {
    /// 1 or 2, as the command line names it.
    pub number: u8,
    /// Its files and sockets: `switch.qmp`, `switch-serial.log`, `switch.qcow2`, …
    name: &'static str,
    /// What its taps and bridges are named after: `swlan1`, `swport1`, …
    short: &'static str,
    /// Its ports' hardware addresses, `<prefix>:01` to `:04`. Its bridge has `lan1`'s.
    mac_prefix: &'static str,
    /// Its SMBIOS UUID, next to the box's and the clients'.
    uuid: &'static str,
}

pub const ONE: Switch = Switch {
    number: 1,
    name: "switch",
    short: "sw",
    mac_prefix: "52:54:00:00:03",
    uuid: "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c03",
};

pub const TWO: Switch = Switch {
    number: 2,
    name: "switch2",
    short: "sw2",
    mac_prefix: "52:54:00:00:04",
    uuid: "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c05",
};

impl Switch {
    /// The switch the command line names, 1 or 2.
    pub fn numbered(number: u8) -> Option<&'static Switch> {
        [&ONE, &TWO].into_iter().find(|s| s.number == number)
    }

    /// What messages call it.
    pub fn what(&self) -> String {
        format!("switch {}", self.number)
    }

    /// The tap of its port `port`.
    pub fn tap(&self, port: u8) -> String {
        format!("{}lan{port}", self.short)
    }

    /// The bridge port `port`'s cable leads to, for any port but the uplink.
    pub fn bridge(&self, port: u8) -> String {
        format!("{}port{port}", self.short)
    }

    /// Its taps, `lan1` to `lan4`.
    pub fn taps(&self) -> Vec<String> {
        PORTS.iter().map(|&port| self.tap(port)).collect()
    }

    /// One of its files or sockets: `switch.qmp`, `switch2-serial.log`.
    pub fn file(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.name)
    }

    /// How to reach its serial console.
    pub fn console(&self, lab: &Lab) -> String {
        format!(
            "{}'s console: `socat -,rawer,escape=0x1d UNIX-CONNECT:{}` (Ctrl-] leaves it)",
            self.what(),
            lab.socket(&self.file(".console")).display()
        )
    }
}

/// Whether the switch's QEMU runs: its QMP answers.
pub fn running(lab: &Lab, switch: &Switch) -> bool {
    qmp::execute(&lab.socket(&switch.file(".qmp")), "query-status").is_ok()
}

/// Switches the switch off, if it runs: QEMU's quit, as a plug pulled. Waits until its QEMU is
/// gone, so its taps are free for the next. Whether it ran.
pub fn stop(lab: &Lab, switch: &Switch) -> bool {
    let qmp = lab.socket(&switch.file(".qmp"));
    if qmp::execute(&qmp, "quit").is_err() {
        return false;
    }
    // nsenter, which waits for its QEMU.
    if let Some(pid) = alive(&lab.run.join(switch.file(".pid")), "nsenter") {
        gone(pid, Duration::from_secs(10));
    }
    for suffix in [".qmp", ".console", ".pid"] {
        let _ = fs::remove_file(lab.socket(&switch.file(suffix)));
    }
    true
}

/// Plugs or pulls the cable of the switch's port `port`, as the switch sees it: QMP's `set_link`
/// on its NIC.
pub fn port_link(lab: &Lab, switch: &Switch, port: u8, up: bool) -> Result<(), String> {
    qmp::execute_with(&lab.socket(&switch.file(".qmp")), "set_link", json!({ "name": format!("lan{port}"), "up": up }))
        .map(|_| ())
        .map_err(|e| format!("{} isn't answering ({e})", switch.what()))
}

/// Boots the switch in the lab's namespaces, with its disk as it is (built and made first if it
/// isn't there), and waits until its ports forward. Every port has its carrier until the lab gives
/// them the ones their cables give them (`cables::recable`, `cables::settle`).
pub fn start(lab: &Lab, switch: &Switch, inside: u32) -> Result<(), String> {
    let disk = disk(lab, switch)?;
    wire(switch, inside)?;
    let serial = lab.state.join(switch.file("-serial.log"));
    let _ = fs::remove_file(&serial);
    say(&format!("booting {}", switch.what()));
    let mut qemu = Command::new("nsenter");
    qemu.arg(format!("--target={inside}"))
        .args(["--user", "--net", "--pid", "--preserve-credentials", "--"])
        .args(qemu_argv(lab, switch, &disk));
    let log = lab.state.join(switch.file("-qemu.log"));
    let pid = detach(&mut qemu, &log)?;
    let pid_file = lab.run.join(switch.file(".pid"));
    fs::write(&pid_file, pid.to_string()).map_err(|e| format!("{}: {e}", pid_file.display()))?;
    let started = Instant::now();
    while !running(lab, switch) {
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!("{}'s QEMU didn't start:\n{}", switch.what(), tail(&log, 10)));
        }
        thread::sleep(Duration::from_millis(250));
    }
    // Its ports forward once netifd has made the bridge, as the kernel says on the console.
    let forwarding =
        |text: &str| PORTS.iter().all(|port| text.contains(&format!("(lan{port}) entered forwarding state")));
    while !fs::read_to_string(&serial).is_ok_and(|text| forwarding(&text)) {
        if !running(lab, switch) {
            return Err(format!("{} stopped while booting:\n{}", switch.what(), tail(&log, 10)));
        }
        if started.elapsed() > BOOT {
            return Err(format!(
                "{}'s ports didn't forward within {} seconds; see {}",
                switch.what(),
                BOOT.as_secs(),
                serial.display()
            ));
        }
        thread::sleep(Duration::from_millis(500));
    }
    say(&format!("{} is up", switch.what()));
    Ok(())
}

/// Its taps, and a bridge for each port but the uplink, unless they are there already.
fn wire(switch: &Switch, inside: u32) -> Result<(), String> {
    for port in PORTS {
        let tap = switch.tap(port);
        if cables::in_namespace(inside, &["link", "show", "dev", &tap]).is_err() {
            cables::in_namespace(inside, &["tuntap", "add", &tap, "mode", "tap"])?;
            cables::in_namespace(inside, &["link", "set", &tap, "up"])?;
        }
        if port == UPLINK_PORT {
            continue;
        }
        let bridge = switch.bridge(port);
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
fn qemu_argv(lab: &Lab, switch: &Switch, disk: &Path) -> Vec<String> {
    let mut argv: Vec<String> = [
        "qemu-system-x86_64",
        "-name",
        switch.name,
        "-uuid",
        switch.uuid,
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
            format!("tap,id=net{port},ifname={},script=no,downscript=no", switch.tap(port)),
            "-device".into(),
            format!(
                "virtio-net-pci,id=lan{port},netdev=net{port},addr=0x{:x},mac={}:{port:02x}",
                0x0f + port,
                switch.mac_prefix
            ),
        ]);
    }
    argv.extend([
        "-chardev".into(),
        format!(
            "socket,id=console,path={},server=on,wait=off,logfile={}",
            lab.socket(&switch.file(".console")).display(),
            lab.state.join(switch.file("-serial.log")).display()
        ),
        "-serial".into(),
        "chardev:console".into(),
        "-qmp".into(),
        format!("unix:{},server=on,wait=off", lab.socket(&switch.file(".qmp")).display()),
    ]);
    argv
}

/// The switch's disk: a copy-on-write layer over the image, kept while it is off. A new image
/// starts it again.
fn disk(lab: &Lab, switch: &Switch) -> Result<PathBuf, String> {
    let image = image(lab)?;
    let disk = lab.state.join(switch.file(".qcow2"));
    let stamp = lab.state.join(switch.file(".base"));
    let base = image.display().to_string();
    if disk.exists() && fs::read_to_string(&stamp).ok().as_deref() == Some(base.as_str()) {
        return Ok(disk);
    }
    if disk.exists() {
        say(&format!("the switches' image is a new build, so {}'s disk starts again from it", switch.what()));
    }
    wipe(lab, switch);
    crate::image::execute(
        Command::new("qemu-img").args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(&image).arg(&disk),
    )?;
    fs::write(&stamp, base).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(disk)
}

/// Deletes the switch's layer, so its next boot is its first.
pub fn wipe(lab: &Lab, switch: &Switch) {
    for suffix in [".qcow2", ".base"] {
        let _ = fs::remove_file(lab.state.join(switch.file(suffix)));
    }
}

/// The switches' image, built by OpenWrt's ImageBuilder the first time and after any change to its
/// inputs, named by their hash. Older builds are deleted.
fn image(lab: &Lab) -> Result<PathBuf, String> {
    let files = lab.root.join("lab/switch/files");
    let hash = inputs_hash(&files)?;
    let raw = lab.state.join(format!("switch-{hash}.raw"));
    if raw.exists() {
        return Ok(raw);
    }
    say("building the switches' image with OpenWrt's ImageBuilder (once per change to lab/switch/; a minute or two)");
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
            "building the switches' image failed ({built}); the first build needs the internet, for OpenWrt's ImageBuilder and packages:\n{}",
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
    say(&format!("the switches' image is {}", raw.display()));
    Ok(raw)
}

/// The hash of what the switches' image is made of: the ImageBuilder, the packages, and every file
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
        let argv = qemu_argv(&lab, &ONE, Path::new("/s/switch.qcow2")).join(" ");
        assert!(argv.contains("virtio-net-pci,id=lan1,netdev=net1,addr=0x10,mac=52:54:00:00:03:01"));
        assert!(argv.contains("virtio-net-pci,id=lan4,netdev=net4,addr=0x13,mac=52:54:00:00:03:04"));
        assert_eq!(argv.matches("virtio").count(), 4, "only its ports are on virtio, so they are virtio0 to virtio3");
        let board = include_str!("../../../lab/switch/files/etc/board.d/02_network");
        for port in PORTS {
            let slot = 0x0f + port;
            let path = format!("lan{port} pci0000:00/0000:00:{slot:02x}.0/virtio{}", port - 1);
            assert!(board.contains(&path), "02_network names {path}");
        }
        // The bridge takes lan1's address from the NIC itself, so each switch has its own.
        assert!(board.contains("/sys/devices/pci0000:00/0000:00:10.0/virtio0/net/*/address"));
        assert!(board.contains("ucidef_set_bridge_mac \"$lan1_mac\""));
        assert!(!board.contains("52:54:00"), "no switch's address is written into the image both boot");
    }

    #[test]
    fn switch_2_has_ports_sockets_and_logs_of_its_own() {
        let lab = Lab { root: PathBuf::from("/r"), state: PathBuf::from("/s"), run: PathBuf::from("/run") };
        let argv = qemu_argv(&lab, &TWO, Path::new("/s/switch2.qcow2")).join(" ");
        for port in PORTS {
            assert!(argv.contains(&format!("ifname=sw2lan{port},")));
            assert!(argv.contains(&format!("mac=52:54:00:00:04:{port:02x}")));
        }
        assert!(argv.contains("path=/run/switch2.console,"));
        assert!(argv.contains("logfile=/s/switch2-serial.log"));
        assert!(argv.contains("unix:/run/switch2.qmp,"));
        assert!(argv.contains(TWO.uuid) && TWO.uuid != ONE.uuid);
        assert!(!argv.contains("swlan") && !argv.contains(":03:"));
        assert_eq!(TWO.tap(UPLINK_PORT), UPLINK2);
        assert_eq!(ONE.tap(UPLINK_PORT), UPLINK);
        assert_eq!(TWO.bridge(1), "sw2port1");
        assert_eq!(Switch::numbered(2), Some(&TWO));
        assert_eq!(Switch::numbered(3), None);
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
