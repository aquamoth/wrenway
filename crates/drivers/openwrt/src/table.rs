//! An adopted OpenWrt's forwarding table (#214). Root's ubus session can't read it, and can't add
//! an ACL that would let it, so the router installs two of OpenWrt's own packages from its feed,
//! through LuCI's package manager (`package-manager-call`, as LuCI's Software page does):
//! `ip-bridge`, whose `bridge -j fdb show` lists the table, and `luci-app-commands`, LuCI's Custom
//! Commands, which runs a command kept in UCI's `luci` for a signed-in LuCI session. With them
//! comes `kmod-nft-bridge`, the kernel's bridge filtering that its DHCP and IPv6 guard needs (#313)
//! and OpenWrt's images leave out. A package of the router's own is no option: apk refuses an
//! uploaded one (`UNTRUSTED signature`).
//!
//! - **Read**: the command [`COMMAND`] is kept in `luci` (written again where it differs), LuCI is
//!   signed in to with its own form, and the command run at `admin/system/commands/run`. What a
//!   bridge port learned is the table ([`learned`]); the switch's own and multicast addresses aren't.
//! - **Installed on sight** ([`install`]): a read that finds a package missing, after the adoption
//!   or after a firmware upgrade wiped them, installs them all in the background, one install
//!   at a time per switch, never waited on. Until then, bursts locate who is behind it (#221).

use std::{
    collections::{BTreeMap, BTreeSet},
    net::Ipv4Addr,
    sync::{LazyLock, Mutex},
};

use serde_json::{Value, json};
use wrenway_adoption::{Failure, Learned, http::form};

use crate::{
    read::port_number,
    section,
    ubus::{Error, Ubus},
};

/// OpenWrt's packages it needs: the command, what runs it, and the guard's bridge filtering.
pub const PACKAGES: [&str; 3] = ["ip-bridge", "luci-app-commands", "kmod-nft-bridge"];
/// Each package's file that tells it is installed: the module's, whatever its kernel.
const INSTALLED: [&str; 3] =
    ["/usr/sbin/bridge", "/usr/share/ucode/luci/controller/commands.uc", "/etc/modules.d/nft-bridge"];
/// The name of the command's section in `luci`.
pub const COMMAND: &str = "wrenway_fdb";
/// The command: the forwarding table, as JSON.
pub const LINE: &str = "/usr/sbin/bridge -j fdb show";
/// LuCI's package manager.
pub const MANAGER: &str = "/usr/libexec/package-manager-call";
/// Where LuCI signs in.
const LUCI: &str = "/cgi-bin/luci/";
/// How long, in seconds, the command's apply waits for its confirm, which follows at once.
const SAVE_WITHIN: u64 = 30;

/// Whether every package is installed, as `at`'s files tell it.
pub async fn installed(ubus: &mut Ubus, at: Ipv4Addr) -> Result<bool, Failure> {
    for path in INSTALLED {
        match ubus.call(at, "file", "stat", json!({ "path": path })).await {
            Ok(_) => {}
            Err(Error::Status(4)) => return Ok(false),
            Err(e) => return Err(e.failure("couldn't tell whether its forwarding-table reader is installed")),
        }
    }
    Ok(true)
}

/// Its forwarding table, read in `ubus`'s session at `at`, LuCI signed in to as root with
/// `password`: `None` while a package is missing.
pub async fn read(ubus: &mut Ubus, at: Ipv4Addr, password: &str) -> Result<Option<Vec<Learned>>, Failure> {
    if !installed(ubus, at).await? {
        return Ok(None);
    }
    keep_command(ubus, at).await?;
    let mut luci = ubus.web.alongside();
    let fields = form(&[("luci_username", crate::ROOT), ("luci_password", password)]);
    luci.request(at, "POST", LUCI, Some(&fields)).await?;
    let answer = luci
        .request(at, "GET", &format!("{LUCI}admin/system/commands/run/{COMMAND}"), None)
        .await?
        .ok_or_else(|| Failure::new("its forwarding table: LuCI gave no answer"))?;
    let ran: Value = serde_json::from_str(answer.trim())
        .map_err(|_| Failure::new("its forwarding table: LuCI didn't run the command"))?;
    if ran["exitcode"] != 0 {
        return Err(Failure::new(format!("its forwarding table: {LINE} failed: {}", ran["stderr"])));
    }
    let table: Value = serde_json::from_str(ran["stdout"].as_str().unwrap_or_default())
        .map_err(|_| Failure::new(format!("its forwarding table: {LINE} told no JSON")))?;
    Ok(Some(learned(&table)))
}

/// Keeps [`COMMAND`] in `luci` as [`LINE`], saved: written again where it differs.
async fn keep_command(ubus: &mut Ubus, at: Ipv4Addr) -> Result<(), Failure> {
    let kept = section(ubus, at, "luci", COMMAND).await?;
    if kept.as_ref().is_some_and(|s| s[".type"] == "command" && s["command"] == LINE) {
        return Ok(());
    }
    let failed = |e: Error| e.failure("couldn't keep its forwarding table's command");
    if kept.is_some() {
        ubus.call(at, "uci", "delete", json!({ "config": "luci", "section": COMMAND })).await.map_err(failed)?;
    }
    let values = json!({ "name": "Forwarding table (Wrenway)", "command": LINE });
    ubus.call(at, "uci", "add", json!({ "config": "luci", "type": "command", "name": COMMAND, "values": values }))
        .await
        .map_err(failed)?;
    // Saved as LuCI saves: root may apply and confirm, not commit.
    ubus.call(at, "uci", "apply", json!({ "rollback": true, "timeout": SAVE_WITHIN })).await.map_err(failed)?;
    ubus.call(at, "uci", "confirm", json!({})).await.map_err(failed)?;
    Ok(())
}

/// What `bridge -j fdb show` (`table`) tells each front port learned, each hardware address once: an
/// entry on a bridge port (`master`), or one the switch's hardware learned (`self`), not a permanent
/// or static one (its own, and multicast groups) nor a multicast address. A port is `lanN`, as
/// OpenWrt names a switch's front ports, or `eth0` where that is the bridge's one port, as on an
/// access point with one.
pub fn learned(table: &Value) -> Vec<Learned> {
    let mut found: BTreeMap<String, u32> = BTreeMap::new();
    for entry in table.as_array().into_iter().flatten() {
        let Some(mac) = entry["mac"].as_str().map(str::to_ascii_lowercase) else { continue };
        let Some(name) = entry["ifname"].as_str() else { continue };
        let on_bridge = entry["master"].is_string();
        let hardware = entry["flags"].as_array().is_some_and(|f| f.iter().any(|f| f == "self"));
        let port = match port_number(name) {
            Some(port) if on_bridge || hardware => port,
            None if name == "eth0" && on_bridge => 1,
            _ => continue,
        };
        let fixed = matches!(entry["state"].as_str(), Some("permanent" | "static"));
        let multicast = u8::from_str_radix(mac.get(..2).unwrap_or("01"), 16).map_or(true, |b| b & 1 == 1);
        if !fixed && !multicast {
            found.entry(mac).or_insert(port);
        }
    }
    found.into_iter().map(|(hardware_address, port)| Learned { hardware_address, port }).collect()
}

/// The switches an install runs on now, by address.
static INSTALLING: LazyLock<Mutex<BTreeSet<Ipv4Addr>>> = LazyLock::new(Mutex::default);

/// Installs both packages at `at` in `ubus`'s session, in the background, unless an install runs
/// there already: what OpenWrt's feed has for its release, through LuCI's package manager.
pub fn install(mut ubus: Ubus, at: Ipv4Addr, password: String) {
    if !INSTALLING.lock().unwrap_or_else(|p| p.into_inner()).insert(at) {
        return;
    }
    tokio::spawn(async move {
        match installing(&mut ubus, at, &password).await {
            Ok(()) => tracing::info!("the OpenWrt at {at}: its forwarding-table reader is installed"),
            Err(failure) => {
                tracing::warn!("the OpenWrt at {at}: its forwarding-table reader couldn't be installed: {failure}")
            }
        }
        INSTALLING.lock().unwrap_or_else(|p| p.into_inner()).remove(&at);
    });
}

async fn installing(ubus: &mut Ubus, at: Ipv4Addr, password: &str) -> Result<(), Failure> {
    manage(ubus, at, &["update"]).await?;
    let mut params = vec!["install"];
    params.extend(PACKAGES);
    // luci-app-commands reloads rpcd as it installs, which can cut its own call off unanswered: what
    // is installed tells.
    let installed_now = manage(ubus, at, &params).await;
    if let Err(failure) = installed_now
        && !installed(ubus, at).await.unwrap_or(false)
    {
        return Err(failure);
    }
    // A session gets what the new packages grant only when it signs in.
    match ubus.login(at, crate::ROOT, password).await {
        Ok(Some(_)) => keep_command(ubus, at).await,
        Ok(None) => Err(Failure::new("it refused the password once installed")),
        Err(e) => Err(e.failure("couldn't sign in again once installed")),
    }
}

/// LuCI's package manager with `params`: done, or what it said.
async fn manage(ubus: &mut Ubus, at: Ipv4Addr, params: &[&str]) -> Result<(), Failure> {
    let what = params.join(" ");
    let ran = ubus
        .call(at, "file", "exec", json!({ "command": MANAGER, "params": params }))
        .await
        .map_err(|e| e.failure(&format!("its package manager's {what}")))?;
    managed(&ran).map_err(|why| Failure::new(format!("its package manager's {what}: {why}")))
}

/// What LuCI's package manager told, run as `ran` (`file exec`'s answer): its JSON, `code` 0 when
/// done.
pub fn managed(ran: &Value) -> Result<(), String> {
    let told: Value = serde_json::from_str(ran["stdout"].as_str().unwrap_or_default())
        .map_err(|_| format!("it told nothing ({})", ran["stderr"].as_str().unwrap_or_default().trim()))?;
    match told["code"].as_i64() {
        Some(0) => Ok(()),
        code => Err(format!(
            "{} ({})",
            told["stderr"].as_str().unwrap_or("it failed").trim(),
            code.map_or("no code".into(), |c| format!("code {c}"))
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_front_port_learned_counts_and_its_own_and_multicast_addresses_dont() {
        let table = json!([
            {"mac":"33:33:00:00:00:01","ifname":"lan1","flags":["self"],"state":"permanent"},
            {"mac":"C2:DC:E5:6F:05:83","ifname":"lan1","vlan":1,"flags":[],"master":"switch","state":""},
            {"mac":"02:00:00:00:00:32","ifname":"lan2","vlan":1,"flags":[],"master":"switch","state":"permanent"},
            {"mac":"02:00:00:00:00:fe","ifname":"lan4","vlan":99,"flags":["extern_learn"],"master":"switch"},
            {"mac":"02:00:00:00:00:fe","ifname":"lan4","vlan":1,"flags":[],"master":"switch","state":""},
            {"mac":"02:00:00:00:00:07","ifname":"lan3","vlan":1,"flags":["self"]},
            {"mac":"02:00:00:00:00:08","ifname":"lan3","flags":["self"],"state":"static"},
            {"mac":"02:00:00:00:00:31","ifname":"switch","vlan":1,"flags":[],"master":"switch","state":""},
            {"mac":"01:00:5e:00:00:01","ifname":"lan2","flags":[],"master":"switch","state":""},
            {"mac":"02:00:00:00:00:09","ifname":"tap0","flags":["self"]}
        ]);
        let learned: Vec<(String, u32)> =
            super::learned(&table).into_iter().map(|l| (l.hardware_address, l.port)).collect();
        assert_eq!(
            learned,
            [("02:00:00:00:00:07".into(), 3), ("02:00:00:00:00:fe".into(), 4), ("c2:dc:e5:6f:05:83".into(), 1)]
        );
    }

    #[test]
    fn eth0_is_port_1_where_it_is_on_the_bridge() {
        let table = json!([
            {"mac":"02:00:00:00:00:05","ifname":"eth0","flags":[],"master":"br-lan","state":""},
            {"mac":"02:00:00:00:00:06","ifname":"eth0","flags":["self"]}
        ]);
        assert_eq!(learned(&table), [Learned { hardware_address: "02:00:00:00:00:05".into(), port: 1 }]);
    }

    #[test]
    fn the_package_manager_is_done_at_code_0_and_says_why_otherwise() {
        let ran = |stdout: &str| json!({ "code": 0, "stdout": stdout });
        assert_eq!(managed(&ran(r#"{ "code": 0, "pkmcmd": "apk update ", "stdout": "OK" }"#)), Ok(()));
        let failed = r#"{ "code": 1, "pkmcmd": "apk update ", "stderr": "WARNING: fetching failed\n" }"#;
        assert_eq!(managed(&ran(failed)), Err("WARNING: fetching failed (code 1)".into()));
        assert!(managed(&json!({ "code": 0, "stdout": "" })).is_err());
    }
}
