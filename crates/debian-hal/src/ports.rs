//! The port table: which interface is which port, by the numbers printed on the box. Pure.
//!
//! A port is a NIC where it sits: a PCI address, a USB path, or (for interfaces with neither, such
//! as the behaviour suite's veths) a name. A table lists them in port order, port 1 first.
//!
//! - **The general rule** numbers the box's Ethernet NICs as found when the HAL starts: built-in
//!   PCI NICs first in PCI order, then USB NICs in USB path order ([`PortTable::general_rule`]).
//! - **A model's own table** ([`PortTable::parse`]) is needed only where the numbers printed on
//!   its case disagree with the general rule, or where its NICs have no bus.
//!
//! Either way the table is fixed for the run, and each port is found again by where it sits
//! ([`PortTable::resolve`]): a USB NIC that is unplugged keeps its port, with no interface, until
//! it is plugged in again, perhaps under another name.

use std::cmp::Ordering;

/// Where a port's NIC sits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nic {
    /// On the PCI bus, by its PCI address: `0000:01:00.0`.
    Pci(String),
    /// On USB, by its path from the host controller: `pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0`,
    /// as `readlink -f /sys/class/net/NAME/device` shows it, without `/sys/devices/`.
    Usb(String),
    /// By its interface name, for an interface on no bus: `wp1`.
    Name(String),
}

/// An Ethernet interface on the box now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Its name now, such as `enp1s0`.
    pub name: String,
    /// Where it sits, when on PCI or USB: never [`Nic::Name`].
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
}

/// Every port of the box in order, port 1 first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortTable(Vec<Nic>);

impl PortTable {
    /// The general rule, from the NICs found: PCI NICs in PCI order, then USB NICs in USB path
    /// order. An interface on neither bus is no port.
    pub fn general_rule(found: &[Found]) -> Self {
        let mut pci: Vec<&String> =
            found.iter().filter_map(|f| if let Some(Nic::Pci(a)) = &f.bus { Some(a) } else { None }).collect();
        let mut usb: Vec<&String> =
            found.iter().filter_map(|f| if let Some(Nic::Usb(p)) = &f.bus { Some(p) } else { None }).collect();
        // A PCI address is fixed-width hex, so text order is PCI order.
        pci.sort();
        usb.sort_by(|a, b| natural(a, b));
        PortTable(
            pci.into_iter().map(|a| Nic::Pci(a.clone())).chain(usb.into_iter().map(|p| Nic::Usb(p.clone()))).collect(),
        )
    }

    /// A model's own table: one port per line, port 1 first, each `pci ADDRESS`, `usb PATH` or
    /// `name INTERFACE`. A `#` starts a comment.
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
                "usb" => Nic::Usb(value.into()),
                "name" => Nic::Name(value.into()),
                _ => return Err(format!("line {}: {kind:?} is no kind of port: write pci, usb or name", n + 1)),
            });
        }
        if nics.is_empty() {
            return Err("it names no port".into());
        }
        Ok(PortTable(nics))
    }

    /// Each port, with the interface that is it among those found now.
    pub fn resolve(&self, found: &[Found]) -> Vec<Port> {
        self.0
            .iter()
            .zip(1..)
            .map(|(nic, number)| Port {
                number,
                nic: nic.clone(),
                interface: found.iter().find(|f| f.is(nic)).map(|f| f.name.clone()),
            })
            .collect()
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
            Err(r#"line 2: "slot" is no kind of port: write pci, usb or name"#.into())
        );
        assert_eq!(PortTable::parse("name\n"), Err(r#"line 1: "name" is not `KIND VALUE`"#.into()));
        assert_eq!(PortTable::parse("name wp 1\n"), Err(r#"line 1: "name wp 1" is not `KIND VALUE`"#.into()));
        assert_eq!(PortTable::parse("# nothing\n"), Err("it names no port".into()));
    }
}
