//! An adopted OpenWrt's forwarding table (#214). Root's ubus session can't read it, and can't add
//! an ACL that would let it, so the router installs OpenWrt's own packages from its feed, through
//! LuCI's package manager (`package-manager-call`, run over ubus's `file exec`): `ip-bridge`, whose
//! `bridge -j fdb show` lists the table, and `luci-app-commands`, LuCI's Custom Commands, which runs
//! a command kept in UCI's `luci` for a signed-in LuCI session. With them, where its guard needs it,
//! comes `kmod-nft-bridge` ([`crate::guard`]). A package of the router's own is no option: apk
//! refuses an uploaded one (`UNTRUSTED signature`).
//!
//! - **Read**: the command [`COMMAND`] is kept in `luci` (written again where it differs), LuCI is
//!   signed in to with its own form, and the command run at `admin/system/commands/run`, posted with
//!   the session's token, which LuCI's pages carry ([`token`]) and which it requires since
//!   2026-12-30 (#501). What a bridge port learned is the table ([`learned`]); the switch's own and
//!   multicast addresses aren't.
//! - **Installed on sight** ([`install`]): a read that finds a package missing, after the adoption
//!   or after a firmware upgrade wiped them, installs what is missing in the background, never
//!   waited on, and not while the switch's settings change ([`changing`]); after a failed install,
//!   none for [`RETRY_AFTER`]. Until then, bursts locate who is behind it (#221).

use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wrenway_adoption::{
    Failure, Learned, Reach, Unread,
    http::{Web, form},
};

use crate::{
    OpenWrt,
    read::port_number,
    section,
    ubus::{Error, Ubus},
};

/// The packages the table is read with, each with its file that tells it is installed.
pub const READER: [(&str, &str); 2] =
    [("ip-bridge", "/usr/sbin/bridge"), ("luci-app-commands", "/usr/share/ucode/luci/controller/commands.uc")];
/// The name of the command's section in `luci`.
pub const COMMAND: &str = "wrenway_fdb";
/// The command: the forwarding table, as JSON.
pub const LINE: &str = "/usr/sbin/bridge -j fdb show";
/// LuCI's package manager.
pub const MANAGER: &str = "/usr/libexec/package-manager-call";
/// Where LuCI signs in.
const LUCI: &str = "/cgi-bin/luci/";
/// LuCI's Custom Commands, under [`LUCI`].
const COMMANDS: &str = "admin/system/commands";
/// How many times an install whose call went unanswered is made ([`install_these`]).
const TRIES: usize = 3;
/// How long after a failed install the next is tried.
pub const RETRY_AFTER: Duration = Duration::from_secs(600);

/// Which of `packages` aren't installed at `at`, as their files tell it.
pub async fn missing(
    ubus: &mut Ubus,
    at: Ipv4Addr,
    packages: &[(&'static str, &str)],
) -> Result<Vec<&'static str>, Failure> {
    let mut missing = Vec::new();
    for (package, path) in packages {
        match ubus.call(at, "file", "stat", json!({ "path": path })).await {
            Ok(_) => {}
            Err(Error::Status(4)) => missing.push(*package),
            Err(e) => return Err(e.failure("couldn't tell whether its packages are installed")),
        }
    }
    Ok(missing)
}

/// Held while an OpenWrt's settings are applied or its packages installed, one at a time (`key`: its
/// address and HTTPS port). rpcd refuses an apply while another's rollback is pending, or lets one
/// without a rollback do nothing; and an install that reloads rpcd drops a pending rollback.
pub fn changing(key: SocketAddrV4) -> Arc<tokio::sync::Mutex<()>> {
    static CHANGING: LazyLock<Mutex<BTreeMap<SocketAddrV4, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    CHANGING.lock().unwrap_or_else(|p| p.into_inner()).entry(key).or_default().clone()
}

/// Its forwarding table, read in `ubus`'s session at `at` (`key`: [`changing`]), LuCI signed in to
/// as root with `password`: `None` while a package is missing. An empty one is none: the router's
/// own address is learned on its uplink.
pub async fn read(
    ubus: &mut Ubus,
    at: Ipv4Addr,
    key: SocketAddrV4,
    password: &str,
) -> Result<Option<Vec<Learned>>, Failure> {
    if !missing(ubus, at, &READER).await?.is_empty() {
        return Ok(None);
    }
    if !is_kept(ubus, at, &TABLE).await? {
        let changing = changing(key);
        let Ok(_changing) = changing.try_lock() else {
            return Err(Failure::new("its forwarding table's command waits while its settings change"));
        };
        keep(ubus, at, &TABLE).await?;
    }
    let told = run(ubus, at, password, &TABLE).await?;
    let table: Value =
        serde_json::from_str(&told).map_err(|_| Failure::new(format!("its forwarding table: {LINE} told no JSON")))?;
    let learned = learned(&table);
    if learned.is_empty() {
        return Err(Failure::new(format!("its forwarding table: {LINE} told no address learned")));
    }
    Ok(Some(learned))
}

/// A command the router keeps in `luci`, for LuCI's Custom Commands to run.
pub struct Command {
    /// The name of its section.
    pub section: &'static str,
    /// What LuCI lists it as.
    pub name: &'static str,
    pub line: &'static str,
    /// What it is for, for a failure's words.
    pub what: &'static str,
    /// Whether it is run with arguments of the router's, which LuCI quotes for the shell.
    pub arguments: bool,
}

/// [`LINE`], kept as [`COMMAND`].
const TABLE: Command = Command {
    section: COMMAND,
    name: "Forwarding table (Wrenway)",
    line: LINE,
    what: "its forwarding table",
    arguments: false,
};

/// Whether `command` is kept in `luci` as it is to be, private, and taking arguments only where it does.
pub async fn is_kept(ubus: &mut Ubus, at: Ipv4Addr, command: &Command) -> Result<bool, Failure> {
    let unset = |s: &Value, option: &str| s.get(option).is_none_or(|v| v == "0");
    let kept = section(ubus, at, "luci", command.section).await?;
    Ok(kept.is_some_and(|s| {
        s[".type"] == "command"
            && s["command"] == command.line
            && unset(&s, "public")
            && unset(&s, "param") != command.arguments
    }))
}

/// Keeps `command` in `luci`, saved, in place of what its section holds: with [`changing`] held.
pub async fn keep(ubus: &mut Ubus, at: Ipv4Addr, command: &Command) -> Result<(), Failure> {
    let failed = |e: Error| e.failure(&format!("couldn't keep the command for {}", command.what));
    if section(ubus, at, "luci", command.section).await?.is_some() {
        ubus.call(at, "uci", "delete", json!({ "config": "luci", "section": command.section }))
            .await
            .map_err(failed)?;
    }
    let mut values = json!({ "name": command.name, "command": command.line });
    if command.arguments {
        values["param"] = json!("1");
    }
    let add = json!({ "config": "luci", "type": "command", "name": command.section, "values": values });
    ubus.call(at, "uci", "add", add).await.map_err(failed)?;
    // Saved at once, as the Wi-Fi is: root may apply, not commit, and nothing waits on a rollback.
    ubus.call(at, "uci", "apply", json!({ "rollback": false })).await.map_err(failed)?;
    Ok(())
}

/// Runs the kept `command`, LuCI signed in to as root with `password`: what it told.
pub async fn run(ubus: &Ubus, at: Ipv4Addr, password: &str, command: &Command) -> Result<String, Failure> {
    Luci::sign_in(ubus, at, password).await?.run(command, "").await
}

/// LuCI, signed in to as root, for the commands kept in `luci`.
pub struct Luci {
    web: Web,
    at: Ipv4Addr,
    token: String,
}

impl Luci {
    pub async fn sign_in(ubus: &Ubus, at: Ipv4Addr, password: &str) -> Result<Luci, Failure> {
        let mut web = ubus.web.alongside();
        let fields = form(&[("luci_username", crate::ROOT), ("luci_password", password)]);
        web.request(at, "POST", LUCI, Some(&fields)).await?;
        let page = web.request(at, "GET", &format!("{LUCI}{COMMANDS}"), None).await?;
        let page = page.ok_or_else(|| Failure::new("LuCI gave no answer"))?;
        let token = token(&page).ok_or_else(|| Failure::new("LuCI's page has no token to run a command with"))?;
        Ok(Luci { web, at, token: token.to_string() })
    }

    /// The same session, for a command that takes up to `answer`.
    pub fn waiting(self, answer: Duration) -> Luci {
        Luci { web: self.web.waiting(answer), ..self }
    }

    /// Runs the kept `command` with `argument`, if any, as LuCI's own page does: what it told.
    pub async fn run(&mut self, command: &Command, argument: &str) -> Result<String, Failure> {
        let Command { section, name, what, .. } = command;
        let mut fields = vec![("token", self.token.as_str())];
        if !argument.is_empty() {
            fields.push(("args", argument));
        }
        let target = format!("{LUCI}{COMMANDS}/run/{section}");
        let answer = self.web.request(self.at, "POST", &target, Some(&form(&fields))).await?;
        let answer = answer.ok_or_else(|| Failure::new(format!("{what}: LuCI gave no answer")))?;
        let ran: Value = serde_json::from_str(answer.trim())
            .map_err(|_| Failure::new(format!("{what}: LuCI didn't run the command")))?;
        if ran["exitcode"] != 0 {
            return Err(Failure::new(format!("{what}: {name} failed: {}", ran["stderr"])));
        }
        Ok(ran["stdout"].as_str().unwrap_or_default().to_string())
    }
}

/// A session at `reach` signed in with `password`, with `packages` installed and `command` kept, both
/// put in place first where they aren't. It waits its turn while its settings change.
pub async fn ready(
    driver: &OpenWrt,
    reach: &Reach,
    password: &str,
    packages: &[(&'static str, &'static str)],
    command: &Command,
) -> Result<Ubus, Failure> {
    let at = reach.at;
    let changing = changing(driver.key(at));
    let _changing = changing.lock().await;
    let signed_in = async || match driver.signed_in(reach, password).await {
        Ok(ubus) => Ok(ubus),
        Err(Unread::Password) => Err(Failure::refused("it refuses the password the router gave it")),
        Err(Unread::OtherPin) => Err(Failure::new("it shows another identity key")),
        Err(Unread::NoAnswer(why)) => Err(Failure::new(why)),
    };
    let mut ubus = signed_in().await?;
    let missing = missing(&mut ubus, at, packages).await?;
    if !missing.is_empty() {
        let packages: Vec<_> = packages.iter().copied().filter(|(package, _)| missing.contains(package)).collect();
        installing(&mut driver.manager(reach), at, password, &packages).await?;
        tracing::info!("the OpenWrt at {at}: {} installed for {}", missing.join(", "), command.what);
        // The install reloads rpcd, which may forget the session.
        ubus = signed_in().await?;
    }
    if !is_kept(&mut ubus, at, command).await? {
        keep(&mut ubus, at, command).await?;
    }
    Ok(ubus)
}

/// The session's token on a `page` LuCI serves it (`"token": "619f…"` in the page's `L`), which it
/// takes a form with, against forged ones.
fn token(page: &str) -> Option<&str> {
    page.split("\"token\"").skip(1).find_map(|after| {
        let value = after.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
        let token = &value[..value.find('"')?];
        (!token.is_empty() && token.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(token)
    })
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
        // A whole hardware address, not a multicast one.
        let octets: Vec<Option<u8>> =
            mac.split(':').map(|o| (o.len() == 2).then(|| u8::from_str_radix(o, 16).ok()).flatten()).collect();
        let unicast = octets.len() == 6 && octets.iter().all(Option::is_some) && octets[0].is_some_and(|b| b & 1 == 0);
        if !fixed && unicast {
            found.entry(mac).or_insert(port);
        }
    }
    found.into_iter().map(|(hardware_address, port)| Learned { hardware_address, port }).collect()
}

/// When an install last failed, by switch ([`changing`]'s key).
static FAILED: LazyLock<Mutex<BTreeMap<SocketAddrV4, Instant>>> = LazyLock::new(Mutex::default);

/// Installs `packages` at `at` (`key`: [`changing`]) in the background, signed in as root with
/// `password` in `ubus`, a client that waits for the package manager: what OpenWrt's feed has for
/// its release, through LuCI's package manager. Not while its settings change or another install
/// runs there, nor within [`RETRY_AFTER`] of a failed one: `None` then, else what ends with it.
pub fn install(
    mut ubus: Ubus,
    at: Ipv4Addr,
    key: SocketAddrV4,
    password: String,
    packages: Vec<(&'static str, &'static str)>,
) -> Option<JoinHandle<()>> {
    if FAILED.lock().unwrap_or_else(|p| p.into_inner()).get(&key).is_some_and(|when| when.elapsed() < RETRY_AFTER) {
        return None;
    }
    let changing = changing(key).try_lock_owned().ok()?;
    Some(tokio::spawn(async move {
        let _changing = changing;
        let names: Vec<&str> = packages.iter().map(|(package, _)| *package).collect();
        let names = names.join(", ");
        match installing(&mut ubus, at, &password, &packages).await {
            Ok(()) => {
                FAILED.lock().unwrap_or_else(|p| p.into_inner()).remove(&key);
                tracing::info!("the OpenWrt at {at}: {names} installed");
            }
            Err(failure) => {
                FAILED.lock().unwrap_or_else(|p| p.into_inner()).insert(key, Instant::now());
                tracing::warn!("the OpenWrt at {at}: its packages aren't all installed: {failure}");
            }
        }
    }))
}

/// Installs `packages`, and waits until they are in, or why they aren't: with [`changing`] held.
pub async fn installing(
    ubus: &mut Ubus,
    at: Ipv4Addr,
    password: &str,
    packages: &[(&'static str, &'static str)],
) -> Result<(), Failure> {
    sign_in(ubus, at, password).await?;
    match manage(ubus, at, &["update"]).await {
        Ok(()) => {}
        // One that failed may have failed for one feed alone: the install tells.
        Err(Unmanaged::Told(failure)) => tracing::info!("the OpenWrt at {at}: {failure}"),
        // One that outlasted rpcd's 30 seconds finds no feed in time, and an install would wait as
        // long for each: none is tried until later.
        Err(Unmanaged::Unanswered(failure)) => return Err(failure),
    }
    // The reader's packages apart from the guard's module: one that can't be installed keeps
    // neither of the others out.
    let (reader, module): (Vec<&str>, Vec<&str>) =
        packages.iter().map(|(package, _)| *package).partition(|p| READER.iter().any(|(r, _)| r == p));
    let mut failed = None;
    for group in [reader, module].into_iter().filter(|g| !g.is_empty()) {
        match install_these(ubus, at, password, &group).await {
            Ok(()) => {}
            Err(Unmanaged::Told(failure)) => {
                // apk keeps what it was asked to add, even refused, and asks for it again with every
                // later add: taken back out, it keeps no other out.
                let mut params = vec!["remove"];
                params.extend(&group);
                let _ = manage(ubus, at, &params).await;
                failed.get_or_insert(failure);
            }
            // The package manager may still run it: nothing more is queued behind it.
            Err(Unmanaged::Unanswered(failure)) => return Err(failure),
        }
    }
    failed.map_or(Ok(()), Err)
}

/// Installs `packages` in one call, signed in afresh: luci-app-commands reloads rpcd as it
/// installs. One that went unanswered (rpcd answers no `file exec` after 30 seconds) is made
/// again: the package manager runs one at a time, so the call waits for the one before.
async fn install_these(ubus: &mut Ubus, at: Ipv4Addr, password: &str, packages: &[&str]) -> Result<(), Unmanaged> {
    let mut params = vec!["install"];
    params.extend(packages);
    let mut unanswered = Failure::new("its package manager never answered");
    for attempt in 0..TRIES {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        match ubus.login(at, crate::ROOT, password).await {
            Ok(Some(_)) => {}
            Ok(None) => return Err(Unmanaged::Told(Failure::new("it refused the password"))),
            Err(Error::OtherPin) => return Err(Unmanaged::Told(Failure::new("it showed another identity key"))),
            Err(e) => {
                unanswered = e.failure("couldn't sign in again");
                continue;
            }
        }
        match manage(ubus, at, &params).await {
            Err(Unmanaged::Unanswered(failure)) => unanswered = failure,
            done => return done,
        }
    }
    Err(Unmanaged::Unanswered(unanswered))
}

async fn sign_in(ubus: &mut Ubus, at: Ipv4Addr, password: &str) -> Result<(), Failure> {
    match ubus.login(at, crate::ROOT, password).await {
        Ok(Some(_)) => Ok(()),
        Ok(None) => Err(Failure::new("it refused the password")),
        Err(e) => Err(e.failure("couldn't sign in")),
    }
}

/// Why LuCI's package manager isn't done.
enum Unmanaged {
    /// It told why.
    Told(Failure),
    /// Its call went unanswered: it may still run.
    Unanswered(Failure),
}

/// LuCI's package manager with `params`: done, or why not.
async fn manage(ubus: &mut Ubus, at: Ipv4Addr, params: &[&str]) -> Result<(), Unmanaged> {
    let what = params.join(" ");
    let ran = ubus.call(at, "file", "exec", json!({ "command": MANAGER, "params": params })).await.map_err(|e| {
        // No answer, or rpcd's own timeout (7): it may still run.
        let unanswered = matches!(e, Error::NoAnswer(_) | Error::Status(7));
        let failure = e.failure(&format!("its package manager's {what}"));
        if unanswered { Unmanaged::Unanswered(failure) } else { Unmanaged::Told(failure) }
    })?;
    managed(&ran).map_err(|why| Unmanaged::Told(Failure::new(format!("its package manager's {what}: {why}"))))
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
            {"mac":"02:00:00:00:00:09","ifname":"tap0","flags":["self"]},
            {"mac":"02:00:00:00:0a","ifname":"lan2","flags":[],"master":"switch","state":""}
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
    fn the_sessions_token_is_read_from_luci_s_page() {
        let page = r#"<script>L = new LuCI({ "media": "\/luci-static", "token": "619f40654d1bf43b", "apply_holdoff": 4 });</script>"#;
        assert_eq!(token(page), Some("619f40654d1bf43b"));
        assert_eq!(token("<form>Authorization Required</form>"), None);
        assert_eq!(token(r#"{ "token": null, "x": "y" }"#), None);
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
