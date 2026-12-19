//! The household Wi-Fi on an adopted unit, kept as the router says: one network on every radio,
//! WPA2 with the household password, bridged onto the uplink's untagged LAN (VLAN 1), with 802.11r
//! in the mobility domain the OpenWrt access points use where the unit takes it. Off until the
//! appliance is activated.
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
    cli::{Block, Config},
    running,
    ssh::Shell,
};

/// The driver's own profiles.
pub const PROFILE: &str = "wrenway";
/// The 802.11r mobility domain of the OpenWrt access points (`mobility_domain` `5752`, in hex).
pub const MOBILITY_DOMAIN: u16 = 0x5752;
/// The household network's VLAN on the uplink: the LAN, untagged.
const LAN: u16 = 1;

/// What the household network is to be on this unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub name: String,
    pub password: String,
    pub active: bool,
    pub fast_handover: bool,
}

/// `text` as one word of a CLI command: as it is when it has no space, in double quotes when it
/// has; refused when it has a character the CLI may take for something else (`?` asks for help, `;`
/// and `|` end a command, `!` starts a comment) or one it can't be told in quotes.
pub fn word(text: &str, what: &str) -> Result<String, Failure> {
    if let Some(c) =
        text.chars().find(|c| c.is_control() || matches!(c, '"' | '\'' | '\\' | '?' | ';' | '|' | '!' | '#'))
    {
        return Err(Failure::new(format!("its CLI can't take a {what} with {c:?} in it")));
    }
    if text.starts_with(' ') || text.ends_with(' ') || text.contains("  ") {
        return Err(Failure::new(format!("its CLI can't take a {what} that starts or ends with a space, or has two")));
    }
    Ok(if text.contains(' ') { format!("\"{text}\"") } else { text.to_string() })
}

/// A value as the running configuration shows it, its quotes, if any, left out.
fn unquoted(value: &str) -> &str {
    value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value)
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
    /// The security profile: its mode, key or 802.11r.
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

/// Whether 802.11r is on in the security profile, in the mobility domain.
pub fn fast_handover_on(config: &Config) -> bool {
    config.block(&format!("wlan-security-profile {PROFILE}")).is_some_and(|block| {
        block.has("dot11r activate") && block.value("dot11r mob-domain-id") == Some(&MOBILITY_DOMAIN.to_string())
    })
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
        differs.security = !key
            || security.is_none_or(|block| {
                block.value("mode") != Some("wpa2")
                    || block.value("encrypted-wpa-psk").is_none()
                    || (wanted.fast_handover && !fast_handover_on(config))
                    || (!wanted.fast_handover && block.has("dot11r activate"))
            });
        differs.ssid = !key
            || ssid.is_none_or(|block| {
                block.value("ssid").map(unquoted) != Some(wanted.name.as_str())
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

/// Brings the unit's household network to what `house` says, and saves it when anything changed.
/// Gives what was applied, and whether 802.11r is on.
pub async fn reconcile(
    shell: &mut Shell,
    house: &HouseholdWifi,
    fast_handover: bool,
) -> Result<(WifiApplied, bool), Failure> {
    let wanted =
        Wanted { name: house.name.clone(), password: house.password.clone(), active: house.active, fast_handover };
    let config = running(shell).await?;
    if let Some((slot, name)) = others(&config).into_iter().next() {
        return Err(Failure::new(format!(
            "its radio {slot} carries another network, {name}, which the router doesn't remove: remove it on the access point"
        )));
    }
    let todo = differs(&config, &wanted);
    // Its login page off the internet, as its adoption left it, put back if it was moved by hand.
    let login = crate::login_moved(&config).is_err();
    if !todo.any() && !login {
        let on = fast_handover_on(&config);
        return Ok((WifiApplied { changed: false, group_vlans: false, fast_handover: on }, on));
    }
    if login {
        shell.run(&format!("manager ap login-ip {}", crate::LOGIN_ADDRESS)).await?;
    }
    if wanted.active {
        let name = word(&wanted.name, "Wi-Fi name")?;
        let key = word(&wanted.password, "Wi-Fi password")?;
        if wanted.name.is_empty() || wanted.name.len() > 32 {
            return Err(Failure::new("its Wi-Fi name must be 1 to 32 bytes"));
        }
        if !(8..=63).contains(&wanted.password.len()) {
            return Err(Failure::new("its Wi-Fi password must be 8 to 63 characters"));
        }
        let mut config = config;
        if todo.security {
            shell.run(&format!("wlan-security-profile {PROFILE}")).await?;
            shell.run("mode wpa2").await?;
            shell.run(&format!("wpa-psk {key}")).await?;
            if wanted.fast_handover {
                // Unproven on the unit: its help lists both. A unit that refuses them goes without.
                let on = shell.run("dot11r activate").await.is_ok()
                    && shell.run(&format!("dot11r mob-domain-id {MOBILITY_DOMAIN}")).await.is_ok();
                if !on {
                    tracing::warn!("the access point at {} refused 802.11r", shell.at);
                    let _ = shell.run("no dot11r activate").await;
                }
            }
            shell.run("exit").await?;
            config = running(shell).await?;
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
    let on = fast_handover_on(&config);
    let check = Wanted { fast_handover: wanted.fast_handover && on, ..wanted.clone() };
    let left = differs(&config, &check);
    if left.any() {
        return Err(Failure::new(format!("its Wi-Fi isn't as set after setting it: {left:?}")));
    }
    crate::settled(&config).map_err(Failure::new)?;
    shell.run("write").await?;
    Ok((WifiApplied { changed: true, group_vlans: false, fast_handover: on }, on))
}
