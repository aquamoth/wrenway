//! The stock GS108T v1 pages carry their values in table cells and simple JavaScript
//! assignments. Read just those literals. Never run script or follow a supplied URL.

use std::collections::BTreeMap;

use wrenway_adoption::{Failure, ItemReading, Learned, ReadPort, form::Form};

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

fn management_on(page: &str, vlan: u16) -> bool {
    values(page, "old_mng_vid").next().and_then(|v| v.parse::<u16>().ok()) == Some(vlan)
        && values(page, "old_dhcp").next() == Some("checked")
}

/// Its management as it comes, and as adoption leaves it (#257): VLAN 0, its address by DHCP.
pub(super) fn management(page: &str) -> Result<(), Failure> {
    if !management_on(page, 0) {
        return Err(Failure::new("the management VLAN or DHCP was changed. Factory reset it first"));
    }
    Ok(())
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

/// The driver against the switch's own pages, captured from a real unit (`pages/`, #257).
#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! page {
        ($state:literal, $file:literal) => {
            include_str!(concat!("../pages/3.0.4.7/", $state, "/", $file))
        };
    }

    const SELF: &str = "02:00:00:00:00:48";

    #[test]
    fn its_login_page_is_recognised_and_a_wrong_password_is_told() {
        assert!(login(page!("factory", "login.html")));
        assert!(!login(page!("factory", "login-reply.html")));
        assert!(page!("factory", "login-wrong.html").contains("id=\"loginwrong\""));
    }

    #[test]
    fn its_system_page_tells_its_hardware_address_and_firmware() {
        assert_eq!(identity(page!("factory", "sysInfo.html")).unwrap(), (SELF.to_string(), "3.0.4.7".to_string()));
    }

    #[test]
    fn its_vlans_read_as_they_come_and_as_adoption_sets_them() {
        let factory = vlans(page!("factory", "vlanConfiguration.html"), Mode::Factory).unwrap();
        assert_eq!(factory, Vlans::from([(1, ("Default".into(), "22222222".into()))]));
        assert!(vlans(page!("factory", "vlanConfiguration.html"), Mode::Dot1q).is_err());
        let set_up = vlans(page!("set-up", "vlanConfiguration.html"), Mode::Dot1q).unwrap();
        assert_eq!(set_up[&1], (String::new(), "11111111".into()), "the LAN untagged on every port");
        for id in [10, 20, 30, 40, 99] {
            assert_eq!(set_up[&id], (format!("ww{id}"), "02000000".into()), "port 2 tagged");
        }
        assert_eq!(vlans(page!("set-up", "membership.html"), Mode::Dot1q).unwrap(), set_up);
    }

    #[test]
    fn every_form_the_driver_sends_is_on_its_page_with_the_fields_it_sets() {
        let vlans = page!("factory", "vlanConfiguration.html");
        assert!(form(vlans, "switchpage.cgi", &["vlanmode"]).is_ok());
        assert!(form(vlans, "vlanconfig.cgi", &["action", "config"]).is_ok());
        assert!(form(page!("factory", "membership.html"), "membership.cgi", &["config"]).is_ok());
        let password = &["inputBox_oldPassword", "inputBox_newPassword", "inputBox_retypeNewPassword"];
        assert!(form(page!("factory", "changePassword.html"), "password.cgi", password).is_ok());
        assert!(
            form(page!("factory", "communityConfigurationBasic.html"), "snmpset.cgi", &["input1", "input2"]).is_ok()
        );
        assert!(form(page!("factory", "deviceReboot.html"), "restart.cgi", &["confirm"]).is_ok());
        assert!(form(page!("factory", "deviceReboot.html"), "restart.cgi", &["confirm", "other"]).is_err());
    }

    #[test]
    fn its_management_as_it_comes_is_vlan_0_by_dhcp_and_a_moved_one_is_told() {
        assert!(management(page!("factory", "managementIp.html")).is_ok());
        let moved = page!("set-up", "managementIp.html");
        assert!(management_on(moved, 99));
        assert!(management(moved).is_err());
    }

    #[test]
    fn its_snmp_stations_read_none_as_it_comes_and_the_router_alone_once_set() {
        assert_eq!(stations(page!("factory", "communityConfigurationBasic.html")).unwrap(), Vec::<[String; 6]>::new());
        let row = ["192.0.2.1", "routercommunity1", "0", "1", "1", "0"].map(String::from);
        assert_eq!(stations(page!("set-up", "communityConfigurationBasic.html")).unwrap(), [row]);
    }

    #[test]
    fn its_forwarding_table_tells_each_port_and_leaves_itself_out() {
        let reading = wiring(page!("factory", "dynamic_addr.html"), SELF).unwrap();
        assert_eq!(reading.ports.len(), 8);
        assert!(!reading.learned.is_empty());
        assert!(reading.learned.iter().all(|l| l.hardware_address != SELF && (1..=8).contains(&l.port)));
    }
}
