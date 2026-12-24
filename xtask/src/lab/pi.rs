//! The Raspberry Pi box (`lab up --pi`): the Pi image under emulation, on QEMU's `virt` machine,
//! since no QEMU models a Pi 5 (ADR 0013). The lab plays the board's firmware, tryboot and all
//! ([`firmware`], which the lab's namespace runs as the box's machine): at each start it reads
//! `autoboot.txt` from the card's selector, then `config.txt` from the boot partition it names, the
//! kernel, the initrd and `cmdline.txt`, and hands them to QEMU, which runs with `-no-reboot`, so
//! that each restart reads the card again.
//!
//! Raspberry Pi's kernel has no virtio, and `virt` has nothing else for a disk or a NIC: the lab
//! builds the virtio drivers as modules of its own, once, from the kernel's own sources
//! (`lab/pi/virtio-modules/`), and hands them over in an initrd of its own, appended to the
//! image's (`lab/pi/lab-initrd`). The image carries nothing of it.
//!
//! The box's card is a copy of the image (`target/lab/box-pi-<profile>.card.raw`) on a card of 8
//! GiB, as a real card is larger than the image, kept from run to run; a new build of the image, or
//! `lab reset`, writes it again. The box makes its `/var` and its second slot on it at its first
//! boot. Its two Ethernet ports are virtio NICs, virtio-mmio platform devices as the Pi 5's Ethernet
//! is a platform device, on the lab's `port1` and `port2`, as the x86 box's are, so the client, the
//! switches and every cable work as they do for it. Its serial console is the lab's box console.
//!
//! Its device tree is `virt`'s own, with the serial number and the model a Pi's firmware puts in the
//! board's ([`device_tree`]), so the box names itself as a Pi does, and at each start whether it is
//! a trial boot and the partition it started.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use super::{Lab, say};
use crate::image::{self, execute};

mod device_tree;
pub mod firmware;

/// The kernel the Pi image is built with (`image/raspberry-pi/mkosi.conf`), as its modules
/// directory names it: the lab's virtio modules are built for it, and load into no other.
pub const PI_KERNEL: &str = "6.18.65+rpt-rpi-v8";

/// Where Raspberry Pi's archive keeps the kernel's packages and its source.
const POOL: &str = "https://archive.raspberrypi.com/debian/pool/main/l/linux";

/// What the virtio modules are built from, each checked against the SHA-256 the archive's index
/// lists for it: Linux as released (Raspberry Pi's changes are a patch beside it that touches none
/// of the files built), and the kernel's headers packages.
const SOURCES: [(&str, &str); 5] = [
    ("linux_6.18.65.orig.tar.xz", "c92606f956f09dc50b5a0e2af9e86763fce27ada1647de97f8d1ac8cfc95801d"),
    (
        "linux-headers-6.18.65+rpt-common-rpi_6.18.65-1+rpt1_all.deb",
        "86b94115efd79619cf707f98ad2bc0d0c844ab48eabd07627c2a417a0db63b12",
    ),
    (
        "linux-headers-6.18.65+rpt-rpi-v8_6.18.65-1+rpt1_arm64.deb",
        "827a367751eb306e467575f583b41fc8f6726c5a1f5814b3c5447dffb9f90985",
    ),
    (
        "linux-kbuild-6.18.65+rpt_6.18.65-1+rpt1_arm64.deb",
        "c55633ce095d058b7c9e85f9dcb622ff7dca4e7f54333f09720026e00bce311a",
    ),
    (
        "linux-base-6.18.65+rpt-rpi-v8_6.18.65-1+rpt1_arm64.deb",
        "cf07a2aeae35f80729999b7ae633f66c34ea619ae292670c16429bd9a13a78e8",
    ),
];

/// The container the modules are built in, for arm64: Debian 13, pinned by digest (the behaviour
/// suite's).
const DEBIAN_IMAGE: &str =
    "docker.io/library/debian:trixie@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2";

/// The size of the box's card: a common card's, larger than the image as every real card is, so the
/// box has room for its `/var` and its second slot. The file is sparse: it takes only what is
/// written.
const CARD_SIZE: u64 = 8 << 30;

/// The Pi box's hardware addresses: fixed, as the x86 box's are.
const PORT_MACS: [&str; 2] = ["52:54:00:00:05:01", "52:54:00:00:05:02"];

/// The Pi box's serial number, made up, as the Pi's firmware sets it in the device tree from the
/// board's: the box's id and its machine ID come from it.
const SERIAL_NUMBER: &str = "1000000000000501";

/// The Pi box's model, as the Pi 5's firmware has it in the device tree.
const MODEL: &str = "Raspberry Pi 5 Model B Rev 1.0";

/// `virt` as the Pi box is: GICv3, with the Pi 5's core (Cortex-A76; never `max`, on which this
/// kernel panics) and four of them, 2 GB, with `more` after `-machine`'s `virt,gic-version=3`.
fn machine(more: &str) -> Vec<String> {
    let machine = format!("virt,gic-version=3{more}");
    ["-machine", &machine, "-cpu", "cortex-a76", "-smp", "4", "-m", "2048", "-nodefaults", "-display", "none"]
        .map(String::from)
        .into()
}

/// The Pi box, ready to start: the firmware's description of it ([`firmware::Spec`]), written to
/// `spec`.
pub struct PiBox {
    spec: PathBuf,
}

/// Gets the Pi box ready to boot `image`: the virtio modules (built the first time), the card (a
/// new copy for a new build), the lab's initrd, made from the initrd the card starts with now, and
/// the device tree; and writes what the firmware needs to start it ([`firmware::Spec`]).
pub fn prepare(lab: &Lab, profile: &str, image: &Path) -> Result<PiBox, String> {
    let name = format!("box-pi-{profile}");
    let card = card(lab, &name, image)?;
    let serial_log = lab.state.join("box-serial.log");
    let qemu = qemu_argv(lab, &card, &serial_log);
    let spec = spec(lab, &name, card, qemu, serial_log)?;
    let file = spec.work.join("firmware.json");
    fs::write(&file, serde_json::to_string_pretty(&spec.to_json()).expect("JSON"))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(PiBox { spec: file })
}

/// A Pi box of its own, outside the lab, for `upgrade-test`: its card a fresh copy of `image` in
/// `work`, no network (its NICs have no backend), a USB controller for the sticks the test plugs in,
/// its serial console on QEMU's standard input and output, and its QMP socket `qmp`. Whoever starts
/// it plays the firmware with [`firmware::chosen`] and [`firmware::files`].
pub(crate) fn standalone(root: &Path, work: &Path, image: &Path, qmp: &Path) -> Result<firmware::Spec, String> {
    let lab = Lab { root: root.to_path_buf(), state: work.to_path_buf(), run: work.to_path_buf() };
    let card = work.join("card.raw");
    fs::copy(image, &card).map_err(|e| format!("{}: {e}", card.display()))?;
    fs::OpenOptions::new()
        .write(true)
        .open(&card)
        .and_then(|file| file.set_len(CARD_SIZE))
        .map_err(|e| format!("{}: {e}", card.display()))?;
    let mut qemu: Vec<String> =
        ["qemu-system-aarch64", "-accel", "tcg,thread=multi", "-no-reboot"].map(String::from).into();
    qemu.extend(machine(""));
    qemu.extend([
        "-drive".into(),
        format!("if=none,id=card,format=raw,file={}", card.display()),
        "-device".into(),
        "virtio-blk-device,drive=card".into(),
        "-device".into(),
        "virtio-rng-device".into(),
        "-device".into(),
        "virtio-net-device".into(),
        "-device".into(),
        "virtio-net-device".into(),
        "-device".into(),
        "qemu-xhci,id=xhci".into(),
        "-serial".into(),
        "stdio".into(),
        "-monitor".into(),
        "none".into(),
        "-qmp".into(),
        format!("unix:{},server=on,wait=off", qmp.display()),
    ]);
    spec(&lab, "box-pi", card, qemu, work.join("serial.log"))
}

/// What the firmware needs to start the box from `card` ([`firmware::Spec`]): the virtio modules
/// (built the first time), the lab's initrd, made from the initrd the card starts with now, and the
/// device tree.
fn spec(
    lab: &Lab,
    name: &str,
    card: PathBuf,
    qemu: Vec<String>,
    serial_log: PathBuf,
) -> Result<firmware::Spec, String> {
    let cache = image::cache_dir()?;
    let mkosi = image::mkosi(&cache)?;
    let tools = image::tools_tree(&cache, &mkosi)?;
    let modules = virtio_modules(lab, &cache)?;

    let boot = lab.state.join(format!("{name}.boot"));
    image::remove(&boot)?;
    fs::create_dir_all(&boot).map_err(|e| format!("{}: {e}", boot.display()))?;
    // The initrd the card starts with as flashed, which the lab's initrd is made beside.
    let image_initrd = boot.join("image-initrd");
    fs::write(&image_initrd, firmware::initrd_now(&card)?).map_err(|e| format!("{}: {e}", image_initrd.display()))?;

    let lab_initrd = boot.join("lab-initrd");
    let script = lab.root.join("lab/pi/lab-initrd");
    let made = image::sandbox(&mkosi, &tools)
        .arg(&script)
        .arg(&image_initrd)
        .arg(&modules)
        .arg(PI_KERNEL)
        .arg(&lab_initrd)
        .stdin(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("can't run {}: {e}", script.display()))?;
    match made.code() {
        Some(0) => {}
        Some(3) => {
            return Err(format!(
                "the image's kernel isn't {PI_KERNEL}: xtask/src/lab/pi.rs builds the lab's virtio modules for that one"
            ));
        }
        _ => return Err(format!("{} failed ({made})", script.display())),
    }

    // `virt`'s own device tree, as QEMU makes it for the box, with what the firmware adds.
    let virt = boot.join("virt.dtb");
    execute(
        Command::new("qemu-system-aarch64")
            .args(machine(&format!(",dumpdtb={}", virt.display())))
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .map_err(|e| format!("can't get virt's device tree from QEMU: {e}"))?;
    let dtb = fs::read(&virt).map_err(|e| format!("{}: {e}", virt.display()))?;
    let dtb = device_tree::with_root_strings(&dtb, &[("serial-number", SERIAL_NUMBER), ("model", MODEL)])
        .map_err(|e| format!("{}: {e}", virt.display()))?;
    let device_tree = boot.join("device-tree.dtb");
    fs::write(&device_tree, dtb).map_err(|e| format!("{}: {e}", device_tree.display()))?;

    Ok(firmware::Spec {
        qemu,
        card,
        lab_initrd,
        device_tree,
        work: boot,
        serial_log,
        lab: Lab { root: lab.root.clone(), state: lab.state.clone(), run: lab.run.clone() },
    })
}

/// The Pi box's machine, as the lab's namespace runs it: the lab's firmware ([`firmware`]), which
/// starts QEMU from the card, again at each restart, until the box is off.
pub fn box_argv(the_box: &PiBox) -> Result<Vec<String>, String> {
    let xtask = std::env::current_exe().map_err(|e| format!("can't find this program: {e}"))?;
    Ok(vec![xtask.display().to_string(), "lab".into(), "pi-firmware".into(), the_box.spec.display().to_string()])
}

/// The kernel and the initrd `config.txt` names (`kernel=`, `initramfs <file> followkernel`), or the
/// firmware's own names for a 64-bit kernel when it names none. Conditional sections (`[pi5]`) are
/// all read: the box is a Pi 5.
fn boot_files(config: &str) -> (String, String) {
    let mut kernel = "kernel8.img".to_string();
    let mut initramfs = "initramfs8".to_string();
    for line in config.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("kernel=") {
            kernel = name.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("initramfs ")
            && let Some(name) = rest.split_whitespace().next()
        {
            initramfs = name.to_string();
        }
    }
    (kernel, initramfs)
}

/// The kernel's command line as the firmware hands it over: `cmdline.txt`'s first line, its serial
/// console (`serial0`, the firmware's name for the board's own UART) resolved to `virt`'s, the
/// PL011 `ttyAMA0`. Before it comes what the Pi 5's device tree asks for (its `bootargs`): only
/// `cgroup_disable=memory` matters here, which the image has to undo. After it comes `plymouth.nolog`,
/// which the lab adds on the x86 box too: Plymouth, which never quits, would otherwise keep systemd's
/// status lines off the serial console.
fn firmware_cmdline(cmdline: &str) -> String {
    let first = cmdline.lines().next().unwrap_or_default();
    let image = first.split_whitespace().map(|word| match word.strip_prefix("console=serial0") {
        Some(rest) => format!("console=ttyAMA0{rest}"),
        None => word.to_string(),
    });
    let words: Vec<String> =
        ["cgroup_disable=memory".to_string()].into_iter().chain(image).chain(["plymouth.nolog".to_string()]).collect();
    words.join(" ")
}

/// Forgets the box's card, so the next [`prepare`] writes it with the image again, as a new box.
pub fn wipe(lab: &Lab, profile: &str) {
    for suffix in ["card.raw", "base"] {
        let _ = fs::remove_file(lab.state.join(format!("box-pi-{profile}.{suffix}")));
    }
}

/// `lab reset --pi` with the lab down: the box's card written with `image` again.
pub fn new_card(lab: &Lab, profile: &str, image: &Path) -> Result<(), String> {
    wipe(lab, profile);
    card(lab, &format!("box-pi-{profile}"), image).map(|_| ())
}

/// The box's card, kept from run to run: a copy of `image` on a card of [`CARD_SIZE`], made again
/// for a new build of it.
fn card(lab: &Lab, name: &str, image: &Path) -> Result<PathBuf, String> {
    let card = lab.state.join(format!("{name}.card.raw"));
    let stamp = lab.state.join(format!("{name}.base"));
    let build = super::build_of(image)?;
    if card.exists() && fs::read_to_string(&stamp).ok().as_deref() == Some(build.as_str()) {
        return Ok(card);
    }
    if card.exists() {
        say(&format!("{} is a new build: the box's card is written with it again", image.display()));
    }
    fs::create_dir_all(&lab.state).map_err(|e| format!("{}: {e}", lab.state.display()))?;
    fs::copy(image, &card).map_err(|e| format!("{}: {e}", card.display()))?;
    fs::OpenOptions::new()
        .write(true)
        .open(&card)
        .and_then(|file| file.set_len(CARD_SIZE))
        .map_err(|e| format!("{}: {e}", card.display()))?;
    fs::write(&stamp, build).map_err(|e| format!("{}: {e}", stamp.display()))?;
    Ok(card)
}

/// The virtio modules for [`PI_KERNEL`], and `gpio-pl061` for the power button, built the first time
/// in a Debian 13 arm64 container (a few minutes) and kept in the cache, named by a hash of what
/// they are built with (`lab/pi/virtio-modules/`), so a change builds them again: gives their
/// directory.
fn virtio_modules(lab: &Lab, cache: &Path) -> Result<PathBuf, String> {
    let here = lab.root.join("lab/pi/virtio-modules");
    let mut inputs = Vec::new();
    for file in ["Kbuild", "build", "virtio_anchor_mod.c", "pci_host_lab.c"] {
        inputs.extend(fs::read(here.join(file)).map_err(|e| format!("{}: {e}", here.join(file).display()))?);
    }
    let digest = ring::digest::digest(&ring::digest::SHA256, &inputs);
    let hash: String = digest.as_ref()[..6].iter().map(|b| format!("{b:02x}")).collect();
    let dir = cache.join(format!("lab-pi-virtio-{PI_KERNEL}-{hash}"));
    if dir.join("virtio_net.ko.xz").exists() {
        return Ok(dir);
    }
    say(&format!("building the virtio modules for {PI_KERNEL} (once, a few minutes)"));
    let sources = cache.join(format!("lab-pi-virtio-{PI_KERNEL}.sources"));
    fs::create_dir_all(&sources).map_err(|e| format!("{}: {e}", sources.display()))?;
    for (file, sha256) in SOURCES {
        let path = sources.join(file);
        if !path.exists() {
            let partial = sources.join(format!("{file}.partial"));
            execute(
                Command::new("curl")
                    .args(["--fail", "--silent", "--show-error", "--location", "--output"])
                    .arg(&partial)
                    .arg(format!("{POOL}/{file}")),
            )?;
            fs::rename(&partial, &path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let hash: String =
            ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect();
        if hash != sha256 {
            let _ = fs::remove_file(&path);
            return Err(format!("{POOL}/{file} has SHA-256 {hash}, not {sha256}"));
        }
    }
    let partial = cache.join(format!("lab-pi-virtio-{PI_KERNEL}-{hash}.partial"));
    image::remove(&partial)?;
    fs::create_dir_all(&partial).map_err(|e| format!("{}: {e}", partial.display()))?;
    execute(
        image::podman()
            .args(["run", "--rm", "--arch", "arm64"])
            .arg("--volume")
            .arg(format!("{}:/src:ro", sources.display()))
            .arg("--volume")
            .arg(format!("{}:/here:ro", here.display()))
            .arg("--volume")
            .arg(format!("{}:/out", partial.display()))
            .args([DEBIAN_IMAGE, "/here/build", PI_KERNEL]),
    )?;
    fs::rename(&partial, &dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// The Pi box: QEMU's `virt` under emulation ([`machine`]), to which the firmware adds the kernel,
/// the initrd, the command line and the device tree at each start, and which ends at a restart
/// (`-no-reboot`), so the firmware reads the card again. Its card is a virtio disk, its entropy
/// virtio's. Its ports are virtio-net NICs on virtio-mmio, `nic1` on the
/// lab's `port1` and `nic2` on `port2`, which the HAL numbers as built-in NICs on the board, by
/// their place on it: QEMU gives each virtio-mmio device the free transport highest on the board,
/// so `nic2` comes first, and `nic1` lower, as port 1. Its serial console, the PL011, which gets
/// systemd's messages, is logged (to `serial_log`, appended to from start to start) and can be
/// attached to on a socket, as the x86 box's is. No screen: `virt` has no display this kernel
/// drives.
fn qemu_argv(lab: &Lab, card: &Path, serial_log: &Path) -> Vec<String> {
    let mut argv: Vec<String> =
        ["qemu-system-aarch64", "-name", "box", "-accel", "tcg,thread=multi", "-no-reboot"].map(String::from).into();
    argv.extend(machine(""));
    argv.extend([
        "-drive".into(),
        format!("if=none,id=card,format=raw,file={}", card.display()),
        "-device".into(),
        "virtio-blk-device,drive=card".into(),
        "-device".into(),
        "virtio-rng-device".into(),
    ]);
    for (port, mac) in (1u8..=2).zip(PORT_MACS).rev() {
        argv.extend([
            "-netdev".into(),
            format!("tap,id=net{port},ifname=box{port},script=no,downscript=no"),
            "-device".into(),
            format!("virtio-net-device,id=nic{port},netdev=net{port},mac={mac}"),
        ]);
    }
    argv.extend([
        "-chardev".into(),
        format!(
            "socket,id=console,path={},server=on,wait=off,logfile={},logappend=on",
            lab.socket("box.console").display(),
            serial_log.display()
        ),
        "-serial".into(),
        "chardev:console".into(),
        "-qmp".into(),
        format!("unix:{},server=on,wait=off", lab.socket("box.qmp").display()),
    ]);
    argv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_2s_nic_is_added_first_so_port_1s_sits_lower_on_the_board() {
        let lab = Lab { root: "/r".into(), state: "/r/target/lab".into(), run: "/run/lab".into() };

        let argv = qemu_argv(&lab, Path::new("card"), Path::new("serial.log"));

        let nics: Vec<&String> = argv.iter().filter(|a| a.starts_with("virtio-net-device,")).collect();
        assert_eq!(
            nics,
            [
                "virtio-net-device,id=nic2,netdev=net2,mac=52:54:00:00:05:02",
                "virtio-net-device,id=nic1,netdev=net1,mac=52:54:00:00:05:01",
            ]
        );
        assert!(argv.contains(&"tap,id=net1,ifname=box1,script=no,downscript=no".to_string()));
        assert!(argv.contains(&"tap,id=net2,ifname=box2,script=no,downscript=no".to_string()));
    }

    #[test]
    fn the_firmware_loads_the_kernel_and_the_initrd_config_txt_names() {
        let config = "# comment\narm_64bit=1\nkernel=kernel8.img\ninitramfs initramfs8 followkernel\n[pi5]\ndtoverlay=vc4-kms-v3d\n";

        assert_eq!(boot_files(config), ("kernel8.img".into(), "initramfs8".into()));
        assert_eq!(boot_files("kernel=other.img\ninitramfs other.cpio\n"), ("other.img".into(), "other.cpio".into()));
    }

    #[test]
    fn without_names_the_firmware_takes_its_own_for_a_64_bit_kernel() {
        assert_eq!(boot_files("arm_64bit=1\n"), ("kernel8.img".into(), "initramfs8".into()));
    }

    #[test]
    fn the_command_line_is_the_device_trees_then_the_first_line_with_the_boards_serial_console_resolved() {
        let cmdline = "usrhash=ab root=tmpfs console=tty0 console=serial0,115200 quiet\nignored\n";

        assert_eq!(
            firmware_cmdline(cmdline),
            "cgroup_disable=memory usrhash=ab root=tmpfs console=tty0 console=ttyAMA0,115200 quiet plymouth.nolog"
        );
    }
}
