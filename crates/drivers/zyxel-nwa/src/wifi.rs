//! The household Wi-Fi on an adopted unit, kept as the router says: one network on every radio,
//! WPA2 with the household password, bridged onto the uplink's untagged LAN (VLAN 1). Off until the
//! appliance is activated.
//!
//! No 802.11r: on `V7.10(ACGE.4)`, `dot11r activate` and `dot11r mob-domain-id` in a WPA2-PSK
//! security profile were taken without an error, and after `write` and a restart the network
//! beaconed open, with no RSN element, while `show wlan-security-profile` still said `wpa2`; the
//! running configuration had lost `mode wpa2`, and its `encrypted-wpa-psk` wasn't always there.
//! `no dot11r activate` and a restart didn't bring the security back; sending `mode wpa2` and
//! `wpa-psk` again did, at once. So the router never sends a `dot11r` line, tells whether a network
//! is secured by its profile's lines in `show running-config` alone, never by `show
//! wlan-security-profile`, and sends `mode wpa2` and `wpa-psk` last of any change to the profile.
//!
//! It lives in profiles of the driver's own, `wrenway`, beside the factory's `default` ones, which
//! are left as they are. Every reconciliation reads the running configuration, changes only what
//! differs (an edit by hand is put back), and saves with `write` when it changed anything: an
//! adopted unit is confirmed already, and the router's confirm window on a new name or password is
//! the router's own.
//!
//! The unit never shows the Wi-Fi password, only its encrypted form: the SSID profile's
//! description keeps a digest of the password the router set and of that encrypted form, so a
//! password changed by hand is told by its encrypted form changing.

use wrenway_adoption::{Failure, HouseholdWifi, WifiApplied};

use crate::{
    cli::{Block, Config, Mode},
    running,
    ssh::Shell,
};

/// The driver's own profiles.
pub const PROFILE: &str = "wrenway";
/// The household network's VLAN on the uplink: the LAN, untagged.
const LAN: u16 = 1;

/// What the household network is to be on this unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub password: String,
    pub active: bool,
}

/// The Wi-Fi name as the rest of `ssid`'s line. The unit takes the rest of the line as it is:
/// quotes and backslashes are part of the name (a name sent in quotes was broadcast with them), and
/// `show running-config` gives it back as the rest of its line. Refused: what no line can carry as it
/// is (a space at either end, a line break or another control character), and `?`, which the CLI
/// answers with its help.
pub fn name_line(name: &str) -> Result<&str, Failure> {
    if name.is_empty() || name.len() > 32 {
        return Err(Failure::new("its Wi-Fi name must be 1 to 32 bytes"));
    }
    if name.starts_with(char::is_whitespace) || name.ends_with(char::is_whitespace) {
        return Err(Failure::new("the access point can't take a Wi-Fi name that starts or ends with a space"));
    }
    if name.chars().any(char::is_control) {
        return Err(Failure::new("the access point can't take a Wi-Fi name with a line break or a tab"));
    }
    if name.contains('?') {
        return Err(Failure::new("the access point can't take a Wi-Fi name with a question mark"));
    }
    Ok(name)
}

/// The Wi-Fi password as the one word after `wpa-psk`. A password with a space is refused: no
/// capture shows how `wpa-psk` takes one, and quotes would be part of it, as they are of a name.
pub fn key_word(password: &str) -> Result<&str, Failure> {
    if !(8..=63).contains(&password.len()) {
        return Err(Failure::new("its Wi-Fi password must be 8 to 63 characters"));
    }
    if password.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Failure::new("the access point can't take a Wi-Fi password with a space"));
    }
    if password.contains('?') {
        return Err(Failure::new("the access point can't take a Wi-Fi password with a question mark"));
    }
    Ok(password)
}

/// The first twelve hex digits of SHA-256 of `text`.
fn digest(text: &str) -> String {
    let hash = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    hash.as_ref()[..6].iter().map(|b| format!("{b:02x}")).collect()
}

/// The SSID profile's description: `wrenway-<password digest>-<encrypted key digest>`, the last
/// `x` where the encrypted form isn't the same twice.
pub fn description(password: &str, encrypted: Option<&str>) -> String {
    let encrypted = encrypted.map_or_else(|| "x".to_string(), digest);
    format!("{PROFILE}-{}-{encrypted}", digest(&format!("wrenway psk\0{password}")))
}

/// What differs from `wanted` in `config`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Differs {
    /// The security profile: its mode, its key, or a `dot11r` line.
    pub security: bool,
    /// The SSID profile: its name, security, forwarding, VLAN or description.
    pub ssid: bool,
    /// The radios that aren't as wanted.
    pub slots: Vec<String>,
}

impl Differs {
    pub fn any(&self) -> bool {
        self.security || self.ssid || !self.slots.is_empty()
    }
}

/// The encrypted key in the security profile, as the running configuration shows it.
pub fn encrypted_key(config: &Config) -> Option<&str> {
    config.block(&format!("wlan-security-profile {PROFILE}"))?.value("encrypted-wpa-psk")
}

/// Whether a security profile, as `show running-config` shows it, keeps its network to those with
/// the password: `mode wpa2` and an `encrypted-wpa-psk` line, and no `dot11r` line, which on this
/// firmware can leave the network open while the profile still shows `wpa2`.
pub fn secured(block: &Block) -> bool {
    block.has("mode wpa2")
        && block.value("encrypted-wpa-psk").is_some()
        && !block.body.iter().any(|line| line.starts_with("dot11r"))
}

/// Whether every network a radio that is on broadcasts is secured as [`secured`] tells, and if one
/// isn't, what that means, for people.
pub fn closed(config: &Config) -> Result<(), String> {
    let open = || Err("The household Wi-Fi is open: anyone nearby can join.".to_string());
    for (_, slot) in config.slots() {
        if !slot.has("activate") {
            continue;
        }
        for line in slot.body.iter().filter(|l| l.starts_with("ssid profile ")) {
            let Some(name) = line.split_whitespace().nth(3) else { return open() };
            let security = config.block(&format!("wlan-ssid-profile {name}")).and_then(|b| b.value("security"));
            let profile = security.and_then(|s| config.block(&format!("wlan-security-profile {s}")));
            if !profile.is_some_and(secured) {
                return open();
            }
        }
    }
    Ok(())
}

/// What in `config` isn't as `wanted`.
pub fn differs(config: &Config, wanted: &Wanted) -> Differs {
    let mut differs = Differs::default();
    if wanted.active {
        let ssid = config.block(&format!("wlan-ssid-profile {PROFILE}"));
        // The key is the one the router set while the description's digests match it and its
        // encrypted form; where the unit gives another encrypted form each time it is read, the
        // password's digest alone is compared.
        let expected = description(&wanted.password, encrypted_key(config));
        let fuzzy = description(&wanted.password, None);
        let key = ssid.and_then(|b| b.value("description")).is_some_and(|d| d == expected || d == fuzzy);
        let security = config.block(&format!("wlan-security-profile {PROFILE}"));
        differs.security = !key || !security.is_some_and(secured);
        differs.ssid = !key
            || ssid.is_none_or(|block| {
                block.value("ssid") != Some(wanted.name.as_str())
                    || block.value("security") != Some(PROFILE)
                    || block.value("data-forward") != Some("localbridge")
                    || block.value("vlan-id") != Some(&LAN.to_string())
            });
    }
    for (slot, block) in config.slots() {
        if !slot_as_wanted(block, wanted.active) {
            differs.slots.push(slot);
        }
    }
    differs
}

/// Whether no radio that is on broadcasts a network that does NAT (the factory's own does: its
/// clients would get the unit's addresses, not the router's), and if one does, which, for people.
pub fn nat_free(config: &Config) -> Result<(), String> {
    for (slot, block) in config.slots() {
        if !block.has("activate") {
            continue;
        }
        for line in block.body.iter().filter(|l| l.starts_with("ssid profile ")) {
            let Some(name) = line.split_whitespace().nth(3) else { continue };
            let forward = config.block(&format!("wlan-ssid-profile {name}")).and_then(|b| b.value("data-forward"));
            if forward != Some("localbridge") {
                return Err(format!(
                    "Its radio {slot} broadcasts the network {name}, which doesn't bridge onto the LAN."
                ));
            }
        }
    }
    Ok(())
}

/// The networks other than the household one that a radio carries, by radio: the household
/// network is the radio's first, and the router adds no other.
pub fn others(config: &Config) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (slot, block) in config.slots() {
        for line in block.body.iter().filter(|l| l.starts_with("ssid profile ")) {
            let words: Vec<&str> = line.split_whitespace().collect();
            if let [_, _, index, name] = words.as_slice()
                && *index != "1"
            {
                found.push((slot.clone(), (*name).to_string()));
            }
        }
    }
    found
}

fn slot_as_wanted(block: &Block, active: bool) -> bool {
    match active {
        true => block.has("activate") && block.value("ssid profile 1") == Some(PROFILE),
        false => !block.has("activate"),
    }
}

/// Turns radio `slot` off.
pub async fn slot_off(shell: &mut Shell, slot: &str) -> Result<(), Failure> {
    shell.run(&format!("wlan {slot}")).await?;
    shell.run("no activate").await?;
    shell.run("exit").await?;
    Ok(())
}

/// Puts the household network on radio `slot`, and turns it on.
async fn slot_on(shell: &mut Shell, slot: &str) -> Result<(), Failure> {
    shell.run(&format!("wlan {slot}")).await?;
    shell.run(&format!("ssid profile 1 {PROFILE}")).await?;
    shell.run("activate").await?;
    shell.run("exit").await?;
    Ok(())
}

/// Why the radios were turned off.
const SHUT: &str = "its Wi-Fi security didn't hold, so its radios were turned off";

/// Turns off every radio that is on, and saves that: for a network that isn't secured after
/// setting it, so nothing open is broadcast, now or after a restart.
async fn shut(shell: &mut Shell) -> Result<(), Failure> {
    // Out of a profile a refused command left it in.
    if matches!(&shell.mode, Some(Mode::Config(m)) if m != "config") {
        shell.run("exit").await?;
    }
    let config = running(shell).await?;
    for (slot, block) in config.slots() {
        if block.has("activate") {
            slot_off(shell, &slot).await?;
        }
    }
    shell.run("write").await?;
    Ok(())
}

/// Brings the unit's household network to what `house` says, and saves it when anything changed.
pub async fn reconcile(shell: &mut Shell, house: &HouseholdWifi) -> Result<WifiApplied, Failure> {
    let wanted = Wanted { name: house.name.clone(), password: house.password.clone(), active: house.active };
    let config = running(shell).await?;
    if let Some((slot, name)) = others(&config).into_iter().next() {
        return Err(Failure::new(format!(
            "its radio {slot} carries another network, {name}, which the router doesn't remove: remove it on the access point"
        )));
    }
    let todo = differs(&config, &wanted);
    // No login address holding Wi-Fi clients, as its adoption left it, removed again if set by hand.
    let login = crate::login_removed(&config).is_err();
    let unchanged = WifiApplied { changed: false, group_vlans: false, fast_handover: false };
    if !todo.any() && !login {
        return Ok(unchanged);
    }
    if login {
        shell.run(crate::NO_LOGIN_ADDRESS).await?;
    }
    if wanted.active {
        let name = name_line(&wanted.name)?;
        let key = key_word(&wanted.password)?;
        let mut config = config;
        if todo.security {
            let set = async {
                shell.run(&format!("wlan-security-profile {PROFILE}")).await?;
                // Any other change to the profile goes before these two, which come last: on this
                // firmware a later line can drop them while the profile still shows `wpa2`.
                shell.run("mode wpa2").await?;
                shell.run(&format!("wpa-psk {key}")).await?;
                shell.run("exit").await?;
                running(shell).await
            }
            .await;
            // Never on the air unsecured: read back before any radio carries it.
            match set {
                Ok(read) if read.block(&format!("wlan-security-profile {PROFILE}")).is_some_and(secured) => {
                    config = read;
                }
                _ => {
                    shut(shell).await?;
                    return Err(Failure::new(SHUT));
                }
            }
        }
        if todo.ssid {
            // The encrypted form, read twice: where it differs, it can't tell a key changed by hand.
            let again = running(shell).await?;
            let encrypted = encrypted_key(&config).filter(|e| Some(*e) == encrypted_key(&again)).map(str::to_string);
            shell.run(&format!("wlan-ssid-profile {PROFILE}")).await?;
            shell.run(&format!("ssid {name}")).await?;
            shell.run(&format!("security {PROFILE}")).await?;
            shell.run("data-forward localbridge").await?;
            shell.run(&format!("vlan-id {LAN}")).await?;
            shell.run(&format!("description {}", description(&wanted.password, encrypted.as_deref()))).await?;
            shell.run("exit").await?;
        }
        for slot in &todo.slots {
            slot_on(shell, slot).await?;
        }
    } else {
        for slot in &todo.slots {
            slot_off(shell, slot).await?;
        }
    }
    let config = running(shell).await?;
    if closed(&config).is_err() {
        shut(shell).await?;
        return Err(Failure::new(SHUT));
    }
    let left = differs(&config, &wanted);
    if left.any() {
        return Err(Failure::new(format!("its Wi-Fi isn't as set after setting it: {left:?}")));
    }
    crate::settled(&config).map_err(Failure::new)?;
    shell.run("write").await?;
    Ok(WifiApplied { changed: true, ..unchanged })
}
