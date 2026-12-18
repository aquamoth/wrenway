//! The stock GS108T v1 pages carry their values in table cells and simple JavaScript
//! assignments. Read just those literals. Never run script or follow a supplied URL.

use std::collections::BTreeMap;

use super::{Failure, Form};
use crate::readings::{ItemReading, Learned, ReadPort};

pub(super) fn form(page: &str, action: &str, fields: &[&str]) -> Result<Form, Failure> {
    Form::all(page)
        .into_iter()
        .find(|f| f.method == "post" && f.action == action && fields.iter().all(|n| f.names().contains(n)))
        .ok_or_else(|| Failure::new(format!("the switch's {action} form differs from the supported version")))
}

pub(super) fn login(page: &str) -> bool {
    page.contains("<title>NetGear GS108T</title>") && form(page, "login.cgi", &["password", "rtime"]).is_ok()
}

fn values<'a>(page: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    page.lines().filter_map(move |line| {
        let (key, value) = line.split_once('=')?;
        let key = key.trim();
        if key.strip_prefix("var ").unwrap_or(key) != name {
            return None;
        }
        value.trim_start().strip_prefix('"')?.split_once("\";").map(|(value, _)| value)
    })
}

fn cells(page: &str) -> impl Iterator<Item = &str> {
    page.split("<td").skip(1).filter_map(|cell| {
        let (_, body) = cell.split_once('>')?;
        Some(body.split_once("</td>")?.0.trim())
    })
}

fn address(raw: &str) -> Option<String> {
    let digits = raw.replace([':', '-'], "");
    if digits.len() != 12 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some((0..6).map(|i| digits[i * 2..i * 2 + 2].to_ascii_lowercase()).collect::<Vec<_>>().join(":"))
}

pub(super) fn identity(page: &str) -> Result<(String, String), Failure> {
    let mut fields = cells(page);
    let mac = fields.find(|c| *c == "MAC address").and_then(|_| fields.next()).and_then(address);
    let version = fields.find(|c| *c == "Software Version").and_then(|_| {
        let model = fields.next()?;
        if !model.contains("GS108T") || fields.next()? != "1.0.0.1" {
            return None;
        }
        fields.next()?;
        fields.next()
    });
    let (Some(mac), Some(version)) = (mac, version) else {
        return Err(Failure::new(
            "it didn't show the GS108T v1 system information. Check for another sign-in or factory reset it",
        ));
    };
    if ["inputBox_SystemName", "inputBox_LocationName"].iter().any(|key| values(page, key).next() != Some("")) {
        return Err(Failure::new("its name or location was changed. Factory reset it first"));
    }
    Ok((mac, version.trim_start_matches(['V', 'v']).into()))
}

pub(super) type Vlans = BTreeMap<u16, (String, String)>;

pub(super) enum Mode {
    Factory,
    Dot1q,
}

pub(super) fn vlans(page: &str, mode: Mode) -> Result<Vlans, Failure> {
    let wrong = || Failure::new("its VLAN mode, memberships or port defaults differ from the expected settings");
    let (kind, lan, mask) = match mode {
        Mode::Factory => ("port-based", "Default", "22222222"),
        Mode::Dot1q => ("8021q", "", "11111111"),
    };
    if values(page, "VlanType").next() != Some(kind) || !values(page, "PVid[i]").eq(["1"; 8]) {
        return Err(wrong());
    }
    let ids = values(page, "Vlan_Vid[i]");
    let mut names = values(page, "Vlan_Name[i]");
    let mut members = values(page, "Vlan_Member[i]");
    let mut table = Vlans::new();
    for id in ids {
        let id = id.parse::<u16>().map_err(|_| wrong())?;
        let name = names.next().ok_or_else(wrong)?;
        let mask = members.next().ok_or_else(wrong)?;
        if mask.len() != 8
            || !mask.bytes().all(|b| matches!(b, b'0'..=b'2'))
            || table.insert(id, (name.into(), mask.into())).is_some()
        {
            return Err(wrong());
        }
    }
    if names.next().is_some() || members.next().is_some() || !table.get(&1).is_some_and(|(n, m)| n == lan && m == mask)
    {
        return Err(wrong());
    }
    Ok(table)
}

pub(super) fn management_on(page: &str, vlan: u16) -> bool {
    values(page, "old_mng_vid").next().and_then(|v| v.parse::<u16>().ok()) == Some(vlan)
        && values(page, "old_dhcp").next() == Some("checked")
}

pub(super) fn management(page: &str) -> Result<Form, Failure> {
    let f = form(page, "dhcp.cgi", &["ifname", "management_vlan"])?;
    if !management_on(page, 0) || f.value("ifname").is_none_or(|v| v.is_empty()) {
        return Err(Failure::new("the management VLAN or DHCP was changed. Factory reset it first"));
    }
    Ok(f)
}

pub(super) fn stations(page: &str) -> Result<Vec<[String; 6]>, Failure> {
    let keys = ["ip[i]", "community[i]", "access[i]", "trap2[i]", "trap3[i]", "admin[i]"];
    let cols = keys.map(|key| values(page, key).collect::<Vec<_>>());
    // The form renders one row per configured station (up to four). Verify the
    // loop bound so a page we no longer parse can't look like an empty table.
    let count = page
        .split_once("for(i = 1; i <= ")
        .and_then(|(_, tail)| tail.split_once(';'))
        .and_then(|(bound, _)| bound.parse::<usize>().ok())
        .filter(|&n| n <= 4 && cols.iter().all(|col| col.len() == n))
        .ok_or_else(|| Failure::new("it didn't list its SNMP management stations"))?;
    Ok((0..count).map(|i| std::array::from_fn(|j| cols[j][i].to_string())).collect())
}

pub(super) fn wiring(page: &str, own: &str) -> Result<ItemReading, Failure> {
    let invalid = || Failure::new("its forwarding table was incomplete or inconsistent. Check the wiring first");
    let mut by_address = BTreeMap::new();
    let mut macs = values(page, "mac");
    for number in values(page, "port") {
        let hardware_address = macs.next().and_then(address).ok_or_else(invalid)?;
        if hardware_address == own {
            continue;
        }
        let Ok(port @ 1..=8) = number.parse::<u32>() else { return Err(invalid()) };
        if by_address.insert(hardware_address, port).is_some_and(|earlier| earlier != port) {
            return Err(invalid());
        }
    }
    if macs.next().is_some() {
        return Err(invalid());
    }
    if by_address.is_empty() {
        return Err(Failure::new("its forwarding table didn't show a way back to the router"));
    }
    let learned = by_address.into_iter().map(|(hardware_address, port)| Learned { hardware_address, port }).collect();
    let ports = (1..=8).map(|port| ReadPort { port, speed_mbps: None, both_can_mbps: None, wifi: false }).collect();
    Ok(ItemReading { ports, learned, ..Default::default() })
}
