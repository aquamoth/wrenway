//! Local radios. Setup is an Enhanced Open transition pair on the primary
//! radio. Once activated the shared network replaces it on every AP radio.
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use tokio::process::Command;

pub(super) struct Radio {
    interface: String,
    address: String,
    band: char,
    pub(super) pair: bool,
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
        let pair = simultaneous_aps(&caps);
        found.push(Radio { interface: name, address, band: band(&caps), pair });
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

fn configuration(radio: &Radio, name: Option<&str>, password: Option<&str>) -> Result<String, String> {
    let interface = &radio.interface;
    let base = format!(
        "interface={interface}\ndriver=nl80211\nbridge=lan\n{APART}hw_mode={}\nchannel=acs_survey\nacs_num_scans=1\nwmm_enabled=1\n",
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
            Ok(format!(
                "{base}ssid2={encoded}\nwpa=2\nwpa_passphrase={key}\nwpa_key_mgmt=WPA-PSK FT-PSK\nrsn_pairwise=CCMP\nmobility_domain=5752\nnas_identifier={}\nft_over_ds=0\nft_psk_generate_local=1\n",
                radio.address
            ))
        }
        _ => Err("this radio cannot serve the requested Wi-Fi".into()),
    }
}

pub(super) async fn apply(sys: &Path, name: Option<&str>, password: Option<&str>) -> Result<(), String> {
    let mut radios = radios(sys).await;
    if name.is_none() {
        radios.retain(|r| r.pair);
        radios.truncate(1);
    }
    if radios.is_empty() {
        let stopped = Command::new("systemctl")
            .args(["stop", "wrenway-wifi.service"])
            .status()
            .await
            .map_err(|e| e.to_string())?;
        if !stopped.success() || name.is_some() {
            return Err("no usable local radio".into());
        }
        tracing::warn!("No Enhanced Open transition pair is available. Use a cable for setup.");
        return Ok(());
    }
    let mut expected = Vec::new();
    let mut configs = Vec::new();
    let mut changed = false;
    for radio in radios {
        let path = format!("/run/wrenway-hal/{}.hostapd", radio.interface);
        let config = configuration(&radio, name, password)?;
        expected.push(radio.interface.clone());
        if name.is_none() {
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
    let status = Command::new("systemctl")
        .arg(if changed { "restart" } else { "start" })
        .arg("wrenway-wifi.service")
        .status()
        .await
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("hostapd did not start".into());
    }
    for _ in 0..28 {
        let mut ready = true;
        for iface in &expected {
            let info = Command::new("iw").args(["dev", iface, "info"]).output().await.map_err(|e| e.to_string())?;
            ready &= serving(&String::from_utf8_lossy(&info.stdout));
        }
        if ready {
            for iface in &expected {
                // Without it the devices on that network reach the box and the rest, not each other.
                let set = Command::new("bridge").args(hairpin(iface)).status().await;
                if !set.is_ok_and(|s| s.success()) {
                    tracing::warn!(
                        "The LAN bridge sends nothing back out of {iface}: its devices don't reach each other."
                    );
                }
            }
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    if name.is_none() {
        let _ = Command::new("systemctl").args(["stop", "wrenway-wifi.service"]).status().await;
        tracing::warn!("Setup Wi-Fi did not start. Use a cable for setup.");
        return Ok(());
    }
    Err("the household radio did not come up".into())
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
    #[test]
    fn setup_and_household_never_share_a_configuration() {
        let radio = Radio { interface: "wlan0".into(), address: "020000ba5412".into(), band: 'g', pair: true };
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
        let radio = Radio { interface: "wlan0".into(), address: "020000ba5412".into(), band: 'g', pair: true };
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
        let setup = networks(&configuration(&radio, None, None).unwrap());
        assert_eq!(setup.len(), 2, "the open network and its Enhanced Open one");
        let household = networks(&configuration(&radio, Some("Den"), Some("example pass")).unwrap());
        assert_eq!(household.len(), 1);
        for network in setup.iter().chain(&household) {
            assert!(network.lines().any(|l| l == "ap_isolate=1"), "{network}");
            assert!(network.lines().any(|l| l == "bridge=lan"), "{network}");
        }
    }
    #[test]
    fn the_bridge_sends_back_out_of_the_radio_and_iw_takes_a_device_off_it() {
        assert_eq!(hairpin("wlan0").join(" "), "link set dev wlan0 hairpin on");
        assert_eq!(station_del("wlan0", "02:00:00:00:00:66").join(" "), "dev wlan0 station del 02:00:00:00:00:66");
    }
}
