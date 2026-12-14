//! The lab's clients: the client (the laptop, which `lab up` boots with the box) and client 2 (a
//! second desktop, which `lab client 2 in` boots behind a switch). Both boot the client image,
//! built from `lab/client/` with the appliance image's pinned mkosi and tools tree, once, each on a
//! copy-on-write layer of its own. It holds the lab's SSH key (`image::lab_key`), which the debug
//! image lets in.
//!
//! The client's QEMU is one of the machines the lab's namespace starts; client 2's runs in the
//! lab's namespaces, entered with `nsenter`, as a switch's does, so it goes with the lab.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use super::{Lab, alive, cables, detach, gone, machine, qmp, say, tail};
use crate::image;

/// One of the lab's clients.
#[derive(Debug, PartialEq, Eq)]
pub struct Client {
    /// Its tap, files and sockets: `client`, `client.qmp`, `client-serial.log`, …
    pub name: &'static str,
    /// What messages call it.
    pub what: &'static str,
    /// Its SMBIOS UUID, which its machine ID is made from (as the box's).
    uuid: &'static str,
    /// Its hardware address: fixed, so the box knows it again from run to run.
    mac: &'static str,
    /// Its hostname, when it isn't the image's (`laptop`): the UKI's stub puts `systemd.hostname=`
    /// on its kernel command line from the firmware's SMBIOS, so the box tells the two apart.
    hostname: Option<&'static str>,
}

/// The client, on the box's LAN port or behind switch 1.
pub const ONE: Client = Client {
    name: "client",
    what: "the client",
    uuid: "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c02",
    mac: "52:54:00:00:02:01",
    hostname: None,
};

/// Client 2, a second desktop, behind switch 2, or switch 1 while switch 2 is out.
pub const TWO: Client = Client {
    name: "client2",
    what: "client 2",
    uuid: "9a3c2f4e-7d41-4b8a-a1c5-1f0e6b2d3c04",
    mac: "52:54:00:00:02:02",
    hostname: Some("desktop"),
};

impl Client {
    /// One of its files or sockets: `client2.qmp`, `client2-serial.log`.
    pub fn file(&self, suffix: &str) -> String {
        format!("{}{suffix}", self.name)
    }
}

/// A client's QEMU: one NIC on its tap, a display served over SPICE with its agent (the clipboard,
/// the window's size), QEMU's guest agent, and a tablet, so the pointer follows the window's.
pub fn qemu_argv(lab: &Lab, client: &Client, disk: &Path) -> Vec<String> {
    let mut argv = machine(lab, client.name, client.uuid, "4096", &lab.state.join(client.file(".vars.fd")));
    argv.extend([
        "-drive".into(),
        format!("if=virtio,format=qcow2,discard=unmap,file={}", disk.display()),
        "-netdev".into(),
        format!("tap,id=lan,ifname={},script=no,downscript=no", client.name),
        "-device".into(),
        format!("virtio-net-pci,id=nic,netdev=lan,mac={}", client.mac),
        "-device".into(),
        "virtio-vga".into(),
        "-spice".into(),
        format!("unix=on,addr={},disable-ticketing=on", lab.socket(&client.file(".spice")).display()),
        "-device".into(),
        "virtio-serial-pci".into(),
        "-chardev".into(),
        "spicevmc,id=vdagent,name=vdagent".into(),
        "-device".into(),
        "virtserialport,chardev=vdagent,name=com.redhat.spice.0".into(),
        "-chardev".into(),
        format!("socket,id=agent,path={},server=on,wait=off", lab.socket(&client.file(".agent")).display()),
        "-device".into(),
        "virtserialport,chardev=agent,name=org.qemu.guest_agent.0".into(),
        "-device".into(),
        "qemu-xhci".into(),
        "-device".into(),
        "usb-tablet".into(),
        "-serial".into(),
        format!("file:{}", lab.state.join(client.file("-serial.log")).display()),
    ]);
    if let Some(hostname) = client.hostname {
        argv.extend([
            "-smbios".into(),
            format!("type=11,value=io.systemd.stub.kernel-cmdline-extra=systemd.hostname={hostname}"),
        ]);
    }
    argv
}

/// Whether client 2's QEMU runs: its QMP answers.
pub fn running(lab: &Lab) -> bool {
    qmp::execute(&lab.socket(&TWO.file(".qmp")), "query-status").is_ok()
}

/// Boots client 2 in the lab's namespaces, its disk as it was left (made first if it isn't there),
/// with its cable in nothing yet. Returns once its QEMU runs, not waiting for its desktop.
pub fn start(lab: &Lab, inside: u32) -> Result<(), String> {
    let disk = super::disk(lab, TWO.name, &image(lab)?)?;
    if cables::in_namespace(inside, &["link", "show", "dev", TWO.name]).is_err() {
        cables::in_namespace(inside, &["tuntap", "add", TWO.name, "mode", "tap"])?;
        cables::in_namespace(inside, &["link", "set", TWO.name, "up"])?;
    }
    say("booting client 2");
    let mut qemu = Command::new("nsenter");
    qemu.arg(format!("--target={inside}"))
        .args(["--user", "--net", "--pid", "--preserve-credentials", "--"])
        .args(qemu_argv(lab, &TWO, &disk));
    let log = lab.state.join(TWO.file("-qemu.log"));
    let pid = detach(&mut qemu, &log)?;
    let pid_file = lab.run.join(TWO.file(".pid"));
    fs::write(&pid_file, pid.to_string()).map_err(|e| format!("{}: {e}", pid_file.display()))?;
    let started = Instant::now();
    while !running(lab) {
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!("client 2's QEMU didn't start:\n{}", tail(&log, 10)));
        }
        thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Shuts client 2 down, if it runs: its power button, then QEMU's quit if it hasn't stopped within
/// `within`. Its disk stays. Whether it ran.
pub fn stop(lab: &Lab, within: Duration) -> bool {
    let qmp = lab.socket(&TWO.file(".qmp"));
    if qmp::execute(&qmp, "system_powerdown").is_err() {
        return false;
    }
    // nsenter, which waits for its QEMU.
    let pid = alive(&lab.run.join(TWO.file(".pid")), "nsenter");
    if !pid.is_some_and(|pid| gone(pid, within)) {
        let _ = qmp::execute(&qmp, "quit");
        if let Some(pid) = pid {
            gone(pid, Duration::from_secs(10));
        }
    }
    for suffix in [".qmp", ".agent", ".spice", ".pid"] {
        let _ = fs::remove_file(lab.socket(&TWO.file(suffix)));
    }
    true
}

/// The client's disk image, built the first time. Delete `target/lab/client/` to build it again,
/// with Debian's newest packages.
pub fn image(lab: &Lab) -> Result<PathBuf, String> {
    let out = lab.state.join("client");
    let name = "wrenway-lab-client";
    let raw = out.join(format!("{name}.raw"));
    if raw.exists() {
        return Ok(raw);
    }
    say("building the client's image with mkosi (once: Debian 13, Xfce and Firefox ESR)");
    let key = image::lab_key()?;
    // The household member's account gets the lab's key from /etc/skel.
    let tree = lab.root.join("target/lab-client-build");
    image::remove(&tree)?;
    let ssh = tree.join("etc/skel/.ssh");
    fs::create_dir_all(&ssh).map_err(|e| format!("{}: {e}", ssh.display()))?;
    for (from, mode) in [(key.clone(), 0o600), (key.with_extension("pub"), 0o644)] {
        let to = ssh.join(from.file_name().expect("a file"));
        fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        fs::set_permissions(&to, fs::Permissions::from_mode(mode)).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", ssh.display()))?;

    let cache = image::cache_dir()?;
    let mkosi = image::mkosi(&cache)?;
    let tools = image::tools_tree(&cache, &mkosi)?;
    image::execute(
        Command::new(&mkosi)
            .arg("--directory")
            .arg(lab.root.join("lab/client"))
            .arg(format!("--tools-tree={}", tools.display()))
            .arg(format!("--output-directory={}", out.display()))
            .arg(format!("--output={name}"))
            .arg(format!("--package-cache-dir={}", cache.join("mkosi-packages").display()))
            .arg(format!("--extra-tree={}", tree.display()))
            .args(["--force", "build"]),
    )?;
    image::remove(&tree)?;
    if !raw.exists() {
        return Err(format!("mkosi made no {}", raw.display()));
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab() -> Lab {
        Lab { root: PathBuf::from("/r"), state: PathBuf::from("/s"), run: PathBuf::from("/run") }
    }

    #[test]
    fn client_2_has_its_own_address_sockets_disk_and_hostname() {
        let argv = qemu_argv(&lab(), &TWO, Path::new("/s/client2.qcow2")).join(" ");
        assert!(argv.contains("ifname=client2,"));
        assert!(argv.contains("mac=52:54:00:00:02:02"));
        assert!(argv.contains("file=/s/client2.qcow2"));
        assert!(argv.contains("file=/s/client2.vars.fd"));
        assert!(argv.contains("addr=/run/client2.spice,"));
        assert!(argv.contains("path=/run/client2.agent,"));
        assert!(argv.contains("unix:/run/client2.qmp,"));
        assert!(argv.contains("file:/s/client2-serial.log"));
        assert!(argv.contains("io.systemd.stub.kernel-cmdline-extra=systemd.hostname=desktop"));
        assert!(argv.contains(TWO.uuid) && TWO.uuid != ONE.uuid, "its machine ID is its own");
    }

    #[test]
    fn the_client_keeps_the_image_s_hostname_and_its_address() {
        let argv = qemu_argv(&lab(), &ONE, Path::new("/s/client.qcow2")).join(" ");
        assert!(argv.contains("ifname=client,"));
        assert!(argv.contains("mac=52:54:00:00:02:01"));
        assert!(argv.contains("path=/run/client.agent,"));
        assert!(!argv.contains("systemd.hostname"));
    }
}
