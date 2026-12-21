//! An adopted OpenWrt switch kept to the plan (#259), through UCI over ubus as its adoption sets it
//! up: each VLAN of the plan a `bridge-vlan` section on its bridge, its ports as each port's role
//! says ([`crate::members`]). Every change is staged, and applied at once with OpenWrt's own
//! rollback: the router confirms it only once the switch answers it again, from a session of its
//! own, so a change that cut the router off is put back by the switch itself. Nothing is applied
//! while it is as the plan says.

use std::{collections::BTreeSet, net::Ipv4Addr};

use serde_json::{Value, json};
use wrenway_adoption::{Credentials, Failure, PortsApplied, PortsPlan, Reach, Unread};

use crate::{
    INTERFACE, LAN, OpenWrt, ROOT, list, members, port_name, read, section, sections, stage, text,
    ubus::{self, Ubus},
};

/// The OpenWrt switch at `reach` set to `plan`, as the module says: `Ok(None)` when it doesn't
/// answer.
pub(crate) async fn configure(
    driver: &OpenWrt,
    reach: &Reach,
    creds: &Credentials,
    plan: &PortsPlan,
) -> Result<Option<PortsApplied>, Failure> {
    plan.keeps_its_way()?;
    if reach.pin.is_none() {
        return Err(Failure::new("no identity key is kept for it"));
    }
    let password =
        creds.admin_password.as_deref().ok_or_else(|| Failure::new("the router kept no admin password for it"))?;
    let mut ubus = match driver.signed_in(reach, password).await {
        Ok(ubus) => ubus,
        Err(Unread::NoAnswer(_)) => return Ok(None),
        Err(Unread::Password) => return Err(Failure::refused("it refuses the password the router gave it")),
        Err(Unread::OtherPin) => {
            return Err(Failure::new("it shows another identity key than the one the router kept for it"));
        }
    };
    let at = reach.at;
    // Not while it installs packages or another change applies (#214): left under way until then.
    let changing = crate::table::changing(driver.key(at));
    let Ok(changing) = changing.try_lock_owned() else { return Ok(None) };
    stage_plan(&mut ubus, at, plan).await?;
    let guarding = crate::guard::prepare(&mut ubus, at, plan.uplink).await?;
    let changes = ubus
        .call(at, "uci", "changes", json!({}))
        .await
        .map_err(|e| e.failure("its staged changes couldn't be read"))?;
    let staged = changes.pointer("/changes/network").and_then(Value::as_array).is_some_and(|c| !c.is_empty());
    if !staged && !guarding {
        return Ok(Some(PortsApplied { changed: false }));
    }
    let seconds = driver.rollback.as_secs().max(1);
    // From the apply until its confirm, its rollback may be pending: nothing else changes it
    // before that runs out, whatever becomes of this call.
    let mut pending = Pending(Some(changing), tokio::time::Instant::now() + std::time::Duration::from_secs(seconds));
    match ubus.call(at, "uci", "apply", json!({ "rollback": true, "timeout": seconds })).await {
        Ok(_) | Err(ubus::Error::NoAnswer(_)) => {}
        Err(e) => {
            pending.0.take();
            return Err(e.failure("it refused to apply its ports"));
        }
    }
    // Confirmed only once it answers a session of the router's own again, well before it would put
    // the change back by itself.
    let deadline = tokio::time::Instant::now() + driver.timing.read_back.min(driver.rollback / 2);
    loop {
        let mut check = Ubus::new(ubus.web.alongside());
        let answered = matches!(check.login(at, ROOT, password).await, Ok(Some(_)));
        if answered
            && (!guarding
                || crate::guard::read(&mut check, at).await == wrenway_adoption::reading::Guard::Trusted(plan.uplink))
        {
            break;
        }
        if tokio::time::Instant::now() >= deadline {
            if answered {
                return Err(Failure::new(format!(
                    "it answered but the DHCP and IPv6 guard didn't read back, so it puts its settings back within {seconds} seconds"
                )));
            }
            return Err(Failure::new(format!(
                "it didn't answer once its ports were set, so it puts them back within {seconds} seconds"
            )));
        }
        tokio::time::sleep(driver.timing.poll).await;
    }
    match ubus.call(at, "uci", "confirm", json!({})).await {
        Ok(_) => {
            pending.0.take();
            tracing::info!("the OpenWrt at {at} has its ports as the plan says");
            Ok(Some(PortsApplied { changed: true }))
        }
        Err(e) => Err(e.failure("it didn't keep its ports")),
    }
}

/// The lock on a switch's changes ([`crate::table::changing`]) while an apply waits for its
/// confirm: dropped unconfirmed, as when it fails or is given up on, it is kept until the switch's
/// rollback has run out, at the time it holds.
struct Pending(Option<tokio::sync::OwnedMutexGuard<()>>, tokio::time::Instant);

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(changing) = self.0.take() {
            let until = self.1;
            tokio::spawn(async move {
                tokio::time::sleep_until(until).await;
                drop(changing);
            });
        }
    }
}

/// Stages every VLAN of `plan` on the bridge its management is on, with its ports as their roles
/// say, where they aren't so already.
async fn stage_plan(ubus: &mut Ubus, at: Ipv4Addr, plan: &PortsPlan) -> Result<(), Failure> {
    let lan = section(ubus, at, "network", INTERFACE)
        .await?
        .ok_or_else(|| Failure::new(format!("it has no interface {INTERFACE}")))?;
    let bridge = text(&lan, "device")
        .and_then(|device| device.rsplit_once('.'))
        .map(|(bridge, _)| bridge.to_string())
        .ok_or_else(|| Failure::new(format!("its interface {INTERFACE} isn't on a VLAN of a bridge")))?;
    let vlans = sections(ubus, at, "network", "bridge-vlan").await?;
    let on_bridge: Vec<(&String, &Value)> =
        vlans.iter().filter(|(_, v)| text(v, "device") == Some(bridge.as_str())).collect();
    let lan_section = on_bridge
        .iter()
        .find(|(_, v)| text(v, "vlan") == Some(&*LAN.to_string()))
        .map(|(name, _)| (*name).clone())
        .ok_or_else(|| Failure::new(format!("its bridge {bridge} has no VLAN {LAN}")))?;
    // Its ports: every one a VLAN of its bridge has, and every one the plan names.
    let mut numbers: BTreeSet<u32> = on_bridge
        .iter()
        .flat_map(|(_, v)| list(v, "ports"))
        .filter_map(|port| read::port_number(port.split(':').next().unwrap_or_default()))
        .collect();
    numbers.extend(plan.port_roles.keys().copied());
    let ports: Vec<String> = if bridge == "br-lan" {
        let (_, ports) = crate::ap_ports(ubus, at).await?.ok_or_else(|| Failure::new("its LAN bridge is missing"))?;
        if numbers.iter().any(|n| !ports.iter().any(|p| crate::number(&ports, p) == Some(*n))) {
            return Err(Failure::new("its LAN bridge is missing a planned port"));
        }
        ports
    } else {
        numbers.into_iter().map(port_name).collect()
    };
    for vlan in std::iter::once(LAN).chain(plan.vlans.iter().map(|(v, _)| *v).filter(|v| *v != LAN)) {
        let name = if vlan == LAN { lan_section.clone() } else { format!("wrenway_vlan{vlan}") };
        let now = vlans.get(&name);
        if now.is_none() {
            ubus.call(at, "uci", "add", json!({ "config": "network", "type": "bridge-vlan", "name": name }))
                .await
                .map_err(|e| e.failure(&format!("it refused VLAN {vlan}")))?;
        }
        if now.is_none_or(|v| text(v, "device") != Some(bridge.as_str()) || text(v, "vlan") != Some(&*vlan.to_string()))
        {
            let values = json!({ "device": bridge, "vlan": vlan.to_string() });
            stage(ubus, at, "network", &name, values, &format!("VLAN {vlan}")).await?;
        }
        let wanted = members(&ports, &plan.port_roles, vlan);
        let has: BTreeSet<String> = now.map(|v| list(v, "ports")).unwrap_or_default().into_iter().collect();
        if has == wanted.iter().cloned().collect::<BTreeSet<_>>() {
            continue;
        }
        let what = format!("VLAN {vlan}'s ports");
        if wanted.is_empty() {
            ubus.call(at, "uci", "delete", json!({ "config": "network", "section": name, "options": ["ports"] }))
                .await
                .or_else(|e| match e {
                    ubus::Error::Status(4) => Ok(Value::Null),
                    e => Err(e.failure(&format!("it refused {what}"))),
                })?;
        } else {
            stage(ubus, at, "network", &name, json!({ "ports": wanted }), &what).await?;
        }
    }
    Ok(())
}
