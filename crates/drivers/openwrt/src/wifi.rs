//! The only L3 interface on an adopted OpenWrt AP is management. Each wireless network
//! is a separate, unnumbered bridge. Never attach a station to management.

use std::{collections::BTreeMap, net::Ipv4Addr, time::Duration};

use serde_json::{Value, json};
use wrenway_adoption::{Failure, HouseholdWifi, WifiApplied};

use crate::{OpenWrtSession, list, section, sections, text, ubus::Ubus};

/// Whether every network its radios serve puts each station on a VLAN of its own group, as
/// [`reconcile`] sets it.
pub(super) async fn by_group(ubus: &mut Ubus, at: Ipv4Addr) -> Result<bool, Failure> {
    let networks = sections(ubus, at, "wireless", "wifi-iface").await?;
    let mut served = networks.values().filter(|network| text(network, "disabled") != Some("1")).peekable();
    Ok(served.peek().is_some() && served.all(|network| matches!(text(network, "dynamic_vlan"), Some("1" | "2"))))
}

/// Legacy option from #434's `maclist` setup, removed when migrating to `wifi-station` or full `wpad`.
const LET_IN: &str = "macaddr_acl=0";

/// Prefix for the `wifi-station` sections that place each non-Untrusted group's stations on its
/// VLAN via `wpa_psk_file` (#445): one section per group VLAN (`ww_s<vid>`).
const STATION_PREFIX: &str = "ww_s";

/// Groups every known station whose VLAN is in `station_vlans` by VLAN, lowercased, sorted and
/// deduplicated, omitting VLANs with no stations (UCI rejects empty lists).
fn station_groups(house: &HouseholdWifi, station_vlans: &[u16]) -> BTreeMap<u16, Vec<String>> {
    let mut groups: BTreeMap<u16, Vec<String>> = BTreeMap::new();
    for station in &house.stations {
        if station_vlans.contains(&station.vlan) {
            groups.entry(station.vlan).or_default().push(station.hardware_address.to_ascii_lowercase());
        }
    }
    for macs in groups.values_mut() {
        macs.sort();
        macs.dedup();
    }
    groups
}

/// Whether `netifd`'s live status for `iface` reflects `expected` `wifi-station` sections with
/// `password`, proving `hostapd` has finished its live `RELOAD_WPA_PSK` before `del_client` runs.
fn stations_applied(iface: &Value, expected: &BTreeMap<u16, Vec<String>>, password: &str) -> bool {
    let Some(items) = iface.get("stations").and_then(Value::as_array) else {
        return true;
    };
    let mut loaded: BTreeMap<u16, Vec<String>> = BTreeMap::new();
    for item in items {
        let Some(vid) =
            text(item, "section").and_then(|s| s.strip_prefix(STATION_PREFIX)).and_then(|v| v.parse::<u16>().ok())
        else {
            continue;
        };
        let cfg = &item["config"];
        if text(cfg, "key") != Some(password) || text(cfg, "vid") != Some(&vid.to_string()) {
            return false;
        }
        let mut macs: Vec<String> = list(cfg, "mac").into_iter().map(|m| m.to_ascii_lowercase()).collect();
        macs.sort();
        macs.dedup();
        loaded.insert(vid, macs);
    }
    loaded == *expected
}

impl OpenWrtSession {
    /// Retire the factory server roles in the same rollback transaction as
    /// the management move. Do not change packages or service startup files.
    pub(super) async fn retire_router(&mut self) -> Result<(), Failure> {
        let at = self.at;
        for wan in ["wan", "wan6"] {
            if section(&mut self.ubus, at, "network", wan).await?.is_some() {
                self.ubus
                    .call(at, "uci", "delete", json!({"config":"network","section":wan}))
                    .await
                    .map_err(|e| e.failure("couldn't retire WAN"))?;
            }
        }
        self.stage(
            "dhcp",
            "lan",
            json!({"ignore":"1","dhcpv4":"disabled","dhcpv6":"disabled","ra":"disabled","ndp":"disabled"}),
            "stop serving addresses",
        )
        .await?;
        for name in sections(&mut self.ubus, at, "dhcp", "dnsmasq").await?.keys() {
            self.stage("dhcp", name, own_dns(), "serve DNS to itself alone").await?;
        }
        for kind in ["forwarding", "redirect", "rule", "zone"] {
            for name in sections(&mut self.ubus, at, "firewall", kind).await?.keys() {
                self.stage("firewall", name, json!({"enabled":"0"}), "retire the routing firewall").await?;
            }
        }
        for name in sections(&mut self.ubus, at, "firewall", "defaults").await?.keys() {
            self.stage("firewall", name, json!({"input":"ACCEPT","output":"ACCEPT","forward":"DROP"}), "block routing")
                .await?;
        }
        Ok(())
    }
}

/// What has its dnsmasq answer the access point itself and nobody else. Off altogether (`port` 0), it
/// leaves the unit asking its own closed port, so that it resolves no name, not its package feed's.
fn own_dns() -> Value {
    json!({"port":"53","interface":["loopback"]})
}

struct Config<'a> {
    ubus: &'a mut Ubus,
    at: Ipv4Addr,
    changed: bool,
}

impl Config<'_> {
    async fn ensure(&mut self, config: &str, kind: &str, name: &str, values: Value) -> Result<(), Failure> {
        let here = section(self.ubus, self.at, config, name).await?;
        let matches = |current: &Value| values.as_object().unwrap().iter().all(|(k, v)| current.get(k) == Some(v));
        if here.as_ref().is_some_and(matches) {
            return Ok(());
        }
        let mut args = json!({"config":config,"values":values});
        let method = if here.is_some() {
            args["section"] = json!(name);
            "set"
        } else {
            args["type"] = json!(kind);
            args["name"] = json!(name);
            "add"
        };
        self.ubus
            .call(self.at, "uci", method, args)
            .await
            .map_err(|e| e.failure(&format!("couldn't configure {config}.{name}")))?;
        if !section(self.ubus, self.at, config, name).await?.as_ref().is_some_and(matches) {
            return Err(Failure::new(format!("{config}.{name} did not match after staging")));
        }
        self.changed = true;
        Ok(())
    }

    async fn bridge(&mut self, vlan: u16) -> Result<(), Failure> {
        let name = format!("ww{vlan}");
        self.ensure(
            "network",
            "device",
            &format!("ww_bridge{vlan}"),
            json!({"name":format!("br-{name}"),"type":"bridge","ports":[format!("br-lan.{vlan}")],"ipv6":"0"}),
        )
        .await?;
        self.ensure("network", "interface", &name, json!({"proto":"none","device":format!("br-{name}")})).await
    }

    /// Removes those of `options` the wireless section `name` has.
    async fn without(&mut self, name: &str, options: &[&str]) -> Result<(), Failure> {
        let here = section(self.ubus, self.at, "wireless", name).await?.unwrap_or_default();
        let options: Vec<_> = options.iter().filter(|option| here.get(**option).is_some()).collect();
        if options.is_empty() {
            return Ok(());
        }
        self.ubus
            .call(self.at, "uci", "delete", json!({"config":"wireless","section":name,"options":options}))
            .await
            .map_err(|e| e.failure("couldn't retire the old group settings"))?;
        self.changed = true;
        Ok(())
    }
}

/// Sets the shared Wi-Fi, each station on its group's VLAN. The full `wpad` asks the router's RADIUS
/// server for the VLAN as a station joins. The basic one of OpenWrt's own images has no RADIUS client
/// (#434), so the router keeps `wifi-station` sections (`wpa_psk_file`) with each known device's
/// group VLAN while unlisted stations fall through to Untrusted's bridge. OpenWrt reloads
/// `wpa_psk_file` in place (`RELOAD_WPA_PSK`) without restarting the BSS (#445), so unmoved devices
/// never drop and only moved stations are deauthenticated via `del_client`.
pub(super) async fn reconcile(ubus: &mut Ubus, at: Ipv4Addr, house: &HouseholdWifi) -> Result<WifiApplied, Failure> {
    let features =
        ubus.call(at, "luci", "getFeatures", json!({})).await.map_err(|e| e.failure("couldn't check Wi-Fi support"))?;
    let host = &features["hostapd"];
    // Full wpad advertises EAP. Basic builds lack the RADIUS client.
    let asks_radius = host["eap"].as_bool().ok_or_else(|| Failure::new("couldn't verify RADIUS support"))?;
    let fast_handover = host["11r"] == true;
    let radius = house.radius.as_ref();
    // A station the key file doesn't place is on this one; RADIUS places every station.
    let untrusted = house.default_vlan.filter(|vlan| !asks_radius && house.group_vlans.contains(vlan));
    let ready = match asks_radius {
        true => radius.is_some_and(|r| !r.secret.is_empty()) && !house.group_vlans.is_empty(),
        false => untrusted.is_some(),
    };
    if house.active && !ready {
        return Err(Failure::new("waiting for group VLANs"));
    }
    let radios = sections(ubus, at, "wireless", "wifi-device").await?;
    if radios.is_empty() {
        return Err(Failure::new("no radio was found"));
    }
    let mut c = Config { ubus, at, changed: false };
    if !house.active {
        for radio in radios.keys() {
            let id = format!("default_{radio}");
            if let Some(iface) = section(c.ubus, at, "wireless", &id).await?
                && text(&iface, "disabled") != Some("1")
            {
                c.ensure("wireless", "wifi-iface", &id, json!({"disabled":"1"})).await?;
            }
        }
        if c.changed {
            c.ubus
                .call(at, "uci", "apply", json!({"rollback":false}))
                .await
                .map_err(|e| e.failure("couldn't stop the household Wi-Fi"))?;
        }
        return Ok(WifiApplied { changed: c.changed, group_vlans: true, fast_handover });
    }
    // The VLANs stations are moved onto: every group's, but the one the network itself is on.
    let station_vlans: Vec<u16> = house.group_vlans.iter().copied().filter(|vlan| Some(*vlan) != untrusted).collect();
    let station_groups = if untrusted.is_some() { station_groups(house, &station_vlans) } else { BTreeMap::new() };
    // One adopted before it was left its own DNS (#417) resolved no name.
    for name in sections(c.ubus, at, "dhcp", "dnsmasq").await?.keys() {
        c.ensure("dhcp", "dnsmasq", name, own_dns()).await?;
    }
    // A group removed from the router must no longer have a station VLAN here.
    for (name, _) in sections(c.ubus, at, "wireless", "wifi-vlan").await? {
        let Some((index, vid)) = name.strip_prefix("ww").and_then(|n| n.split_once('_')) else { continue };
        let (Ok(index), Ok(vid)) = (index.parse::<usize>(), vid.parse::<u16>()) else { continue };
        if index < radios.len() && station_vlans.contains(&vid) {
            continue;
        }
        c.ubus
            .call(at, "uci", "delete", json!({"config":"wireless","section":name}))
            .await
            .map_err(|e| e.failure("couldn't retire a group VLAN"))?;
        c.changed = true;
    }
    // Remove `wifi-station` sections for groups that now have no devices (or when full wpad asks RADIUS).
    for (name, _) in sections(c.ubus, at, "wireless", "wifi-station").await? {
        let Some(vid) = name.strip_prefix(STATION_PREFIX).and_then(|v| v.parse::<u16>().ok()) else { continue };
        if station_groups.contains_key(&vid) {
            continue;
        }
        c.ubus
            .call(at, "uci", "delete", json!({"config":"wireless","section":name}))
            .await
            .map_err(|e| e.failure("couldn't retire a group station list"))?;
        c.changed = true;
    }
    for &vlan in &house.group_vlans {
        c.bridge(vlan).await?;
    }
    let ifaces: Vec<String> = radios.keys().map(|radio| format!("default_{radio}")).collect();
    for (n, (radio, device)) in radios.iter().enumerate() {
        let id = format!("default_{radio}");
        let mut options = json!({"disabled":"0"});
        if host["acs"] == true && text(device, "band") != Some("6g") {
            options["channel"] = json!("auto");
        }
        c.ensure("wireless", "wifi-device", radio, options).await?;
        // Radio measurement (`ieee80211k`): devices tell what they hear (`crate::hearing`).
        let mut ap = json!({"device":radio,"mode":"ap","disabled":"0","ssid":house.name,"encryption":"psk2","key":house.password,"hidden":"0","ieee80211k":"1"});
        if fast_handover {
            ap["ieee80211r"] = json!("1");
            ap["mobility_domain"] = json!("5752");
            ap["ft_over_ds"] = json!("0");
            ap["ft_psk_generate_local"] = json!("1");
            ap["nasid"] = json!(format!("ww{:08x}{n}", u32::from(at)));
        }
        // Clean up #434's `maclist` setup when migrating to `wifi-station` (#445) or full `wpad`.
        let old = section(c.ubus, at, "wireless", &id).await?.unwrap_or_default();
        if old["hostapd_bss_options"] == json!([LET_IN]) {
            c.without(&id, &["macfilter", "maclist", "hostapd_bss_options"]).await?;
        }
        if let Some(untrusted) = untrusted {
            c.without(&id, &["auth_server", "auth_secret"]).await?;
            ap["network"] = json!(format!("ww{untrusted}"));
            ap["dynamic_vlan"] = json!("1");
        } else {
            let radius = radius.ok_or_else(|| Failure::new("waiting for group VLANs"))?;
            // No default network. RADIUS must return a configured access-group VLAN.
            ap["network"] = json!("ww_discard");
            ap["auth_server"] = json!(radius.address.to_string());
            ap["auth_secret"] = json!(radius.secret);
            ap["dynamic_vlan"] = json!("2");
        }
        for &vlan in &station_vlans {
            let name = format!("ww{n}_{vlan}");
            c.ensure(
                "wireless",
                "wifi-vlan",
                &name,
                json!({"iface":[id],"name":name,"vid":vlan.to_string(),"network":[format!("ww{vlan}")]}),
            )
            .await?;
        }
        c.ensure("wireless", "wifi-iface", &id, ap).await?;
    }
    for (&vlan, macs) in &station_groups {
        let name = format!("{STATION_PREFIX}{vlan}");
        c.ensure(
            "wireless",
            "wifi-station",
            &name,
            json!({"iface":ifaces,"vid":vlan.to_string(),"key":house.password,"mac":macs}),
        )
        .await?;
    }
    if c.changed {
        c.ubus
            .call(at, "uci", "apply", json!({"rollback":false}))
            .await
            .map_err(|e| e.failure("couldn't apply the Wi-Fi settings"))?;
    }
    // A successful UCI write alone does not establish that the radio came up or reloaded `wpa_psk_file`.
    for _ in 0..48 {
        if c.changed {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let status = c
            .ubus
            .call(at, "luci-rpc", "getWirelessDevices", json!({}))
            .await
            .map_err(|e| e.failure("couldn't read radio state"))?;
        if radios.keys().all(|radio| {
            status[radio]["up"] == true
                && status[radio]["pending"] != true
                && status[radio]["interfaces"].as_array().is_some_and(|items| {
                    items.iter().any(|i| {
                        i["config"]["key"] == house.password
                            && i["iwinfo"]["ssid"] == house.name
                            && i["iwinfo"]["channel"].as_u64().is_some_and(|c| c > 0)
                            && i["ifname"].is_string()
                            && (asks_radius || stations_applied(i, &station_groups, &house.password))
                    })
                })
        }) {
            if !house.moved_stations.is_empty() {
                let names: Vec<_> = radios
                    .keys()
                    .filter_map(|radio| status[radio]["interfaces"].as_array())
                    .flatten()
                    .filter_map(|i| text(i, "ifname"))
                    .collect();
                for name in names {
                    for moved in &house.moved_stations {
                        // Full wpad caches RADIUS ACL responses for 30 s (`moved.ban_ms`). Basic
                        // wpad already reloaded `wpa_psk_file`, so the moved station can rejoin on
                        // its new VLAN immediately without a ban.
                        let ban_time = if asks_radius { moved.ban_ms } else { 0 };
                        c.ubus
                            .call(
                                at,
                                &format!("hostapd.{name}"),
                                "del_client",
                                json!({"addr":moved.hardware_address,"reason":3,"deauth":true,"ban_time":ban_time}),
                            )
                            .await
                            .map_err(|e| e.failure("couldn't refresh a station's group"))?;
                    }
                }
            }
            return Ok(WifiApplied { changed: c.changed, group_vlans: true, fast_handover });
        }
        if !c.changed {
            break;
        }
    }
    Err(Failure::new("waiting for the radio to come up"))
}
