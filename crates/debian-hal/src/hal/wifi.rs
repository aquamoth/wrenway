//! Local radios. Setup is an Enhanced Open transition pair on the primary radio where it serves two
//! networks at once, one open network where it serves one. Once activated the shared network
//! replaces it on every AP radio, configured for what each radio can do.
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use tokio::process::Command;

pub(super) struct Radio {
    interface: String,
    address: String,
    band: char,
    /// Whether it serves two networks at once: the setup Wi-Fi's Enhanced Open pair.
    pub(super) pair: bool,
    /// Whether it surveys its channels ([`surveys`]): without, it runs on a fixed channel.
    pub(super) survey: bool,
    /// Whether devices join it while fast handover is announced ([`fast_handover`]): without, the
    /// household Wi-Fi is plain WPA2.
    pub(super) fast_handover: bool,
    /// The standards it lists for its band.
    standards: Standards,
    /// Whether rfkill keeps it from sending: hostapd refuses at once then.
    blocked: bool,
}

/// The standards a radio lists for the band it runs on ([`standards`]): each is switched on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Standards {
    /// 802.11n: it lists HT capabilities.
    n: bool,
    /// 802.11ac: it lists VHT capabilities, on 5 GHz.
    ac: bool,
    /// 80 MHz on 5 GHz: VHT, and HT40 under it.
    wide: bool,
}

/// The fixed channel of a radio that doesn't survey its channels, by its band: one of 1, 6 and 11 on
/// 2.4 GHz, never 12 or 13, which not every country allows; the lowest on 5 GHz.
fn fixed_channel(band: char) -> u8 {
    match band {
        'g' => 6,
        _ => 36,
    }
}

// A combination can have multiple quotas. Only the one containing AP
// counts, even when managed and AP/VLAN precede it on the same line.
fn simultaneous_aps(caps: &str) -> bool {
    caps.split("#{").skip(1).any(|clause| {
        let Some((modes, limit)) = clause.split_once('}') else {
            return false;
        };
        modes.split(',').any(|m| m.trim() == "AP")
            && limit
                .trim_start()
                .strip_prefix("<=")
                .and_then(|n| n.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse::<u32>().ok())
                .is_some_and(|n| n >= 2)
    })
}

/// The band a radio is given: 2.4 GHz when it lists channel 1, 5 GHz otherwise. `iw` prints the
/// frequency as `2412 MHz` or, since it shows fractions, as `2412.0 MHz`.
fn band(caps: &str) -> char {
    let lists_channel_1 = caps.lines().any(|l| {
        let l = l.trim_start();
        l.starts_with("* 2412 MHz") || l.starts_with("* 2412.0 MHz")
    });
    if lists_channel_1 { 'g' } else { 'a' }
}

/// Whether an interface serves its network, by what `iw dev … info` says of it. The `ssid` line is
/// there only while it does: an interface is `type AP` with a channel already while hostapd selects
/// one, and hostapd that then gives up leaves it with neither a network nor a failed unit.
fn serving(info: &str) -> bool {
    let has = |start: &str| info.lines().any(|l| l.trim_start().starts_with(start));
    info.lines().any(|l| l.trim() == "type AP") && has("channel ") && has("ssid ")
}

/// The standards `caps` (what `iw phy … info` says) lists for `band`: those of the band section that
/// lists a channel of it. 802.11ac only on 5 GHz.
fn standards(caps: &str, band: char) -> Standards {
    let mut sections: Vec<Vec<&str>> = Vec::new();
    for line in caps.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Band ") && trimmed.ends_with(':') {
            sections.push(Vec::new());
        } else if line.starts_with('\t') && !line.starts_with("\t\t") {
            // Another part of the listing at the band's own depth, such as its commands.
            sections.push(Vec::new());
        } else if let Some(section) = sections.last_mut() {
            section.push(trimmed);
        }
    }
    let of_the_band = |section: &&Vec<&str>| {
        section.iter().any(|l| {
            let Some(mhz) = l.strip_prefix("* ").and_then(|f| f.split([' ', '.']).next()?.parse::<u32>().ok()) else {
                return false;
            };
            match band {
                'g' => (2400..2500).contains(&mhz),
                _ => (4900..5900).contains(&mhz),
            }
        })
    };
    let Some(section) = sections.iter().find(of_the_band) else { return Standards::default() };
    let n = section.iter().any(|l| l.starts_with("Capabilities: 0x"));
    let ac = band == 'a' && section.iter().any(|l| l.starts_with("VHT Capabilities"));
    let wide = ac && section.contains(&"HT20/HT40");
    Standards { n, ac, wide }
}

/// Whether a radio surveys its channels, by what `iw dev … survey dump` lists: a radio that does
/// lists each channel, measured yet or not. A Raspberry Pi's lists none, and hostapd's automatic
/// channel selection then gives up.
fn surveys(dump: &str) -> bool {
    dump.lines().any(|l| l.starts_with("Survey data from"))
}

/// Whether devices join a radio while its network announces fast handover, by the driver its
/// interface has: on `brcmfmac` (a Raspberry Pi's) the radio drops fast handover from its beacon
/// while hostapd's handshake still announces it, and no device joins. Nothing in `iw` tells.
fn fast_handover(driver: Option<&str>) -> bool {
    driver != Some("brcmfmac")
}

/// Whether rfkill keeps the radio whose `phy` directory in sysfs this is from sending: one of its
/// `rfkill*` entries is soft or hard blocked.
fn blocked(phy: &Path) -> bool {
    let Ok(entries) = fs::read_dir(phy) else { return false };
    entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("rfkill")).any(|e| {
        ["soft", "hard"].iter().any(|state| fs::read_to_string(e.path().join(state)).is_ok_and(|v| v.trim() == "1"))
    })
}

/// What hostapd said it refused, in `log`, its lines since it was started: the first that says what
/// failed. hostapd says why first, then that the interface failed, then how it ended.
fn refused(log: &str) -> Option<String> {
    const SAYS_WHY: [&str; 7] = ["Unable to", "Failed", "failed", "Invalid", "rfkill", "Could not", "not supported"];
    let line = log.lines().map(str::trim).find(|l| SAYS_WHY.iter().any(|why| l.contains(why)))?;
    Some(line.chars().take(160).collect())
}

pub(super) async fn radios(sys: &Path) -> Vec<Radio> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(sys.join("class/net")) else { return found };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(phy) = fs::canonicalize(path.join("phy80211")) else { continue };
        let Some(id) = phy.file_name() else { continue };
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("wwowe") || !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) {
            continue;
        }
        let Ok(info) = Command::new("iw").arg("phy").arg(id).arg("info").output().await else { continue };
        let caps = String::from_utf8_lossy(&info.stdout);
        if !caps.lines().any(|l| l.trim() == "* AP") {
            continue;
        }
        let Ok(address) = fs::read_to_string(path.join("address")) else { continue };
        let address = address.trim().replace(':', "").to_ascii_lowercase();
        if address.len() != 12 || !address.bytes().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let dump = Command::new("iw").args(["dev", &name, "survey", "dump"]).output().await;
        let survey = dump.is_ok_and(|d| d.status.success() && surveys(&String::from_utf8_lossy(&d.stdout)));
        let driver = fs::canonicalize(path.join("device/driver")).ok();
        let driver = driver.as_ref().and_then(|d| d.file_name()).map(|d| d.to_string_lossy().to_string());
        let band = band(&caps);
        found.push(Radio {
            interface: name,
            address,
            band,
            pair: simultaneous_aps(&caps),
            survey,
            fast_handover: fast_handover(driver.as_deref()),
            standards: standards(&caps, band),
            blocked: blocked(&phy),
        });
    }
    found.sort_by_key(|r| (!r.pair, r.interface.clone()));
    found
}

/// Keeps the devices of one network of the radio apart: the radio passes nothing between two of
/// them itself, so what one sends the other goes up to the LAN bridge, whose port sends it back
/// out ([`hairpin`]) once the firewall let it. In each network's part of the configuration.
const APART: &str = "ap_isolate=1\n";

/// What `bridge` is asked, to let the LAN bridge send a frame back out of `interface`, the port
/// it came in on: the way between two devices on one network of the radio, which the radio no
/// longer passes itself ([`APART`]).
fn hairpin(interface: &str) -> [&str; 6] {
    ["link", "set", "dev", interface, "hairpin", "on"]
}

/// What `iw` is asked, to take the device with `address` off `interface`'s network.
fn station_del<'a>(interface: &'a str, address: &'a str) -> [&'a str; 5] {
    ["dev", interface, "station", "del", address]
}

/// Takes the device with `address` off every network of the box's own radio it is on, so that it
/// joins again. Whether it was on one.
pub(super) async fn drop_station(sys: &Path, address: &str) -> bool {
    let mut dropped = false;
    for interface in crate::interfaces::radio(sys) {
        let done = Command::new("iw").args(station_del(&interface, address)).output().await;
        dropped |= done.is_ok_and(|o| o.status.success());
    }
    dropped
}

/// What hostapd is told to run on `radio`: the setup Wi-Fi with no `name` or `password`, the
/// household's with both. With what the radio can do: its channel picked by itself where it surveys
/// them, a fixed one where it doesn't ([`fixed_channel`]); the fastest standards it lists for its band;
/// the setup Wi-Fi as the Enhanced Open pair where it serves two networks, as one open network where
/// it serves one; the household's with fast handover where devices join it so, plain WPA2 where not.
fn configuration(radio: &Radio, name: Option<&str>, password: Option<&str>) -> Result<String, String> {
    let interface = &radio.interface;
    let channel = match radio.survey {
        true => "channel=acs_survey\nacs_num_scans=1\n".to_string(),
        false => format!("channel={}\n", fixed_channel(radio.band)),
    };
    let Standards { n, ac, wide } = radio.standards;
    let mut standards = String::new();
    if n {
        standards.push_str("ieee80211n=1\n");
    }
    if ac {
        standards.push_str("ieee80211ac=1\n");
    }
    if wide {
        // 80 MHz from the channel up: on the fixed channel 36, around channel 42.
        standards.push_str("ht_capab=[HT40+]\nvht_oper_chwidth=1\n");
        if !radio.survey {
            standards.push_str("vht_oper_centr_freq_seg0_idx=42\n");
        }
    }
    let base = format!(
        "interface={interface}\ndriver=nl80211\nbridge=lan\n{APART}hw_mode={}\n{channel}wmm_enabled=1\n{standards}",
        radio.band
    );
    match (name, password) {
        (None, None) if radio.pair => {
            let suffix = &radio.address[6..];
            let owe = format!("wwowe{suffix}");
            Ok(format!(
                "{base}ssid=wrenway-{suffix}\nowe_transition_ifname={owe}\nbss={owe}\nbridge=lan\n{APART}ssid=wrenway-{suffix}-owe\nignore_broadcast_ssid=1\nwpa=2\nwpa_key_mgmt=OWE\nrsn_pairwise=CCMP\nieee80211w=2\nowe_transition_ifname={interface}\n"
            ))
        }
        (None, None) => Ok(format!("{base}ssid=wrenway-{}\n", &radio.address[6..])),
        (Some(ssid), Some(key))
            if (1..=32).contains(&ssid.len())
                && (8..=63).contains(&key.len())
                && key.bytes().all(|b| (32..=126).contains(&b)) =>
        {
            // Hex SSIDs preserve punctuation and can never inject a directive.
            use std::fmt::Write;
            let mut encoded = String::new();
            for byte in ssid.bytes() {
                write!(encoded, "{byte:02x}").unwrap();
            }
            let wpa = format!("{base}ssid2={encoded}\nwpa=2\nwpa_passphrase={key}\n");
            Ok(match radio.fast_handover {
                true => format!(
                    "{wpa}wpa_key_mgmt=WPA-PSK FT-PSK\nrsn_pairwise=CCMP\nmobility_domain=5752\nnas_identifier={}\nft_over_ds=0\nft_psk_generate_local=1\n",
                    radio.address
                ),
                false => format!("{wpa}wpa_key_mgmt=WPA-PSK\nrsn_pairwise=CCMP\n"),
            })
        }
        _ => Err("this radio cannot serve the requested Wi-Fi".into()),
    }
}

/// What hostapd said since `since` (seconds since the epoch), from the journal: its own lines, not
/// systemd's about its unit.
async fn hostapd_said(since: u64) -> String {
    let since = format!("@{since}");
    let args = ["_SYSTEMD_UNIT=wrenway-wifi.service", "--since", &since, "-o", "cat", "--no-pager", "-q"];
    match Command::new("journalctl").args(args).output().await {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(_) => String::new(),
    }
}

pub(super) async fn apply(sys: &Path, name: Option<&str>, password: Option<&str>) -> Result<(), String> {
    let mut radios = radios(sys).await;
    if name.is_none() {
        // The setup Wi-Fi on one radio: one that serves the pair, before one that serves one network.
        radios.truncate(1);
    }
    let stop = || async {
        Command::new("systemctl").args(["stop", "wrenway-wifi.service"]).status().await.map_err(|e| e.to_string())
    };
    if radios.is_empty() {
        let stopped = stop().await?;
        if !stopped.success() || name.is_some() {
            return Err("no usable local radio".into());
        }
        tracing::warn!("No radio of its own serves the setup Wi-Fi. Use a cable for setup.");
        return Ok(());
    }
    if let Some(radio) = radios.iter().find(|r| r.blocked) {
        let _ = stop().await;
        let refused = format!("{} is switched off (rfkill)", radio.interface);
        if name.is_none() {
            tracing::warn!("Setup Wi-Fi did not start: {refused}. Use a cable for setup.");
            return Ok(());
        }
        return Err(refused);
    }
    let mut expected = Vec::new();
    let mut configs = Vec::new();
    let mut changed = false;
    for radio in radios {
        let path = format!("/run/wrenway-hal/{}.hostapd", radio.interface);
        let config = configuration(&radio, name, password)?;
        expected.push(radio.interface.clone());
        if name.is_none() && radio.pair {
            expected.push(format!("wwowe{}", &radio.address[6..]));
        }
        if fs::read_to_string(&path).ok().as_ref() != Some(&config) {
            let mut file = fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| e.to_string())?;
            file.write_all(config.as_bytes()).map_err(|e| e.to_string())?;
            changed = true;
        }
        configs.push(path);
    }
    let list = "/run/wrenway-hal/radios";
    let args = format!("CONFIGS={}\n", configs.join(" "));
    changed |= fs::read_to_string(list).ok().as_ref() != Some(&args);
    fs::write(list, args).map_err(|e| e.to_string())?;
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let status = Command::new("systemctl")
        .arg(if changed { "restart" } else { "start" })
        .arg("wrenway-wifi.service")
        .status()
        .await
        .map_err(|e| e.to_string())?;
    let mut up = false;
    if status.success() {
        for _ in 0..28 {
            let mut ready = true;
            for iface in &expected {
                let info = Command::new("iw").args(["dev", iface, "info"]).output().await.map_err(|e| e.to_string())?;
                ready &= serving(&String::from_utf8_lossy(&info.stdout));
            }
            if ready {
                up = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
    if up {
        for iface in &expected {
            set_hairpin(iface).await;
        }
        return Ok(());
    }
    let refused = refused(&hostapd_said(since).await).unwrap_or_else(|| "it did not come up".into());
    if name.is_none() {
        let _ = stop().await;
        tracing::warn!("Setup Wi-Fi did not start: {refused}. Use a cable for setup.");
        return Ok(());
    }
    Err(refused)
}

/// Lets the LAN bridge send back out of `iface` ([`hairpin`]). Without it the devices on that network
/// reach the box and the rest, not each other.
async fn set_hairpin(iface: &str) {
    let set = Command::new("bridge").args(hairpin(iface)).status().await;
    if !set.is_ok_and(|s| s.success()) {
        tracing::warn!("The LAN bridge sends nothing back out of {iface}: its devices don't reach each other.");
    }
}

/// The interfaces of the box's own radio, of `radio`, that are ports of the LAN bridge without
/// hairpin, by what `bridge -j -d link show` says (`ports`).
fn without_hairpin(ports: &str, radio: &std::collections::BTreeSet<String>) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct BridgePort {
        ifname: String,
        master: Option<String>,
        #[serde(default)]
        hairpin: bool,
    }
    let ports: Vec<BridgePort> = serde_json::from_str(ports).unwrap_or_default();
    ports
        .into_iter()
        .filter(|p| radio.contains(&p.ifname) && p.master.as_deref() == Some("lan") && !p.hairpin)
        .map(|p| p.ifname)
        .collect()
}

/// How often the HAL looks whether a network of its radio lost hairpin ([`keep_hairpin`]).
const LOOK_AT_HAIRPIN_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// Keeps hairpin on every interface of the box's own radio in the LAN bridge, for as long as the HAL
/// runs. hostapd takes its interfaces out of the bridge as it ends and puts them back as it starts,
/// which drops hairpin: after a start [`apply`] makes, and after one it doesn't, as systemd's own
/// restart of `wrenway-wifi.service` after a failure.
pub(super) async fn keep_hairpin(sys: &Path) {
    let mut every = tokio::time::interval(LOOK_AT_HAIRPIN_EVERY);
    loop {
        every.tick().await;
        let radio = crate::interfaces::radio(sys);
        if radio.is_empty() {
            continue;
        }
        let Ok(out) = Command::new("bridge").args(["-j", "-d", "link", "show"]).output().await else { continue };
        for iface in without_hairpin(&String::from_utf8_lossy(&out.stdout), &radio) {
            tracing::info!("{iface} is back in the LAN bridge: hairpin on again");
            set_hairpin(&iface).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interface_combinations_use_the_ap_quota() {
        assert!(!simultaneous_aps("#{ managed } <= 4, #{ AP } <= 1"));
        assert!(simultaneous_aps("#{ managed } <= 1, #{ AP, mesh point } <= 8"));
        assert!(!simultaneous_aps("#{ AP/VLAN } <= 3"));
    }
    #[test]
    fn a_radio_that_lists_channel_1_is_2_4_ghz_however_iw_prints_the_frequency() {
        let listing = |channels: &str| format!("\tBand 1:\n\t\tFrequencies:\n{channels}\tSupported commands:\n");
        assert_eq!(band(&listing("\t\t\t* 2412 MHz [1] (20.0 dBm)\n\t\t\t* 5180 MHz [36] (20.0 dBm)\n")), 'g');
        assert_eq!(band(&listing("\t\t\t* 2412.0 MHz [1] (20.0 dBm)\n\t\t\t* 5180.0 MHz [36] (20.0 dBm)\n")), 'g');
        assert_eq!(band(&listing("\t\t\t* 5180.0 MHz [36] (20.0 dBm)\n\t\t\t* 5200.0 MHz [40] (20.0 dBm)\n")), 'a');
    }
    #[test]
    fn an_interface_is_up_only_once_it_serves_its_network() {
        let info = |lines: &str| format!("Interface wlan0\n\tifindex 3\n\taddr 02:00:00:00:01:02\n{lines}\twiphy 0\n");
        let channel = "\tchannel 6 (2437 MHz), width: 20 MHz, center1: 2437 MHz\n";
        assert!(serving(&info(&format!("\tssid Den\n\ttype AP\n{channel}"))));
        // While hostapd selects a channel, and after it gave up.
        assert!(!serving(&info(&format!("\ttype AP\n{channel}"))));
        assert!(!serving(&info(&format!("\ttype managed\n{channel}"))));
        assert!(!serving(&info("\tssid Den\n\ttype AP\n")));
        assert!(!serving(""));
    }
    /// A capable radio: two networks at once, a channel survey, fast handover, 802.11n on 2.4 GHz.
    fn capable() -> Radio {
        Radio {
            interface: "wlan0".into(),
            address: "020000ba5412".into(),
            band: 'g',
            pair: true,
            survey: true,
            fast_handover: true,
            standards: Standards { n: true, ac: false, wide: false },
            blocked: false,
        }
    }

    /// A Raspberry Pi 5's radio: one network at a time, no survey, no fast handover, 802.11n on 2.4 GHz.
    fn one_network() -> Radio {
        Radio { pair: false, survey: false, fast_handover: false, ..capable() }
    }

    /// The lines of `config`, to look for a whole line.
    fn lines(config: &str) -> Vec<&str> {
        config.lines().collect()
    }

    #[test]
    fn setup_and_household_never_share_a_configuration() {
        let radio = capable();
        let setup = configuration(&radio, None, None).unwrap();
        assert!(setup.contains("ssid=wrenway-ba5412\n"));
        assert!(setup.contains("wpa_key_mgmt=OWE"));
        assert_eq!(setup.matches("owe_transition_ifname=").count(), 2);
        let live = configuration(&radio, Some("Den"), Some("example pass")).unwrap();
        assert!(live.contains("ssid2=44656e"));
        assert!(!live.contains("wrenway-"));
        assert!(configuration(&radio, Some("Den"), Some("bad\npassword")).is_err());
    }
    #[test]
    fn each_network_of_the_radio_keeps_its_devices_apart() {
        // A network's part of the configuration runs from its `interface=` or `bss=` line to the next.
        let networks = |config: &str| -> Vec<String> {
            let mut parts: Vec<String> = Vec::new();
            for line in config.lines() {
                match line.starts_with("interface=") || line.starts_with("bss=") {
                    true => parts.push(line.to_string()),
                    false => parts.last_mut().unwrap().push_str(&format!("\n{line}")),
                }
            }
            parts
        };
        let setup = networks(&configuration(&capable(), None, None).unwrap());
        assert_eq!(setup.len(), 2, "the open network and its Enhanced Open one");
        let household = networks(&configuration(&capable(), Some("Den"), Some("example pass")).unwrap());
        assert_eq!(household.len(), 1);
        let single = networks(&configuration(&one_network(), None, None).unwrap());
        assert_eq!(single.len(), 1, "one open network");
        let plain = networks(&configuration(&one_network(), Some("Den"), Some("example pass")).unwrap());
        for network in setup.iter().chain(&household).chain(&single).chain(&plain) {
            assert!(network.lines().any(|l| l == "ap_isolate=1"), "{network}");
            assert!(network.lines().any(|l| l == "bridge=lan"), "{network}");
        }
    }
    #[test]
    fn a_capable_radio_picks_its_own_channel_and_announces_fast_handover_as_before() {
        let setup = configuration(&capable(), None, None).unwrap();
        let household = configuration(&capable(), Some("Den"), Some("example pass")).unwrap();
        for config in [&setup, &household] {
            let lines = lines(config);
            assert!(lines.contains(&"channel=acs_survey") && lines.contains(&"acs_num_scans=1"), "{config}");
            assert!(lines.contains(&"hw_mode=g") && lines.contains(&"ieee80211n=1"), "{config}");
            assert!(!config.contains("ieee80211ac"), "802.11ac is 5 GHz's: {config}");
        }
        let lines = lines(&household);
        assert!(lines.contains(&"wpa_key_mgmt=WPA-PSK FT-PSK"));
        for ft in ["mobility_domain=5752", "nas_identifier=020000ba5412", "ft_over_ds=0", "ft_psk_generate_local=1"] {
            assert!(lines.contains(&ft), "{ft}: {household}");
        }
    }

    #[test]
    fn a_radio_that_serves_one_network_serves_the_setup_wifi_as_one_open_network() {
        let setup = configuration(&one_network(), None, None).unwrap();
        let lines = lines(&setup);

        assert_eq!(lines.iter().filter(|l| l.starts_with("interface=") || l.starts_with("bss=")).count(), 1);
        assert!(lines.contains(&"ssid=wrenway-ba5412"), "named as the pair's open network: {setup}");
        for none in ["wpa", "owe", "ignore_broadcast_ssid", "ieee80211w"] {
            assert!(!setup.contains(none), "{none}: {setup}");
        }
    }

    #[test]
    fn a_radio_without_a_channel_survey_runs_on_a_fixed_channel() {
        for (name, password) in [(None, None), (Some("Den"), Some("example pass"))] {
            let config = configuration(&one_network(), name, password).unwrap();
            assert!(lines(&config).contains(&"channel=6"), "{config}");
            assert!(!config.contains("acs"), "{config}");
        }
        let five = Radio { band: 'a', standards: Standards::default(), ..one_network() };
        assert!(lines(&configuration(&five, None, None).unwrap()).contains(&"channel=36"));
    }

    #[test]
    fn a_radio_without_fast_handover_serves_plain_wpa2() {
        let household = configuration(&one_network(), Some("Den"), Some("example pass")).unwrap();
        let lines = lines(&household);

        assert!(lines.contains(&"wpa_key_mgmt=WPA-PSK") && lines.contains(&"wpa=2"), "{household}");
        assert!(lines.contains(&"rsn_pairwise=CCMP") && lines.contains(&"wpa_passphrase=example pass"));
        for ft in ["FT-PSK", "mobility_domain", "nas_identifier", "ft_"] {
            assert!(!household.contains(ft), "{ft}: {household}");
        }
        // Fast handover goes with the driver, not with how many networks the radio serves.
        let pair_without = Radio { fast_handover: false, ..capable() };
        assert!(!configuration(&pair_without, Some("Den"), Some("example pass")).unwrap().contains("FT-PSK"));
        let one_with = Radio { fast_handover: true, ..one_network() };
        assert!(configuration(&one_with, Some("Den"), Some("example pass")).unwrap().contains("FT-PSK"));
    }

    #[test]
    fn fast_handover_is_left_out_on_brcmfmac_alone() {
        assert!(!fast_handover(Some("brcmfmac")));
        assert!(fast_handover(Some("ath9k")));
        assert!(fast_handover(Some("mt7921e")));
        assert!(fast_handover(None));
    }

    #[test]
    fn a_radio_surveys_its_channels_when_its_survey_dump_lists_any() {
        assert!(!surveys(""), "a Raspberry Pi's lists none");
        let dump =
            "Survey data from wlan0\n\tfrequency:\t\t\t2412 MHz\nSurvey data from wlan0\n\tfrequency:\t\t\t2417 MHz\n";
        assert!(surveys(dump), "measured yet or not");
        assert!(surveys("Survey data from wlan0\n\tfrequency:\t2412 MHz\n\tnoise:\t-95 dBm\n"));
    }

    /// The bands of a Raspberry Pi 5's radio, as `iw phy … info` lists them, cut short.
    const PI5: &str = "Wiphy phy0\n\tSupported interface modes:\n\t\t * managed\n\t\t * AP\n\tBand 1:\n\t\tCapabilities: 0x1022\n\t\t\tHT20/HT40\n\t\tFrequencies:\n\t\t\t* 2412.0 MHz [1] (20.0 dBm)\n\t\t\t* 2437.0 MHz [6] (20.0 dBm)\n\tBand 2:\n\t\tCapabilities: 0x1062\n\t\t\tHT20/HT40\n\t\tVHT Capabilities (0x00001020):\n\t\t\tMax MPDU length: 3895\n\t\tFrequencies:\n\t\t\t* 5180.0 MHz [36] (20.0 dBm)\n\tSupported commands:\n\t\t * new_interface\n";

    #[test]
    fn a_radio_runs_at_the_fastest_standards_it_lists_for_its_band() {
        assert_eq!(standards(PI5, 'g'), Standards { n: true, ac: false, wide: false });
        assert_eq!(standards(PI5, 'a'), Standards { n: true, ac: true, wide: true });
        // A radio with no HT listed, 802.11g alone.
        let legacy = "Wiphy phy1\n\tBand 1:\n\t\tBitrates (non-HT):\n\t\t\t* 1.0 Mbps\n\t\tFrequencies:\n\t\t\t* 2412 MHz [1] (20.0 dBm)\n";
        assert_eq!(standards(legacy, 'g'), Standards::default());
        let config = configuration(&Radio { standards: Standards::default(), ..capable() }, None, None).unwrap();
        assert!(!config.contains("ieee80211n") && !config.contains("ieee80211ac"), "{config}");
    }

    #[test]
    fn on_5_ghz_a_radio_with_vht_is_80_mhz_wide() {
        let fixed = Radio { band: 'a', standards: standards(PI5, 'a'), ..one_network() };
        let config = configuration(&fixed, Some("Den"), Some("example pass")).unwrap();
        let lines = lines(&config);
        for line in
            ["hw_mode=a", "channel=36", "ieee80211n=1", "ieee80211ac=1", "ht_capab=[HT40+]", "vht_oper_chwidth=1"]
        {
            assert!(lines.contains(&line), "{line}: {config}");
        }
        assert!(lines.contains(&"vht_oper_centr_freq_seg0_idx=42"), "around channel 42: {config}");
        // Where it picks its channel itself, it picks the centre too.
        let surveying = configuration(&Radio { survey: true, ..fixed }, None, None).unwrap();
        assert!(surveying.contains("vht_oper_chwidth=1") && !surveying.contains("seg0"), "{surveying}");
    }

    #[test]
    fn what_hostapd_refused_is_the_first_line_that_says_why() {
        // As a Raspberry Pi 5's hostapd said them.
        let survey = "ACS: Automatic channel selection started, this may take a bit\nwlan0: interface state UNINITIALIZED->ACS\nACS: Unable to collect survey data\nACS: All study options have failed\nInterface initialization failed\nwlan0: AP-DISABLED \n";
        assert_eq!(refused(survey).as_deref(), Some("ACS: Unable to collect survey data"));
        let owe = "Failed to set beacon parameters\nwlan0: Could not connect to kernel driver\nInterface initialization failed\n";
        assert_eq!(refused(owe).as_deref(), Some("Failed to set beacon parameters"));
        let blocked =
            "Configuration file: /run/wrenway-hal/wlan0.hostapd\nrfkill: WLAN soft blocked\nwlan0: AP-DISABLED \n";
        assert_eq!(refused(blocked).as_deref(), Some("rfkill: WLAN soft blocked"));
        let started = "wlan0: interface state UNINITIALIZED->ENABLED\nwlan0: AP-ENABLED \n";
        assert_eq!(refused(started), None);
        assert_eq!(refused(&format!("Failed {}", "x".repeat(400))).unwrap().chars().count(), 160);
    }

    #[test]
    fn a_radio_is_blocked_while_rfkill_soft_or_hard_blocks_it() {
        let phy = tempfile::tempdir().unwrap();
        let rfkill = phy.path().join("rfkill0");
        fs::create_dir(&rfkill).unwrap();
        fs::write(rfkill.join("soft"), "0\n").unwrap();
        fs::write(rfkill.join("hard"), "0\n").unwrap();
        assert!(!blocked(phy.path()));
        fs::write(rfkill.join("soft"), "1\n").unwrap();
        assert!(blocked(phy.path()));
        fs::write(rfkill.join("soft"), "0\n").unwrap();
        fs::write(rfkill.join("hard"), "1\n").unwrap();
        assert!(blocked(phy.path()));
        assert!(!blocked(&phy.path().join("missing")));
    }

    #[test]
    fn the_radio_interfaces_in_the_lan_bridge_without_hairpin_get_it_back() {
        let ports = r#"[{"ifname":"lan1","master":"lan","hairpin":false},{"ifname":"wlan0","master":"lan","hairpin":false},{"ifname":"wwowe5412","master":"lan","hairpin":true},{"ifname":"wlan1","hairpin":false}]"#;
        let radio = ["wlan0".to_string(), "wwowe5412".to_string(), "wlan1".to_string()].into();
        assert_eq!(without_hairpin(ports, &radio), ["wlan0"]);
        assert_eq!(without_hairpin("not json", &radio), Vec::<String>::new());
    }

    #[test]
    fn the_bridge_sends_back_out_of_the_radio_and_iw_takes_a_device_off_it() {
        assert_eq!(hairpin("wlan0").join(" "), "link set dev wlan0 hairpin on");
        assert_eq!(station_del("wlan0", "02:00:00:00:00:66").join(" "), "dev wlan0 station del 02:00:00:00:00:66");
    }
}
