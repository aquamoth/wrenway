//! The only L3 interface on an adopted OpenWrt AP is management. Each wireless network
//! is a separate, unnumbered bridge. Never attach a station to management.

use std::{net::Ipv4Addr, time::Duration};

use serde_json::{Value, json};
use wrenway_adoption::{Failure, HouseholdWifi, WifiApplied};

use crate::{LAN, OpenWrtSession, section, sections, text, ubus::Ubus};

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
}

pub(super) async fn reconcile(ubus: &mut Ubus, at: Ipv4Addr, house: &HouseholdWifi) -> Result<WifiApplied, Failure> {
    let features =
        ubus.call(at, "luci", "getFeatures", json!({})).await.map_err(|e| e.failure("couldn't check Wi-Fi support"))?;
    let host = &features["hostapd"];
    // Full wpad advertises EAP. Basic builds lack the RADIUS client.
    let grouped = host["eap"].as_bool().ok_or_else(|| Failure::new("couldn't verify RADIUS support"))?;
    let fast_handover = host["11r"] == true;
    let radius = house.radius.as_ref();
    if house.active && grouped && (radius.is_none_or(|r| r.secret.is_empty()) || house.group_vlans.is_empty()) {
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
        return Ok(WifiApplied { changed: c.changed, group_vlans: grouped, fast_handover });
    }
    // One adopted before it was left its own DNS (#417) resolved no name.
    for name in sections(c.ubus, at, "dhcp", "dnsmasq").await?.keys() {
        c.ensure("dhcp", "dnsmasq", name, own_dns()).await?;
    }
    // A group removed from the router must no longer have a station VLAN here.
    for (name, _) in sections(c.ubus, at, "wireless", "wifi-vlan").await? {
        let Some((index, vid)) = name.strip_prefix("ww").and_then(|n| n.split_once('_')) else { continue };
        let (Ok(index), Ok(vid)) = (index.parse::<usize>(), vid.parse::<u16>()) else { continue };
        if grouped && index < radios.len() && house.group_vlans.contains(&vid) {
            continue;
        }
        c.ubus
            .call(at, "uci", "delete", json!({"config":"wireless","section":name}))
            .await
            .map_err(|e| e.failure("couldn't retire a group VLAN"))?;
        c.changed = true;
    }
    if grouped {
        for &vlan in &house.group_vlans {
            c.bridge(vlan).await?;
        }
    } else {
        c.bridge(LAN).await?;
    }
    for (n, (radio, device)) in radios.iter().enumerate() {
        let id = format!("default_{radio}");
        let mut options = json!({"disabled":"0"});
        if host["acs"] == true && text(device, "band") != Some("6g") {
            options["channel"] = json!("auto");
        }
        c.ensure("wireless", "wifi-device", radio, options).await?;
        let mut ap = json!({"device":radio,"mode":"ap","disabled":"0","ssid":house.name,"encryption":"psk2","key":house.password,"hidden":"0"});
        if fast_handover {
            ap["ieee80211r"] = json!("1");
            ap["mobility_domain"] = json!("5752");
            ap["ft_over_ds"] = json!("0");
            ap["ft_psk_generate_local"] = json!("1");
            ap["nasid"] = json!(format!("ww{:08x}{n}", u32::from(at)));
        }
        if grouped {
            let radius = radius.ok_or_else(|| Failure::new("waiting for group VLANs"))?;
            // No default network. RADIUS must return a configured access-group VLAN.
            ap["network"] = json!("ww_discard");
            ap["auth_server"] = json!(radius.address.to_string());
            ap["auth_secret"] = json!(radius.secret);
            ap["dynamic_vlan"] = json!("2");
            for &vlan in &house.group_vlans {
                let name = format!("ww{n}_{vlan}");
                c.ensure(
                    "wireless",
                    "wifi-vlan",
                    &name,
                    json!({"iface":[id],"name":name,"vid":vlan.to_string(),"network":[format!("ww{vlan}")]}),
                )
                .await?;
            }
        } else {
            let old = section(c.ubus, at, "wireless", &id).await?.unwrap_or_default();
            if old.get("auth_server").is_some() || old.get("dynamic_vlan").is_some() || old.get("auth_secret").is_some()
            {
                c.ubus
                    .call(
                        at,
                        "uci",
                        "delete",
                        json!({"config":"wireless","section":id,"options":["auth_server","auth_secret","dynamic_vlan"]}),
                    )
                    .await
                    .map_err(|e| e.failure("couldn't retire RADIUS"))?;
                c.changed = true;
            }
            ap["network"] = json!("ww1");
        }
        c.ensure("wireless", "wifi-iface", &id, ap).await?;
    }
    if c.changed {
        c.ubus
            .call(at, "uci", "apply", json!({"rollback":false}))
            .await
            .map_err(|e| e.failure("couldn't apply the Wi-Fi settings"))?;
    }
    // A successful UCI write alone does not establish that the radio came up.
    for _ in 0..12 {
        if c.changed {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let status = c
            .ubus
            .call(at, "luci-rpc", "getWirelessDevices", json!({}))
            .await
            .map_err(|e| e.failure("couldn't read radio state"))?;
        if radios.keys().all(|radio| {
            status[radio]["up"] == true
                && status[radio]["interfaces"].as_array().is_some_and(|items| {
                    items.iter().any(|i| {
                        i["config"]["key"] == house.password
                            && i["iwinfo"]["ssid"] == house.name
                            && i["iwinfo"]["channel"].as_u64().is_some_and(|c| c > 0)
                            && i["ifname"].is_string()
                    })
                })
        }) {
            if grouped && !house.moved_stations.is_empty() {
                let names: Vec<_> = radios
                    .keys()
                    .filter_map(|radio| status[radio]["interfaces"].as_array())
                    .flatten()
                    .filter_map(|i| text(i, "ifname"))
                    .collect();
                for name in names {
                    for moved in &house.moved_stations {
                        // hostapd caches a successful ACL response for 30 seconds.
                        // Prevent an immediate rejoin using the old group on any BSS.
                        c.ubus
                            .call(
                                at,
                                &format!("hostapd.{name}"),
                                "del_client",
                                json!({"addr":moved.hardware_address,"reason":3,"deauth":true,"ban_time":moved.ban_ms}),
                            )
                            .await
                            .map_err(|e| e.failure("couldn't refresh a station's group"))?;
                    }
                }
            }
            return Ok(WifiApplied { changed: c.changed, group_vlans: grouped, fast_handover });
        }
        if !c.changed {
            break;
        }
    }
    Err(Failure::new("waiting for the radio to come up"))
}
