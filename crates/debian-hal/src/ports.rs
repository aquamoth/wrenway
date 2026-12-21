//! The port table: which interface is which port, by the numbers printed on the box. Pure.
//!
//! A port is a NIC where it sits: a PCI address, a USB path, a path on the board (for a built-in
//! NIC on neither, such as a Raspberry Pi 5's), or (for interfaces on no bus, such as the behaviour
//! suite's veths) a name. A table lists them in port order, port 1 first.
//!
//! - **The general rule** numbers the box's Ethernet NICs as found when the HAL first starts after
//!   a boot: built-in NICs first, PCI NICs in PCI order then the others by their path on the board,
//!   then USB NICs in USB path order ([`PortTable::general_rule`]). The HAL keeps that table in its runtime directory, so it
//!   numbers the ports the same after a restart, a USB NIC unplugged then included
//!   ([`PortTable::first_found`]).
//! - **A model's own table** ([`PortTable::parse`]) is needed only where the numbers printed on
//!   its case disagree with the general rule, or where its NICs are on no bus.
//!
//! Either way the table is fixed for the run, and each port is found again by where it sits
//! ([`PortTable::resolve`]): a USB NIC that is unplugged keeps its port, with no interface, until
//! it is plugged in again, perhaps under another name. The HAL resolves the table again each time
//! it looks ([`PortTable::resolve_after`]), so a port also keeps the name its interface last had:
//! what matches by name (networkd's files, routing rules, nftables rules) stays in place while the
//! NIC is gone, and takes the new interface by itself when it comes back with that name.

use std::{cmp::Ordering, fmt};

/// Where a port's NIC sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nic {
    /// On the PCI bus, by its PCI address: `0000:01:00.0`.
    Pci(String),
    /// On USB, by its path from the host controller: `pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0`,
    /// as `readlink -f /sys/class/net/NAME/device` shows it, without `/sys/devices/`.
    Usb(String),
    /// Built in on any other bus, by its path on the board, written as a USB NIC's is: a Raspberry
    /// Pi 5's Ethernet, a platform device on its southbridge,
    /// `platform/axi/1000120000.pcie/1f00100000.ethernet`.
    Board(String),
    /// By its interface name, for an interface on no bus: `wp1`.
    Name(String),
}

/// An Ethernet interface on the box now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its name now, such as `enp1s0`.
    pub name: String,
    /// Where it sits, when on a bus: never [`Nic::Name`].
    pub bus: Option<Nic>,
}

impl Found {
    fn is(&self, nic: &Nic) -> bool {
        match nic {
            Nic::Name(name) => &self.name == name,
            sits => self.bus.as_ref() == Some(sits),
        }
    }
}

/// A port, and the interface that is it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    /// Its number, as printed on the box, from 1.
    pub number: u32,
    /// Where its NIC sits.
    pub nic: Nic,
    /// The interface now; none while its NIC is unplugged.
    pub interface: Option<String>,
    /// Its interface's name: the one it has now, else the last one it had in this run. A port
    /// named in the table by its interface's name always has that one. None for a NIC on a bus
    /// that hasn't been plugged in since the HAL started.
    pub name: Option<String>,
}

impl Port {
    /// Whether its NIC is gone, with an interface it had by `name` ([`Port::name`]).
    pub fn gone(&self) -> bool {
        self.interface.is_none() && self.name.is_some()
    }
}

/// Every port of the box in order, port 1 first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortTable(Vec<Nic>);

impl PortTable {
    /// The general rule, from the NICs found: the built-in ones first, PCI NICs in PCI order then
    /// the others by their path on the board, then USB NICs in USB path order. An interface on no
    /// bus is no port.
    pub fn general_rule(found: &[Found]) -> Self {
        let mut nics: Vec<&Nic> = found.iter().filter_map(|f| f.bus.as_ref()).collect();
        nics.sort_by(|a, b| {
            let rank = |nic: &Nic| match nic {
                Nic::Pci(_) => 0,
                Nic::Board(_) => 1,
                Nic::Usb(_) => 2,
                Nic::Name(_) => 3,
            };
            rank(a).cmp(&rank(b)).then_with(|| match (a, b) {
                // A PCI address is fixed-width hex, so text order is PCI order.
                (Nic::Pci(a), Nic::Pci(b)) => a.cmp(b),
                (Nic::Board(a), Nic::Board(b)) => on_board(a, b),
                _ => natural(a.at(), b.at()),
            })
        });
        PortTable(nics.into_iter().cloned().collect())
    }

    /// The general rule as the HAL first applied it since the box booted: `kept`, the table it
    /// wrote out then ([`fmt::Display`]), when it reads; else the general rule over `found` now. So
    /// a USB NIC unplugged while the HAL restarts keeps its port.
    pub fn first_found(kept: Option<&str>, found: &[Found]) -> Self {
        kept.and_then(|text| Self::parse(text).ok()).unwrap_or_else(|| Self::general_rule(found))
    }

    /// A model's own table: one port per line, port 1 first, each `pci ADDRESS`, `board PATH`,
    /// `usb PATH` or `name INTERFACE`. A `#` starts a comment.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut nics = Vec::new();
        for (n, line) in text.lines().enumerate() {
            let line = line.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (kind, value) = line.split_once(char::is_whitespace).map(|(k, v)| (k, v.trim())).unwrap_or((line, ""));
            if value.is_empty() || value.contains(char::is_whitespace) {
                return Err(format!("line {}: {line:?} is not `KIND VALUE`", n + 1));
            }
            nics.push(match kind {
                "pci" => Nic::Pci(value.into()),
                "board" => Nic::Board(value.into()),
                "usb" => Nic::Usb(value.into()),
                "name" => Nic::Name(value.into()),
                _ => {
                    return Err(format!("line {}: {kind:?} is no kind of port: write pci, board, usb or name", n + 1));
                }
            });
        }
        if nics.is_empty() {
            return Err("it names no port".into());
        }
        Ok(PortTable(nics))
    }

    /// Each port, with the interface that is it among those found now.
    pub fn resolve(&self, found: &[Found]) -> Vec<Port> {
        self.resolve_after(found, &[])
    }

    /// As [`Self::resolve`], each port keeping the name it had `before` while its NIC is gone.
    pub fn resolve_after(&self, found: &[Found], before: &[Port]) -> Vec<Port> {
        self.0
            .iter()
            .zip(1..)
            .map(|(nic, number)| {
                let interface = found.iter().find(|f| f.is(nic)).map(|f| f.name.clone());
                let name = match nic {
                    Nic::Name(name) => Some(name.clone()),
                    _ => interface.clone().or_else(|| {
                        before.iter().find(|p| p.number == number && &p.nic == nic).and_then(|p| p.name.clone())
                    }),
                };
                Port { number, nic: nic.clone(), interface, name }
            })
            .collect()
    }

    /// The ports' numbers, plugged in or not.
    pub fn numbers(&self) -> Vec<u32> {
        (1..).take(self.0.len()).collect()
    }
}

/// The table as [`PortTable::parse`] reads it: one port per line, port 1 first.
impl fmt::Display for PortTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for nic in &self.0 {
            match nic {
                Nic::Pci(address) => writeln!(f, "pci {address}")?,
                Nic::Board(path) => writeln!(f, "board {path}")?,
                Nic::Usb(path) => writeln!(f, "usb {path}")?,
                Nic::Name(name) => writeln!(f, "name {name}")?,
            }
        }
        Ok(())
    }
}

impl Nic {
    /// Where it sits, as text: its address, path or name.
    fn at(&self) -> &str {
        match self {
            Nic::Pci(at) | Nic::Board(at) | Nic::Usb(at) | Nic::Name(at) => at,
        }
    }
}

/// The order of two paths on the board, a step at a time: a step that starts with its unit address
/// in hex, as a device tree's devices do (`1f00100000.ethernet`), by that address, then as text.
fn on_board(a: &str, b: &str) -> Ordering {
    let address = |step: &str| {
        let (hex, _) = step.split_once('.')?;
        let hex = hex.trim_start_matches('0');
        (hex.len() <= 16 && hex.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| u64::from_str_radix(hex, 16).unwrap_or(0))
    };
    let (mut a, mut b) = (a.split('/'), b.split('/'));
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (address(x), address(y)) {
                    (Some(x_at), Some(y_at)) => x_at.cmp(&y_at).then_with(|| x.cmp(y)),
                    _ => natural(x, y),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

/// Text order, but runs of digits compared as numbers: `2-9` before `2-10`.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        match (a.chars().next(), b.chars().next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x_digits, x_rest) = a.split_at(a.find(|c: char| !c.is_ascii_digit()).unwrap_or(a.len()));
                let (y_digits, y_rest) = b.split_at(b.find(|c: char| !c.is_ascii_digit()).unwrap_or(b.len()));
                let (x_digits, y_digits) = (x_digits.trim_start_matches('0'), y_digits.trim_start_matches('0'));
                let order = x_digits.len().cmp(&y_digits.len()).then_with(|| x_digits.cmp(y_digits));
                if order != Ordering::Equal {
                    return order;
                }
                (a, b) = (x_rest, y_rest);
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pci(name: &str, address: &str) -> Found {
        Found { name: name.into(), bus: Some(Nic::Pci(address.into())) }
    }

    fn usb(name: &str, path: &str) -> Found {
        Found { name: name.into(), bus: Some(Nic::Usb(path.into())) }
    }

    fn board(name: &str, path: &str) -> Found {
        Found { name: name.into(), bus: Some(Nic::Board(path.into())) }
    }

    fn veth(name: &str) -> Found {
        Found { name: name.into(), bus: None }
    }

    fn interfaces(ports: &[Port]) -> Vec<(u32, Option<&str>)> {
        ports.iter().map(|p| (p.number, p.interface.as_deref())).collect()
    }

    const HUB: &str = "pci0000:00/0000:00:14.0/usb2";

    #[test]
    fn pci_nics_come_first_in_pci_order_then_usb_nics_in_usb_path_order() {
        let found = [
            usb("enx020000000003", &format!("{HUB}/2-2/2-2:1.0")),
            pci("enp2s0", "0000:02:00.0"),
            usb("enx020000000004", &format!("{HUB}/2-1/2-1:1.0")),
            pci("eno1", "0000:00:1f.6"),
        ];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(
            interfaces(&ports),
            [(1, Some("eno1")), (2, Some("enp2s0")), (3, Some("enx020000000004")), (4, Some("enx020000000003"))]
        );
    }

    /// A Raspberry Pi 5's Ethernet: a platform device on its southbridge.
    const PI_ETHERNET: &str = "platform/axi/1000120000.pcie/1f00100000.ethernet";

    #[test]
    fn a_box_with_one_built_in_nic_on_no_pci_has_port_1() {
        let found = [board("end0", PI_ETHERNET), veth("wp1")];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(interfaces(&ports), [(1, Some("end0"))]);
    }

    #[test]
    fn a_built_in_nic_on_no_pci_is_port_1_and_a_usb_nic_beside_it_port_2() {
        let found = [usb("enx020000000003", &format!("{HUB}/2-1/2-1:1.0")), board("end0", PI_ETHERNET)];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(interfaces(&ports), [(1, Some("end0")), (2, Some("enx020000000003"))]);
    }

    #[test]
    fn built_in_pci_nics_come_before_the_other_built_in_ones() {
        let found =
            [board("end0", PI_ETHERNET), usb("enx1", &format!("{HUB}/2-1/2-1:1.0")), pci("eno1", "0000:00:1f.6")];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(interfaces(&ports), [(1, Some("eno1")), (2, Some("end0")), (3, Some("enx1"))]);
    }

    #[test]
    fn built_in_nics_on_no_pci_are_ordered_by_their_place_on_the_board() {
        // As the hands-on lab's Pi box's virtio NICs, and unit addresses of different lengths.
        let found = [
            board("eth1", "platform/a003e00.virtio_mmio"),
            board("eth0", "platform/a003c00.virtio_mmio"),
            board("end1", "platform/soc/1000120000.ethernet"),
            board("end0", "platform/soc/fe300000.ethernet"),
        ];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(interfaces(&ports), [(1, Some("eth0")), (2, Some("eth1")), (3, Some("end0")), (4, Some("end1"))]);
    }

    #[test]
    fn a_models_table_can_name_a_built_in_nic_on_no_pci() {
        let table = PortTable::parse(&format!("usb {HUB}/2-1/2-1:1.0\nboard {PI_ETHERNET}\n")).unwrap();
        let found = [board("end0", PI_ETHERNET), usb("enx1", &format!("{HUB}/2-1/2-1:1.0"))];

        assert_eq!(interfaces(&table.resolve(&found)), [(1, Some("enx1")), (2, Some("end0"))]);
        assert_eq!(PortTable::parse(&table.to_string()), Ok(table));
    }

    #[test]
    fn usb_ports_are_ordered_by_their_numbers_not_as_text() {
        let found = [usb("second", &format!("{HUB}/2-10/2-10:1.0")), usb("first", &format!("{HUB}/2-9/2-9:1.0"))];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(interfaces(&ports), [(1, Some("first")), (2, Some("second"))]);
    }

    #[test]
    fn an_interface_on_no_bus_is_no_port_by_the_general_rule() {
        let found = [veth("wp1"), pci("eno1", "0000:00:1f.6")];

        let ports = PortTable::general_rule(&found).resolve(&found);

        assert_eq!(interfaces(&ports), [(1, Some("eno1"))]);
    }

    #[test]
    fn an_unplugged_usb_nic_keeps_its_port_with_no_interface_and_is_found_again_under_a_new_name() {
        let path = format!("{HUB}/2-1/2-1:1.0");
        let table = PortTable::general_rule(&[pci("eno1", "0000:00:1f.6"), usb("enx1", &path)]);

        let unplugged = table.resolve(&[pci("eno1", "0000:00:1f.6")]);
        let plugged_in_again = table.resolve(&[pci("eno1", "0000:00:1f.6"), usb("enx2", &path)]);

        assert_eq!(interfaces(&unplugged), [(1, Some("eno1")), (2, None)]);
        assert_eq!(interfaces(&plugged_in_again), [(1, Some("eno1")), (2, Some("enx2"))]);
    }

    #[test]
    fn a_port_whose_nic_is_gone_keeps_the_name_it_last_had_until_it_is_back() {
        let path = format!("{HUB}/2-1/2-1:1.0");
        let table = PortTable::parse(&format!("pci 0000:00:1f.6\nusb {path}\nname wp3\n")).unwrap();
        let names = |ports: &[Port]| ports.iter().map(|p| (p.name.clone(), p.gone())).collect::<Vec<_>>();
        let on_board = pci("eno1", "0000:00:1f.6");

        let never_seen = table.resolve(std::slice::from_ref(&on_board));
        let plugged_in = table.resolve_after(&[on_board.clone(), usb("enx1", &path), veth("wp3")], &never_seen);
        let unplugged = table.resolve_after(std::slice::from_ref(&on_board), &plugged_in);
        let still_unplugged = table.resolve_after(std::slice::from_ref(&on_board), &unplugged);
        let back = table.resolve_after(&[on_board, usb("enx1", &path), veth("wp3")], &still_unplugged);

        let some = |n: &str| Some(n.to_string());
        assert_eq!(names(&never_seen), [(some("eno1"), false), (None, false), (some("wp3"), true)]);
        assert_eq!(names(&still_unplugged), [(some("eno1"), false), (some("enx1"), true), (some("wp3"), true)]);
        assert_eq!(interfaces(&still_unplugged), [(1, Some("eno1")), (2, None), (3, None)]);
        assert_eq!(back, plugged_in);
        assert_eq!(table.numbers(), [1, 2, 3], "every port, plugged in or not");
    }

    #[test]
    fn a_models_table_names_its_ports_in_the_order_printed_on_its_case() {
        let table = PortTable::parse(
            "# Printed the other way round.\n\
             usb pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0\n\
             \n\
             pci 0000:00:1f.6   # on-board\n",
        )
        .unwrap();
        let found = [pci("eno1", "0000:00:1f.6"), usb("enx1", &format!("{HUB}/2-1/2-1:1.0"))];

        assert_eq!(interfaces(&table.resolve(&found)), [(1, Some("enx1")), (2, Some("eno1"))]);
    }

    #[test]
    fn a_table_may_name_interfaces_by_name() {
        let table = PortTable::parse("name wp1\nname wp2\nname wp3\n").unwrap();

        let ports = table.resolve(&[veth("wp3"), veth("wp1")]);

        assert_eq!(interfaces(&ports), [(1, Some("wp1")), (2, None), (3, Some("wp3"))]);
        assert_eq!(ports[1].nic, Nic::Name("wp2".into()));
    }

    #[test]
    fn a_name_is_not_found_by_bus_nor_a_bus_by_name() {
        let table = PortTable::parse("name 0000:00:1f.6\npci eno1\n").unwrap();

        let ports = table.resolve(&[pci("eno1", "0000:00:1f.6")]);

        assert_eq!(interfaces(&ports), [(1, None), (2, None)]);
    }

    #[test]
    fn a_table_that_does_not_read_says_where() {
        assert_eq!(
            PortTable::parse("name wp1\nslot 3\n"),
            Err(r#"line 2: "slot" is no kind of port: write pci, board, usb or name"#.into())
        );
        assert_eq!(PortTable::parse("name\n"), Err(r#"line 1: "name" is not `KIND VALUE`"#.into()));
        assert_eq!(PortTable::parse("name wp 1\n"), Err(r#"line 1: "name wp 1" is not `KIND VALUE`"#.into()));
        assert_eq!(PortTable::parse("# nothing\n"), Err("it names no port".into()));
    }

    #[test]
    fn the_general_rule_kept_at_the_first_start_still_numbers_an_unplugged_usb_nic_after_a_restart() {
        let on_board = pci("eno1", "0000:00:1f.6");
        let at_the_first_start =
            PortTable::first_found(None, &[on_board.clone(), usb("enx1", &format!("{HUB}/2-1/2-1:1.0"))]);

        let kept = at_the_first_start.to_string();
        let after_a_restart = PortTable::first_found(Some(&kept), std::slice::from_ref(&on_board));

        assert_eq!(after_a_restart, at_the_first_start);
        assert_eq!(interfaces(&after_a_restart.resolve(&[on_board])), [(1, Some("eno1")), (2, None)]);
    }

    #[test]
    fn a_kept_table_that_does_not_read_gives_way_to_the_general_rule() {
        let found = [pci("eno1", "0000:00:1f.6")];

        assert_eq!(PortTable::first_found(Some(""), &found), PortTable::general_rule(&found));
        assert_eq!(PortTable::first_found(Some("slot 3\n"), &found), PortTable::general_rule(&found));
    }

    #[test]
    fn a_table_written_out_reads_back_the_same() {
        let table = PortTable::parse(&format!("pci 0000:00:1f.6\nusb {HUB}/2-1/2-1:1.0\nname wp3\n")).unwrap();

        assert_eq!(PortTable::parse(&table.to_string()), Ok(table));
    }
}
