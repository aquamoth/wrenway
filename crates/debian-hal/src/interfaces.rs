//! The Ethernet interfaces on the box now, and where each sits, read from sysfs, with each one's byte
//! counters (#344); and what each one's link runs at, from the kernel (`SIOCETHTOOL`).

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::ports::{Found, Nic};

/// The kernel's own sysfs.
pub const SYSFS: &str = "/sys";

/// Every Ethernet interface in `sys` (normally [`SYSFS`]), with where it sits when it is on a bus.
/// Wi-Fi, loopback and other kinds of link are left out, and a phone's, which is no port
/// ([`crate::phones`]).
pub fn found(sys: &Path) -> io::Result<Vec<Found>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(sys.join("class/net"))? {
        let dir = entry?.path();
        let Some(name) = dir.file_name().and_then(|n| n.to_str()).map(String::from) else { continue };
        // ARPHRD_ETHER; Wi-Fi is Ethernet too, but has a `wireless` or `phy80211` entry.
        let ethernet = std::fs::read_to_string(dir.join("type")).is_ok_and(|t| t.trim() == "1");
        if !ethernet || dir.join("wireless").exists() || dir.join("phy80211").exists() {
            continue;
        }
        if crate::phones::is_a_phones(&dir) {
            continue;
        }
        found.push(Found { name, bus: bus(sys, &dir) });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Every interface of the box's own radios in `sys` now, by name: each has a `wireless` or `phy80211`
/// entry. A radio that serves two networks at once has one for each. None when `sys` can't be read.
pub fn radio(sys: &Path) -> std::collections::BTreeSet<String> {
    let Ok(entries) = std::fs::read_dir(sys.join("class/net")) else { return Default::default() };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|dir| dir.join("wireless").exists() || dir.join("phy80211").exists())
        .filter_map(|dir| dir.file_name().and_then(|n| n.to_str()).map(String::from))
        .collect()
}

/// Whether `sys` has a Wi-Fi card on its PCI bus, with an interface or without: one of class `0280`.
pub fn wifi_card(sys: &Path) -> bool {
    let devices = std::fs::read_dir(sys.join("bus/pci/devices")).into_iter().flatten().flatten();
    devices.into_iter().any(|d| std::fs::read_to_string(d.path().join("class")).is_ok_and(|c| c.starts_with("0x0280")))
}

/// The link in `sys` whose cable `port` stands on: the one device under it (a built-in switch's port,
/// [`crate::openwrt::switch_ports`]), or itself.
pub fn under(sys: &Path, port: &str) -> String {
    let entries = std::fs::read_dir(sys.join("class/net").join(port)).into_iter().flatten().flatten();
    let mut lower =
        entries.filter_map(|e| Some(e.file_name().to_str()?.strip_prefix("lower_")?.to_string())).collect::<Vec<_>>();
    match lower.len() {
        1 => lower.remove(0),
        _ => port.to_string(),
    }
}

/// The kernel's number for `interface` in `sys`, as text; `None` when it is gone.
pub fn index(sys: &Path, interface: &str) -> Option<String> {
    let index = std::fs::read_to_string(sys.join("class/net").join(interface).join("ifindex")).ok()?;
    Some(index.trim().to_string())
}

/// The bytes `interface` in `sys` (normally [`SYSFS`]) received and sent, as the kernel counts them
/// (`statistics/rx_bytes` and `tx_bytes`), from 0 when it came up; `None` when it isn't there.
pub fn counters(sys: &Path, interface: &str) -> Option<(u64, u64)> {
    let statistics = sys.join("class/net").join(interface).join("statistics");
    let read = |name: &str| std::fs::read_to_string(statistics.join(name)).ok()?.trim().parse().ok();
    Some((read("rx_bytes")?, read("tx_bytes")?))
}

/// Where an interface's device sits: on PCI by its address, on USB by its path under
/// `/sys/devices`, and on any other bus, built in, by its path there too (a Raspberry Pi 5's
/// Ethernet, a platform device). A virtual interface, such as a veth or a bridge, has no device. A
/// VM's virtio-net NIC sits on the device its virtio device hangs off: a PCI device, or on Arm's
/// `virt` a platform device (virtio-mmio).
fn bus(sys: &Path, interface: &Path) -> Option<Nic> {
    let mut device = std::fs::canonicalize(interface.join("device")).ok()?;
    let mut subsystem = std::fs::canonicalize(device.join("subsystem")).ok()?;
    if subsystem.file_name()? == "virtio" {
        device = device.parent()?.to_path_buf();
        subsystem = std::fs::canonicalize(device.join("subsystem")).ok()?;
    }
    let path = || -> Option<String> {
        let devices: PathBuf = std::fs::canonicalize(sys.join("devices")).ok()?;
        Some(device.strip_prefix(devices).ok()?.to_str()?.into())
    };
    match subsystem.file_name()?.to_str()? {
        "pci" => Some(Nic::Pci(device.file_name()?.to_str()?.into())),
        "usb" => Some(Nic::Usb(path()?)),
        _ => Some(Nic::Board(path()?)),
    }
}

/// What the kernel tells of `interface`'s link (`ETHTOOL_GLINKSETTINGS`): its speed, and the link
/// modes it and the far end advertise. Asked twice, as the kernel wants: first how long its bitmaps
/// are, then the settings with them.
#[cfg(target_os = "linux")]
pub fn link_settings(interface: &str) -> io::Result<crate::link_speed::LinkSettings> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    /// `SIOCETHTOOL`.
    const SIOCETHTOOL: libc::c_ulong = 0x8946;
    /// `ETHTOOL_GLINKSETTINGS`.
    const GLINKSETTINGS: u32 = 0x4c;
    /// `SPEED_UNKNOWN`.
    const SPEED_UNKNOWN: u32 = u32::MAX;
    /// The most words a bitmap may have: `link_mode_masks_nwords` is an `i8`.
    const MOST_WORDS: usize = 127;

    /// `struct ethtool_link_settings`, with room for its three bitmaps after it.
    #[repr(C)]
    struct Settings {
        cmd: u32,
        speed: u32,
        duplex: u8,
        port: u8,
        phy_address: u8,
        autoneg: u8,
        mdio_support: u8,
        eth_tp_mdix: u8,
        eth_tp_mdix_ctrl: u8,
        link_mode_masks_nwords: i8,
        transceiver: u8,
        master_slave_cfg: u8,
        master_slave_state: u8,
        rate_matching: u8,
        reserved: [u32; 7],
        // Supported, advertising and the far end's, each `link_mode_masks_nwords` long.
        masks: [u32; 3 * MOST_WORDS],
    }

    /// `struct ifreq` with `ifr_data`: 40 bytes on a 64-bit box.
    #[repr(C)]
    struct Ifreq {
        name: [u8; libc::IFNAMSIZ],
        data: *mut Settings,
        rest: [u8; 16],
    }

    let name = interface.as_bytes();
    if name.len() >= libc::IFNAMSIZ {
        return Err(io::Error::other(format!("{interface}: too long a name")));
    }
    // SAFETY: a plain socket, owned at once.
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if socket < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: just opened, and nothing else owns it.
    let socket = unsafe { OwnedFd::from_raw_fd(socket) };
    // SAFETY: every field of both is a number or an array of them, for which zero is a value.
    let mut settings: Box<Settings> = Box::new(unsafe { std::mem::zeroed() });
    let ask = |settings: &mut Settings| {
        let mut request = Ifreq { name: [0; libc::IFNAMSIZ], data: settings, rest: [0; 16] };
        request.name[..name.len()].copy_from_slice(name);
        // SAFETY: the request points at settings with room for the longest bitmaps the kernel writes.
        // The request number is a `c_ulong` with glibc and a `c_int` with musl.
        match unsafe { libc::ioctl(socket.as_raw_fd(), SIOCETHTOOL as libc::Ioctl, &mut request) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    settings.cmd = GLINKSETTINGS;
    ask(&mut settings)?;
    // The kernel says how long its bitmaps are, negated.
    let words = settings.link_mode_masks_nwords.unsigned_abs() as usize;
    if settings.link_mode_masks_nwords >= 0 || words > MOST_WORDS {
        return Err(io::Error::other(format!("{interface}: the kernel didn't say how long its link modes are")));
    }
    settings.cmd = GLINKSETTINGS;
    settings.link_mode_masks_nwords = words as i8;
    ask(&mut settings)?;
    Ok(crate::link_speed::LinkSettings {
        speed_mbps: Some(settings.speed).filter(|s| *s != SPEED_UNKNOWN && *s != 0),
        advertising: settings.masks[words..2 * words].to_vec(),
        partner: settings.masks[2 * words..3 * words].to_vec(),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A sysfs of our own: `devices/` and `bus/`, and `class/net/` linking into them, as the
    /// kernel lays it out.
    struct Sysfs(tempfile::TempDir);

    impl Sysfs {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            for bus in ["pci", "usb", "platform"] {
                std::fs::create_dir_all(dir.path().join("bus").join(bus)).unwrap();
            }
            std::fs::create_dir_all(dir.path().join("class/net")).unwrap();
            Sysfs(dir)
        }

        fn path(&self) -> &Path {
            self.0.path()
        }

        /// An interface of `kind` (the ARPHRD number), on the device at `device` under `devices/`,
        /// of `bus`; with no device when `device` is `None`.
        fn interface(&self, name: &str, kind: &str, device: Option<(&str, &str)>) -> PathBuf {
            let dir = self.path().join("class/net").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("type"), format!("{kind}\n")).unwrap();
            if let Some((device, bus)) = device {
                let device = self.path().join("devices").join(device);
                std::fs::create_dir_all(&device).unwrap();
                symlink(self.path().join("bus").join(bus), device.join("subsystem")).unwrap();
                symlink(&device, dir.join("device")).unwrap();
            }
            dir
        }
    }

    #[test]
    fn a_wifi_card_is_known_by_its_pci_class_whether_or_not_its_driver_started() {
        let sys = Sysfs::new();
        assert!(!wifi_card(sys.path()), "no device at all");
        let device = |address: &str, class: &str| {
            let dir = sys.path().join("bus/pci/devices").join(address);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("class"), format!("{class}\n")).unwrap();
        };

        device("0000:00:1f.6", "0x020000");
        assert!(!wifi_card(sys.path()), "an Ethernet NIC");

        device("0000:02:00.0", "0x028000");
        assert!(wifi_card(sys.path()));
    }

    #[test]
    fn each_ethernet_interface_is_found_with_its_pci_address_or_usb_path() {
        let sys = Sysfs::new();
        sys.interface("eno1", "1", Some(("pci0000:00/0000:00:1f.6", "pci")));
        sys.interface("enx020000000003", "1", Some(("pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0", "usb")));
        sys.interface("wp1", "1", None);

        let found = found(sys.path()).unwrap();

        assert_eq!(
            found,
            [
                Found { name: "eno1".into(), bus: Some(Nic::Pci("0000:00:1f.6".into())) },
                Found {
                    name: "enx020000000003".into(),
                    bus: Some(Nic::Usb("pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0".into()))
                },
                Found { name: "wp1".into(), bus: None },
            ]
        );
    }

    #[test]
    fn a_ports_cable_is_in_the_switchs_port_under_it_and_a_nics_in_itself() {
        let sys = Sysfs::new();
        let port = sys.interface("port-lan1", "1", None);
        let switch_port = sys.interface("lan1", "1", Some(("platform/switch", "platform")));
        symlink(&switch_port, port.join("lower_lan1")).unwrap();

        assert_eq!(under(sys.path(), "port-lan1"), "lan1");
        assert_eq!(under(sys.path(), "lan1"), "lan1");
        assert_eq!(under(sys.path(), "gone"), "gone");
    }

    #[test]
    fn an_interfaces_byte_counters_are_its_kernel_statistics_and_one_not_there_has_none() {
        let sys = Sysfs::new();
        let dir = sys.interface("eno1", "1", Some(("pci0000:00/0000:00:1f.6", "pci")));
        std::fs::create_dir_all(dir.join("statistics")).unwrap();
        std::fs::write(dir.join("statistics/rx_bytes"), "18446744073709551000\n").unwrap();
        std::fs::write(dir.join("statistics/tx_bytes"), "52\n").unwrap();

        assert_eq!(counters(sys.path(), "eno1"), Some((18_446_744_073_709_551_000, 52)), "64-bit counters");
        assert_eq!(counters(sys.path(), "enx020000000003"), None, "a USB NIC unplugged");
    }

    #[test]
    fn a_virtio_nic_is_found_at_the_pci_address_of_its_virtio_device() {
        // A VM's virtio-net NIC (the hands-on lab's box): the interface's device is a virtio device,
        // which sits on the PCI device.
        let sys = Sysfs::new();
        std::fs::create_dir_all(sys.path().join("bus/virtio")).unwrap();
        let pci = sys.path().join("devices/pci0000:00/0000:00:02.0/0000:01:00.0");
        std::fs::create_dir_all(&pci).unwrap();
        symlink(sys.path().join("bus/pci"), pci.join("subsystem")).unwrap();
        sys.interface("enp1s0", "1", Some(("pci0000:00/0000:00:02.0/0000:01:00.0/virtio1", "virtio")));

        let found = found(sys.path()).unwrap();

        assert_eq!(found, [Found { name: "enp1s0".into(), bus: Some(Nic::Pci("0000:01:00.0".into())) }]);
    }

    #[test]
    fn a_built_in_nic_on_another_bus_is_found_at_its_path_on_the_board() {
        // A Raspberry Pi 5's Ethernet: a platform device on its southbridge.
        let sys = Sysfs::new();
        sys.interface("end0", "1", Some(("platform/axi/1000120000.pcie/1f00100000.ethernet", "platform")));

        let found = found(sys.path()).unwrap();

        assert_eq!(
            found,
            [Found {
                name: "end0".into(),
                bus: Some(Nic::Board("platform/axi/1000120000.pcie/1f00100000.ethernet".into()))
            }]
        );
    }

    #[test]
    fn a_virtio_nic_on_virtio_mmio_is_found_at_the_path_of_its_platform_device() {
        // The hands-on lab's Pi box, on Arm's `virt`: the interface's device is a virtio device, which
        // sits on a virtio-mmio platform device.
        let sys = Sysfs::new();
        std::fs::create_dir_all(sys.path().join("bus/virtio")).unwrap();
        let mmio = sys.path().join("devices/platform/a003e00.virtio_mmio");
        std::fs::create_dir_all(&mmio).unwrap();
        symlink(sys.path().join("bus/platform"), mmio.join("subsystem")).unwrap();
        sys.interface("eth0", "1", Some(("platform/a003e00.virtio_mmio/virtio31", "virtio")));

        let found = found(sys.path()).unwrap();

        assert_eq!(
            found,
            [Found { name: "eth0".into(), bus: Some(Nic::Board("platform/a003e00.virtio_mmio".into())) }]
        );
    }

    #[test]
    fn wifi_and_loopback_are_no_ethernet_nics() {
        let sys = Sysfs::new();
        let wifi = sys.interface("wlp3s0", "1", Some(("pci0000:00/0000:03:00.0", "pci")));
        std::fs::create_dir(wifi.join("wireless")).unwrap();
        sys.interface("lo", "772", None);

        let found = found(sys.path()).unwrap();

        assert_eq!(found, []);
    }

    #[test]
    fn the_radios_interfaces_are_the_wireless_ones_each_network_of_a_radio_too() {
        let sys = Sysfs::new();
        let wifi = sys.interface("wlan0", "1", Some(("platform/soc/mmc", "platform")));
        std::fs::create_dir(wifi.join("phy80211")).unwrap();
        let second = sys.interface("wwowe5412", "1", None);
        std::fs::create_dir(second.join("wireless")).unwrap();
        sys.interface("end0", "1", Some(("platform/soc/ethernet", "platform")));

        assert_eq!(radio(sys.path()), ["wlan0".to_string(), "wwowe5412".to_string()].into());
        assert_eq!(radio(&sys.path().join("nowhere")), Default::default());
    }
}
