//! The Ethernet interfaces on the box now, and where each sits, read from sysfs.

use std::{
    io,
    path::{Path, PathBuf},
};

use crate::ports::{Found, Nic};

/// The kernel's own sysfs.
pub const SYSFS: &str = "/sys";

/// Every Ethernet interface in `sys` (normally [`SYSFS`]), with its PCI address or USB path when it
/// has one. Wi-Fi, loopback and other kinds of link are left out.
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
        found.push(Found { name, bus: bus(sys, &dir) });
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Where an interface's device sits: on PCI by its address, on USB by its path under
/// `/sys/devices`. A virtual interface, such as a veth or a bridge, has no device. A VM's
/// virtio-net NIC sits on the PCI device its virtio device hangs off.
fn bus(sys: &Path, interface: &Path) -> Option<Nic> {
    let mut device = std::fs::canonicalize(interface.join("device")).ok()?;
    let mut subsystem = std::fs::canonicalize(device.join("subsystem")).ok()?;
    if subsystem.file_name()? == "virtio" {
        device = device.parent()?.to_path_buf();
        subsystem = std::fs::canonicalize(device.join("subsystem")).ok()?;
    }
    match subsystem.file_name()?.to_str()? {
        "pci" => Some(Nic::Pci(device.file_name()?.to_str()?.into())),
        "usb" => {
            let devices: PathBuf = std::fs::canonicalize(sys.join("devices")).ok()?;
            Some(Nic::Usb(device.strip_prefix(devices).ok()?.to_str()?.into()))
        }
        _ => None,
    }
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
    fn wifi_loopback_and_devices_on_other_buses_are_no_ethernet_nics() {
        let sys = Sysfs::new();
        let wifi = sys.interface("wlp3s0", "1", Some(("pci0000:00/0000:03:00.0", "pci")));
        std::fs::create_dir(wifi.join("wireless")).unwrap();
        sys.interface("lo", "772", None);
        sys.interface("end0", "1", Some(("platform/soc/ethernet", "platform")));

        let found = found(sys.path()).unwrap();

        assert_eq!(found, [Found { name: "end0".into(), bus: None }]);
    }
}
