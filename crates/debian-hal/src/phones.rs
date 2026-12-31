//! The phones plugged into the box (#507): which USB devices are phones, whether each shares its
//! mobile internet, and the number the HAL knows each by.
//!
//! **A phone is no port.** One that shares its internet over USB (USB tethering) is a USB network
//! interface to Linux, as a USB NIC is, but it never gets a port's number, whether it is there as the
//! box starts or plugged in later ([`crate::interfaces::found`] leaves it out), and never joins the LAN.
//!
//! **How one is told from a USB NIC** ([`plugged_in`]): it speaks USB's own network classes (or
//! Microsoft's RNDIS, which nothing else does), with a hardware address it made up, one marked as
//! locally administered: a NIC's comes from its maker. A Linux gadget, by its maker's number, is one
//! too. A phone that shares nothing is told by what it offers instead: its files (MTP) or its debugging
//! (adb). An iPhone needs more than this and is left out (#512).
//!
//! **Known by its serial number** ([`Phones`]): a phone comes back as another USB device each time its
//! sharing is turned on or off, but keeps its serial number, so it keeps its number, and what the
//! renderer made for it stays in place while it is away.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use wrenway_hal::{MOBILE_FROM, MobileConnection, MobileConnections};

use crate::ports::{Nic, Port};

/// The most phones the HAL numbers in one run: each has a routing table ([`crate::render::TABLES`]), and
/// those from 253 on are the kernel's.
const MOST: u32 = 50;

/// What the behaviour suite names a stand-in for a phone with in the HAL's environment, since a container
/// has no USB: `INTERFACE=NAME`, a phone that shares its internet for as long as the interface is there.
/// The image never sets it.
pub const STAND_IN_VARIABLE: &str = "WRENWAY_HAL_PHONE";

/// A phone plugged into the box now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Phone {
    /// Its USB serial number, or where it is plugged in when it has none.
    pub serial: String,
    /// Its model, as it names itself.
    pub name: String,
    /// Its network interface, while it shares its internet.
    pub interface: Option<String>,
}

/// The drivers of USB's network classes, and of RNDIS.
const DRIVERS: [&str; 5] = [RNDIS, "cdc_ether", "cdc_ncm", "cdc_eem", "cdc_subset"];
const RNDIS: &str = "rndis_host";

/// The maker's number Linux gives its own gadgets.
const LINUX_GADGET: &str = "0525";
const APPLE: &str = "05ac";

/// Whether the interface at `dir` (`/sys/class/net/NAME`) is a phone's.
pub fn is_a_phones(dir: &Path) -> bool {
    let Ok(function) = std::fs::canonicalize(dir.join("device")) else { return false };
    let driver = std::fs::canonicalize(function.join("driver")).ok();
    let Some(driver) = driver.as_deref().and_then(|d| d.file_name()?.to_str()) else { return false };
    if !DRIVERS.contains(&driver) {
        return false;
    }
    let maker = function.parent().and_then(|device| read(&device.join("idVendor")));
    let address = read(&dir.join("address")).unwrap_or_default();
    driver == RNDIS || maker.as_deref() == Some(LINUX_GADGET) || made_up(&address)
}

/// Whether the hardware address `address` is one its device made up (locally administered).
fn made_up(address: &str) -> bool {
    address.get(..2).and_then(|first| u8::from_str_radix(first, 16).ok()).is_some_and(|first| first & 2 != 0)
}

/// Every phone plugged into the box whose sysfs is `sys`, in the order of where they are plugged in.
pub fn plugged_in(sys: &Path) -> Vec<Phone> {
    let entries = std::fs::read_dir(sys.join("bus/usb/devices")).into_iter().flatten().flatten();
    let mut devices: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    devices.sort();
    // A device is `1-4.2`; its interfaces, `1-4.2:1.0`, and the hubs' roots, `usb1`, are listed too.
    let is_device = |path: &PathBuf| {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        name.starts_with(|c: char| c.is_ascii_digit()) && !name.contains(':')
    };
    devices.into_iter().filter(is_device).filter_map(|device| phone(sys, &device)).collect()
}

fn phone(sys: &Path, device: &Path) -> Option<Phone> {
    let functions: Vec<PathBuf> = std::fs::read_dir(device)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|path| path.join("bInterfaceClass").exists())
        .collect();
    let networks = functions.iter().flat_map(|f| std::fs::read_dir(f.join("net")).into_iter().flatten().flatten());
    let networks: Vec<String> = networks.filter_map(|e| e.file_name().into_string().ok()).collect();
    let interface = networks.iter().find(|name| is_a_phones(&sys.join("class/net").join(name))).cloned();
    let offers_files = functions.iter().any(|f| {
        let class = ["bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol"].map(|a| read(&f.join(a)));
        let class = class.each_ref().map(|c| c.as_deref().unwrap_or_default());
        matches!(class, ["06", "01", "01"] | ["ff", "42", "01"])
            || (class == ["ff", "ff", "00"] && read(&f.join("interface")).as_deref() == Some("MTP"))
    });
    let maker = read(&device.join("idVendor"));
    let is_phone = interface.is_some() || (networks.is_empty() && offers_files && maker.as_deref() != Some(APPLE));
    if !is_phone {
        return None;
    }
    let serial = read(&device.join("serial"));
    let place = || device.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let name = read(&device.join("product")).map(|name| shown(&name)).filter(|name| !name.is_empty());
    Some(Phone {
        serial: serial.map(|s| shown(&s)).filter(|s| !s.is_empty()).unwrap_or_else(place),
        name: name.unwrap_or_else(|| "Phone".into()),
        interface,
    })
}

/// What a phone says of itself, as it can be shown: one line of at most 64 printed characters.
fn shown(text: &str) -> String {
    let text = text.replace('_', " ");
    text.trim().chars().filter(|c| !c.is_control()).take(64).collect()
}

fn read(path: &Path) -> Option<String> {
    Some(std::fs::read_to_string(path).ok()?.trim().to_string())
}

/// The behaviour suite's stand-in, by `value` ([`STAND_IN_VARIABLE`]), while its interface is in `sys`.
pub fn stand_in(sys: &Path, value: &str) -> Option<Phone> {
    let (interface, name) = value.split_once('=')?;
    let there = sys.join("class/net").join(interface).exists();
    there.then(|| Phone {
        serial: format!("STANDIN-{interface}"),
        name: name.into(),
        interface: Some(interface.into()),
    })
}

/// The phones plugged in since the HAL started, each with its number.
#[derive(Debug, Default)]
pub struct Phones(BTreeMap<String, Known>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Known {
    number: u32,
    name: String,
    plugged_in: bool,
    /// Its interface now, and the name it last had.
    interface: Option<String>,
    last: Option<String>,
    home_address: Option<String>,
}

impl Phones {
    /// These phones are plugged in now.
    pub fn see(&mut self, now: Vec<Phone>) {
        for known in self.0.values_mut() {
            known.plugged_in = false;
            known.interface = None;
        }
        for phone in now {
            let taken: Vec<u32> = self.0.values().map(|k| k.number).collect();
            let free = (MOBILE_FROM..MOBILE_FROM + MOST).find(|n| !taken.contains(n));
            if !self.0.contains_key(&phone.serial) {
                let Some(number) = free else { continue };
                tracing::info!("{} is plugged in: line {number}", phone.name);
                let known = Known {
                    number,
                    name: String::new(),
                    plugged_in: false,
                    interface: None,
                    last: None,
                    home_address: None,
                };
                self.0.insert(phone.serial.clone(), known);
            }
            let Some(known) = self.0.get_mut(&phone.serial) else { continue };
            known.name = phone.name;
            known.plugged_in = true;
            known.last = phone.interface.clone().or(known.last.take());
            known.interface = phone.interface;
        }
    }

    /// What line `number` sent out came back in from `address` at home: true when that is news.
    pub fn is_at_home(&mut self, number: u32, address: String) -> bool {
        let phone = self.0.values_mut().find(|k| k.number == number);
        phone.is_some_and(|k| k.home_address.replace(address.clone()) != Some(address))
    }

    /// Whether the HAL knows the phone of line `number` on the home's own network.
    pub fn known_at_home(&self, number: u32) -> bool {
        self.0.values().any(|k| k.number == number && k.home_address.is_some())
    }

    /// Those plugged in now, for the core.
    pub fn report(&self) -> MobileConnections {
        let mut connections: Vec<MobileConnection> = self
            .0
            .iter()
            .filter(|(_, known)| known.plugged_in)
            .map(|(serial, known)| MobileConnection {
                number: known.number,
                serial: serial.clone(),
                name: known.name.clone(),
                sharing: known.interface.is_some(),
                home_address: known.home_address.clone(),
            })
            .collect();
        connections.sort_by_key(|c| c.number);
        MobileConnections { connections }
    }

    /// Each phone that has shared its internet since the HAL started, as the port the renderer takes it
    /// as: one that is away keeps its interface's name, as a USB NIC unplugged does, until another phone
    /// has that name: Linux may name them both by the socket they are plugged into.
    pub fn lines(&self) -> Vec<Port> {
        let taken: Vec<&String> = self.0.values().filter_map(|known| known.interface.as_ref()).collect();
        let mut lines: Vec<Port> = self
            .0
            .values()
            .filter_map(|known| {
                let last = known.last.clone()?;
                let name = Some(last.clone()).filter(|last| known.interface.is_some() || !taken.contains(&last));
                Some(Port { number: known.number, nic: Nic::Name(last), interface: known.interface.clone(), name })
            })
            .collect();
        lines.sort_by_key(|line| line.number);
        lines
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A sysfs with one USB device, laid out as the kernel does.
    struct Sysfs(tempfile::TempDir);

    impl Sysfs {
        fn new() -> Self {
            let sys = Sysfs(tempfile::tempdir().unwrap());
            for dir in ["bus/usb/devices", "class/net", "devices/usb1"] {
                std::fs::create_dir_all(sys.path().join(dir)).unwrap();
            }
            symlink(sys.path().join("devices/usb1"), sys.path().join("bus/usb/devices/usb1")).unwrap();
            sys
        }

        fn path(&self) -> &Path {
            self.0.path()
        }

        fn device(&self, at: &str, maker: &str, product: &str, serial: Option<&str>) -> PathBuf {
            let device = self.path().join("devices/usb1").join(at);
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("idVendor"), format!("{maker}\n")).unwrap();
            std::fs::write(device.join("product"), format!("{product}\n")).unwrap();
            if let Some(serial) = serial {
                std::fs::write(device.join("serial"), format!("{serial}\n")).unwrap();
            }
            symlink(&device, self.path().join("bus/usb/devices").join(at)).unwrap();
            device
        }

        fn function(&self, device: &Path, number: u32, class: [&str; 3], label: &str) -> PathBuf {
            let at = device.file_name().unwrap().to_str().unwrap();
            let function = device.join(format!("{at}:1.{number}"));
            std::fs::create_dir_all(&function).unwrap();
            for (file, value) in ["bInterfaceClass", "bInterfaceSubClass", "bInterfaceProtocol"].iter().zip(class) {
                std::fs::write(function.join(file), format!("{value}\n")).unwrap();
            }
            std::fs::write(function.join("interface"), format!("{label}\n")).unwrap();
            function
        }

        fn network(&self, function: &Path, name: &str, driver: &str, address: &str) {
            let drivers = self.path().join("bus/usb/drivers").join(driver);
            std::fs::create_dir_all(&drivers).unwrap();
            symlink(&drivers, function.join("driver")).unwrap();
            let net = function.join("net").join(name);
            std::fs::create_dir_all(&net).unwrap();
            std::fs::write(net.join("address"), format!("{address}\n")).unwrap();
            symlink(function, net.join("device")).unwrap();
            symlink(&net, self.path().join("class/net").join(name)).unwrap();
        }
    }

    const NETWORK: [&str; 3] = ["02", "0d", "00"];

    #[test]
    fn a_phone_that_shares_its_internet_is_told_by_the_hardware_address_it_made_up() {
        let sys = Sysfs::new();
        let device = sys.device("1-2", "18d1", "Pixel_7a", Some("SERIAL1"));
        let function = sys.function(&device, 0, NETWORK, "CDC Network");
        sys.network(&function, "enx020000000001", "cdc_ncm", "02:00:00:00:00:01");

        assert_eq!(
            plugged_in(sys.path()),
            [Phone { serial: "SERIAL1".into(), name: "Pixel 7a".into(), interface: Some("enx020000000001".into()) }]
        );
        assert!(is_a_phones(&sys.path().join("class/net/enx020000000001")));
    }

    #[test]
    fn a_usb_nic_is_no_phone_whatever_class_it_speaks() {
        let sys = Sysfs::new();
        for (at, name, driver) in [("1-3", "eth1", "cdc_ncm"), ("1-4", "eth2", "r8152")] {
            let device = sys.device(at, "0bda", "USB 10/100/1G/2.5G LAN", Some("000001"));
            let function = sys.function(&device, 0, NETWORK, "");
            sys.network(&function, name, driver, "00:00:5e:00:53:01");
            assert!(!is_a_phones(&sys.path().join("class/net").join(name)));
        }

        assert_eq!(plugged_in(sys.path()), []);
    }

    #[test]
    fn a_phone_that_shares_nothing_is_told_by_the_files_or_the_debugging_it_offers() {
        let sys = Sysfs::new();
        let files = sys.device("1-1", "04e8", "Galaxy", Some("A"));
        sys.function(&files, 0, ["06", "01", "01"], "MTP");
        let debugging = sys.device("1-2", "18d1", "Pixel", None);
        sys.function(&debugging, 0, ["ff", "42", "01"], "ADB Interface");
        let iphone = sys.device("1-3", APPLE, "iPhone", Some("C"));
        sys.function(&iphone, 0, ["06", "01", "01"], "PTP");
        let keyboard = sys.device("1-4", "046d", "Keyboard", None);
        sys.function(&keyboard, 0, ["03", "01", "01"], "");

        let found = plugged_in(sys.path());

        assert_eq!(
            found,
            [
                Phone { serial: "A".into(), name: "Galaxy".into(), interface: None },
                Phone { serial: "1-2".into(), name: "Pixel".into(), interface: None },
            ]
        );
    }

    fn phone(serial: &str, interface: Option<&str>) -> Phone {
        Phone { serial: serial.into(), name: format!("Phone {serial}"), interface: interface.map(String::from) }
    }

    #[test]
    fn a_phone_keeps_its_number_and_its_line_while_it_is_away() {
        let mut phones = Phones::default();
        phones.see(vec![phone("a", Some("usb0")), phone("b", None)]);
        assert_eq!(phones.lines().iter().map(|l| l.number).collect::<Vec<_>>(), [101], "one never shared is no line");

        phones.see(vec![phone("b", Some("usb1"))]);

        let report: Vec<(u32, bool)> = phones.report().connections.iter().map(|c| (c.number, c.sharing)).collect();
        assert_eq!(report, [(102, true)]);
        let lines = phones.lines();
        assert_eq!((lines[0].interface.as_deref(), lines[0].name.as_deref()), (None, Some("usb0")));
        assert_eq!(lines[1].interface.as_deref(), Some("usb1"));

        phones.see(vec![phone("a", Some("usb0"))]);
        assert_eq!(phones.report().connections[0].number, 101);
    }

    #[test]
    fn another_phone_in_the_same_socket_has_the_interfaces_name_to_itself() {
        let mut phones = Phones::default();
        phones.see(vec![phone("a", Some("usb0"))]);

        phones.see(vec![phone("b", Some("usb0"))]);

        let named = |phones: &Phones| phones.lines().into_iter().map(|l| (l.number, l.name)).collect::<Vec<_>>();
        assert_eq!(named(&phones), [(101, None), (102, Some("usb0".into()))]);
        phones.see(vec![phone("a", Some("usb0"))]);
        assert_eq!(named(&phones), [(101, Some("usb0".into())), (102, None)]);
    }

    #[test]
    fn a_phone_seen_at_home_is_known_there_from_then_on() {
        let mut phones = Phones::default();
        phones.see(vec![phone("a", Some("usb0"))]);
        assert!(phones.is_at_home(101, "02:00:00:00:00:07".into()));
        assert!(!phones.is_at_home(101, "02:00:00:00:00:07".into()));
        phones.see(vec![]);
        phones.see(vec![phone("a", Some("usb0"))]);
        assert_eq!(phones.report().connections[0].home_address.as_deref(), Some("02:00:00:00:00:07"));
    }
}
