//! `cargo xtask boot-test <image.img.zst>`: starts an x86-64 image, the very file that is published, in
//! QEMU/KVM as the box runs it live from its stick, and passes once a device on its LAN port is offered an
//! address (docs/development/release.md, "How a build is published"). By then the firmware, the kernel and
//! `/usr`'s verity have done their part, and the core, the HAL and the DHCP server work together.
//!
//! The box's first port has QEMU's own network behind it, cut off from the internet, whose DHCP server the
//! box takes for its provider. On the second one, its LAN port, the test plays the device: QEMU hands it
//! every Ethernet frame as a UDP datagram, so it needs no rights and nothing on the computer's network.

use std::{
    fs,
    io::Read,
    net::{Ipv4Addr, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    time::{Duration, Instant},
};

use crate::{
    image,
    lab::{OVMF_CODE, OVMF_VARS},
};

/// How long the box may take: many times what it does with KVM.
const WITHIN: Duration = Duration::from_secs(300);
/// How often the device asks for an address.
const ASKS_EVERY: Duration = Duration::from_secs(3);

/// The device's hardware address, and its DHCP transaction.
const DEVICE: [u8; 6] = [0x52, 0x54, 0, 0, 7, 1];
const TRANSACTION: [u8; 4] = *b"wren";

pub fn run(args: &[String]) -> ExitCode {
    let [image] = args else {
        eprintln!("usage: cargo xtask boot-test <image.img.zst>");
        return ExitCode::from(2);
    };
    match test(Path::new(image)) {
        Ok(offer) => {
            println!("xtask: boot-test: passed: the box offered a device {}", offer.address);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xtask: boot-test: {e}");
            ExitCode::FAILURE
        }
    }
}

fn test(file: &Path) -> Result<Offer, String> {
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").join("target/boot-test");
    image::remove(&dir)?;
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    println!("xtask: boot-test: starting {}", file.display());
    let failed = |e: std::io::Error| format!("{}: {e}", file.display());
    let stick = dir.join("stick.raw");
    let mut raw = fs::File::create(&stick).map_err(failed)?;
    zstd::stream::copy_decode(fs::File::open(file).map_err(failed)?, &mut raw).map_err(failed)?;
    let vars = dir.join("vars.fd");
    fs::copy(OVMF_VARS, &vars).map_err(|e| format!("{OVMF_VARS}: {e}"))?;

    let device = UdpSocket::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    // A port for QEMU's end, free a moment ago.
    let theirs = UdpSocket::bind("127.0.0.1:0").and_then(|socket| socket.local_addr()).map_err(|e| e.to_string())?;
    let ours = device.local_addr().map_err(|e| e.to_string())?;
    let log = dir.join("console.log");
    let the_box = Command::new("qemu-system-x86_64")
        .args(["-machine", "q35,accel=kvm", "-cpu", "host", "-m", "2048", "-smp", "2"])
        .args(["-display", "none", "-monitor", "none", "-serial"])
        .arg(format!("file:{}", log.display()))
        .arg("-drive")
        .arg(format!("if=pflash,format=raw,readonly=on,file={OVMF_CODE}"))
        .arg("-drive")
        .arg(format!("if=pflash,format=raw,file={}", vars.display()))
        .args(["-device", "qemu-xhci", "-drive"])
        .arg(format!("if=none,id=stick,format=raw,file={}", stick.display()))
        .args(["-device", "usb-storage,drive=stick,removable=on"])
        .args(["-nic", "user,restrict=on,model=virtio-net-pci", "-netdev"])
        .arg(format!("socket,id=lan,udp={ours},localaddr={theirs}"))
        .args(["-device", "virtio-net-pci,netdev=lan"])
        // systemd's status lines reach the console's log only so.
        .args(["-smbios", "type=11,value=io.systemd.stub.kernel-cmdline-extra=plymouth.nolog"])
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("can't run qemu-system-x86_64: {e}"))?;
    let offered = asks(&mut Running(the_box), &device, theirs);
    let _ = fs::remove_file(&stick);
    offered.map_err(|e| format!("{e}; the box's console:\n{}", tail(&log)))
}

/// Asks for an address until the box offers one.
fn asks(the_box: &mut Running, device: &UdpSocket, the_port: std::net::SocketAddr) -> Result<Offer, String> {
    device.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut asked: Option<Instant> = None;
    let mut frame = [0; 65536];
    while started.elapsed() < WITHIN {
        if let Some(status) = the_box.0.try_wait().map_err(|e| e.to_string())? {
            return Err(format!("QEMU ended ({status})"));
        }
        if asked.is_none_or(|asked| asked.elapsed() >= ASKS_EVERY) {
            // Nobody hears it before QEMU has its end.
            let _ = device.send_to(&discover(), the_port);
            asked = Some(Instant::now());
        }
        if let Some(offer) = device.recv(&mut frame).ok().and_then(|size| offer(&frame[..size])) {
            println!("xtask: boot-test: {} offered it after {} seconds", offer.by, started.elapsed().as_secs());
            return Ok(offer);
        }
    }
    Err(format!("nobody offered the device an address within {} seconds", WITHIN.as_secs()))
}

/// The box, stopped when the test is over.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The end of what the box said on its console.
fn tail(log: &PathBuf) -> String {
    let mut bytes = Vec::new();
    let _ = fs::File::open(log).and_then(|mut file| file.read_to_end(&mut bytes));
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(60)..].join("\n")
}

/// An address offered by DHCP, and by whom.
#[derive(Debug, PartialEq, Eq)]
struct Offer {
    address: Ipv4Addr,
    by: Ipv4Addr,
}

/// Where the parts of a DHCP message begin in an Ethernet frame whose IP header has no options.
const IP: usize = 14;
const UDP: usize = IP + 20;
const DHCP: usize = UDP + 8;
const OPTIONS: usize = DHCP + 240;

/// The device's DHCPDISCOVER, to everyone, as an Ethernet frame.
fn discover() -> Vec<u8> {
    let mut frame = vec![0; OPTIONS];
    frame[..6].fill(0xff);
    frame[6..12].copy_from_slice(&DEVICE);
    frame[12..14].copy_from_slice(&[0x08, 0x00]);
    // BOOTREQUEST on Ethernet, and the answer broadcast, since the device has no address yet.
    frame[DHCP..DHCP + 4].copy_from_slice(&[1, 1, 6, 0]);
    frame[DHCP + 4..DHCP + 8].copy_from_slice(&TRANSACTION);
    frame[DHCP + 10] = 0x80;
    frame[DHCP + 28..DHCP + 34].copy_from_slice(&DEVICE);
    frame[OPTIONS - 4..].copy_from_slice(&[99, 130, 83, 99]);
    // A discover, which asks for the subnet mask and the router.
    frame.extend([53, 1, 1, 55, 2, 1, 3, 255]);
    frame.resize(DHCP + 300, 0);

    let length = |from: usize| u16::try_from(frame.len() - from).expect("a small frame").to_be_bytes();
    let (ip, udp) = (length(IP), length(UDP));
    frame[IP] = 0x45;
    frame[IP + 2..IP + 4].copy_from_slice(&ip);
    frame[IP + 8..IP + 10].copy_from_slice(&[64, 17]);
    frame[IP + 16..IP + 20].fill(0xff);
    let sum: u32 = frame[IP..UDP].chunks(2).map(|pair| u32::from(pair[0]) << 8 | u32::from(pair[1])).sum();
    let checksum = !((sum & 0xffff) + (sum >> 16)) as u16;
    frame[IP + 10..IP + 12].copy_from_slice(&checksum.to_be_bytes());
    // The ports. A UDP checksum of zero is none.
    frame[UDP..UDP + 4].copy_from_slice(&[0, 68, 0, 67]);
    frame[UDP + 4..UDP + 6].copy_from_slice(&udp);
    frame
}

/// The offer `frame` holds for the device, if it is one.
fn offer(frame: &[u8]) -> Option<Offer> {
    let answers = frame.get(12..14)? == [0x08, 0x00]
        && frame.get(IP + 9) == Some(&17)
        && frame.get(UDP + 2..UDP + 4)? == [0, 68]
        && frame.get(DHCP + 4..DHCP + 8)? == TRANSACTION;
    let address = |at: usize| <[u8; 4]>::try_from(frame.get(at..at + 4)?).ok().map(Ipv4Addr::from);
    let mut options = frame.get(OPTIONS..)?;
    let mut offers = false;
    while let [code, length, rest @ ..] = options
        && *code != 255
    {
        let value = rest.get(..usize::from(*length))?;
        offers |= (*code, value) == (53, &[2]);
        options = &rest[value.len()..];
    }
    (answers && offers).then_some(Offer { address: address(DHCP + 16)?, by: address(IP + 12)? })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_hears_an_offer_that_answers_it_and_nothing_else() {
        let mut answer = discover();
        assert_eq!(offer(&answer), None, "its own question");

        answer[UDP..UDP + 4].copy_from_slice(&[0, 67, 0, 68]);
        answer[IP + 12..IP + 16].copy_from_slice(&[192, 168, 37, 1]);
        answer[DHCP + 16..DHCP + 20].copy_from_slice(&[192, 168, 37, 100]);
        answer[OPTIONS + 2] = 2;
        let heard = Offer { address: Ipv4Addr::new(192, 168, 37, 100), by: Ipv4Addr::new(192, 168, 37, 1) };
        assert_eq!(offer(&answer), Some(heard));

        answer[DHCP + 4] ^= 1;
        assert_eq!(offer(&answer), None, "another device's");
        assert_eq!(offer(&answer[..60]), None);
    }

    #[test]
    fn the_question_has_a_right_ip_header() {
        let sum: u32 = discover()[IP..UDP].chunks(2).map(|pair| u32::from(pair[0]) << 8 | u32::from(pair[1])).sum();

        assert_eq!((sum & 0xffff) + (sum >> 16), 0xffff);
    }
}
