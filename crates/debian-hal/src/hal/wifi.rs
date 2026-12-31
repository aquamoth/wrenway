//! Local radios. Setup is an Enhanced Open transition pair on the primary radio where it serves two
//! networks at once, one open network where it serves one. Once activated the shared network
//! replaces it on every AP radio, configured for what each radio can do.
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use tokio::process::Command;

use crate::{interfaces, openwrt, platform, services};

/// The service that runs hostapd on the box's own radios.
pub(crate) const UNIT: &str = "wrenway-wifi.service";

/// Where the HAL names hostapd's configuration files, one for each radio, for that service
/// (`CONFIGS=`).
pub(crate) const RADIOS: &str = "/run/wrenway-hal/radios";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Radio {
    interface: String,
    /// The radio itself, by its name (`phy0`).
    phy: String,
    address: String,
    /// Whether it serves two networks at once: the setup Wi-Fi's Enhanced Open pair.
    pub(super) pair: bool,
    /// Whether it surveys its channels ([`surveys`]): without, it runs on a fixed channel.
    pub(super) survey: bool,
    /// Whether devices join it while fast handover is announced ([`fast_handover`]): without, the
    /// household Wi-Fi is plain WPA2.
    pub(super) fast_handover: bool,
    /// The standards it lists on 2.4 GHz, `None` where it has no 2.4 GHz ([`standards`]).
    two_four: Option<Standards>,
    /// The standards it lists on 5 GHz, `None` where it has no 5 GHz.
    five: Option<Standards>,
    /// Whether it serves on 5 GHz: the country allows it there, and so does the radio
    /// ([`allow_five_ghz`]).
    on_five: bool,
    /// Whether it goes by rules of its own, wherever it finds itself, and by no country it is told
    /// ([`own_rules`]).
    own_rules: bool,
    /// Whether rfkill keeps it from sending: hostapd refuses at once then.
    blocked: bool,
}

impl Radio {
    /// The radio asked for the least a Wi-Fi needs: one network, on a fixed channel, on 2.4 GHz where it
    /// has it, without fast handover and 802.11ac.
    fn plainly(&self) -> Radio {
        let least = |s: Standards| Standards { n: s.n, ac: false, wide: false };
        Radio {
            pair: false,
            survey: false,
            fast_handover: false,
            on_five: false,
            five: self.five.map(least),
            ..self.clone()
        }
    }
}

/// What the HAL found out of a radio that didn't serve with all it says it can do, kept in its runtime
/// directory until the box restarts or the radio goes: one put in anew is asked for all of it again.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fit {
    /// It serves when asked plainly ([`Radio::plainly`]), by the rules of this country, or of none.
    Plain(String),
    /// It serves nothing, not even the setup Wi-Fi asked plainly.
    Unusable,
}

impl Fit {
    fn plain(country: Option<&str>) -> Fit {
        Fit::Plain(country.unwrap_or_default().to_string())
    }

    fn path(interface: &str) -> String {
        format!("/run/wrenway-hal/{interface}-{}.fit", link(Path::new(crate::interfaces::SYSFS), interface))
    }

    fn of(interface: &str) -> Option<Fit> {
        Fit::read(&fs::read_to_string(Self::path(interface)).ok()?)
    }

    fn read(kept: &str) -> Option<Fit> {
        match kept.split_once(' ') {
            Some(("plain", country)) => Some(Fit::Plain(country.to_string())),
            _ => (kept == "unusable").then_some(Fit::Unusable),
        }
    }

    fn written(&self) -> String {
        match self {
            Fit::Plain(country) => format!("plain {country}"),
            Fit::Unusable => "unusable".into(),
        }
    }

    fn keep(&self, interface: &str) {
        if let Err(e) = fs::write(Self::path(interface), self.written()) {
            tracing::warn!("what {interface} serves isn't kept: {e}");
        }
    }
}

/// The index the kernel gave `interface`: another one each time its radio goes and comes back under the
/// same name, and nothing once it is gone.
fn link(sys: &Path, interface: &str) -> String {
    let index = fs::read_to_string(sys.join("class/net").join(interface).join("ifindex"));
    index.unwrap_or_default().trim().to_string()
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

/// The band a radio serves on, and the standards it lists there: 5 GHz where it has 5 GHz and may serve
/// on it ([`allow_five_ghz`]); 2.4 GHz otherwise, where every country allows a channel; 5 GHz, as before,
/// on a radio that has no 2.4 GHz.
fn band(radio: &Radio) -> (char, Standards) {
    match (radio.two_four, radio.five) {
        (_, Some(standards)) if radio.on_five => ('a', standards),
        (Some(standards), _) => ('g', standards),
        (None, standards) => ('a', standards.unwrap_or_default()),
    }
}

/// Whether a country code is one the HAL hands on: two capital letters, as ISO 3166-1 has them.
fn country_code(country: &str) -> bool {
    country.len() == 2 && country.bytes().all(|b| b.is_ascii_uppercase())
}

/// Whether the regulatory domain of `country`, as `iw reg get` lists it (`reg`), allows channels 36 to
/// 48 at 80 MHz without radar detection: a rule over 5170 to 5250 MHz, at least 80 MHz wide, with no
/// DFS and no NO-IR. Read from the domain the kernel holds, the first in the listing; one the kernel
/// didn't load from the regulatory database, such as the world domain `00`, allows nothing.
fn five_ghz_allowed(reg: &str, country: &str) -> bool {
    let heading = format!("country {country}:");
    let Some(rules) = reg.split("\n\n").next().and_then(|domain| domain.split_once(heading.as_str())) else {
        return false;
    };
    rules.1.lines().skip(1).filter_map(|l| l.trim().strip_prefix('(')).any(|rule| {
        let Some((range, flags)) = rule.split_once(')') else { return false };
        let Some((span, width)) = range.split_once('@') else { return false };
        let Some((start, end)) = span.split_once('-') else { return false };
        let mhz = |v: &str| v.trim().parse::<f64>().ok();
        let (Some(start), Some(end), Some(width)) = (mhz(start), mhz(end), mhz(width)) else { return false };
        let barred = flags.split(", ").any(|f| matches!(f.trim(), "DFS" | "NO-IR" | "PASSIVE-SCAN" | "NO-80MHZ"));
        start <= 5170.0 && end >= 5250.0 && width >= 80.0 && !barred
    })
}

/// Sets the kernel's regulatory domain to `country`'s and tells whether it allows 5 GHz without radar
/// detection ([`five_ghz_allowed`]), once `iw reg get` lists it, within 2 seconds. hostapd sets the
/// same domain from its `country_code` as it starts. Without the regulatory database the domain never
/// comes, and the radio stays on 2.4 GHz.
async fn five_ghz(country: &str) -> bool {
    let set = Command::new("iw").args(["reg", "set", country]).status().await;
    if !set.is_ok_and(|s| s.success()) {
        tracing::warn!("the kernel took no regulatory domain for {country}: the Wi-Fi stays on 2.4 GHz");
        return false;
    }
    let heading = format!("country {country}:");
    for _ in 0..8 {
        if let Ok(out) = Command::new("iw").args(["reg", "get"]).output().await {
            let reg = String::from_utf8_lossy(&out.stdout);
            if reg.split("\n\n").next().is_some_and(|domain| domain.contains(&heading)) {
                return five_ghz_allowed(&reg, country);
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    tracing::warn!("no regulatory domain for {country} in the regulatory database: the Wi-Fi stays on 2.4 GHz");
    false
}

/// Whether `caps` (what `iw phy … info` says) lists channels 36 to 48, each one the radio may serve on now:
/// not disabled, not one it may only listen on (`no IR`; `passive scan` before iw 3.17), and without
/// radar detection.
fn may_serve_on_five(caps: &str) -> bool {
    ["5180", "5200", "5220", "5240"].iter().all(|mhz| {
        caps.lines().filter_map(|l| l.trim().strip_prefix("* ")?.strip_prefix(mhz)).any(|rest| {
            rest.starts_with([' ', '.'])
                && !["disabled", "no IR", "passive scan", "radar detection"].iter().any(|barred| rest.contains(barred))
        })
    })
}

/// Whether the radio `phy` (`phy0`) goes by a regulatory domain of its own, by what `iw reg get` lists: it
/// takes none it is told. Intel's work out where they are from the networks around them.
fn own_rules(reg: &str, phy: &str) -> bool {
    let heading = format!("phy#{} (self-managed)", phy.trim_start_matches("phy"));
    reg.lines().any(|l| l.trim() == heading)
}

/// What `iw phy … info` says of the radio `phy`.
async fn capabilities(phy: &str) -> Option<String> {
    let info = Command::new("iw").args(["phy", phy, "info"]).output().await.ok()?;
    Some(String::from_utf8_lossy(&info.stdout).into_owned())
}

/// Says which of `radios` serve on 5 GHz ([`Radio::on_five`]): with a `country` that allows it there
/// ([`five_ghz`]), each whose own channels allow it too, which follow the country's within 2 seconds. A
/// radio with rules of its own goes by those alone: most of Intel's may only listen on 5 GHz.
async fn allow_five_ghz(radios: &mut [Radio], country: Option<&str>) {
    let Some(country) = country else { return };
    // The regulatory domain is the kernel's, one for every radio without its own.
    let allowed = radios.iter().any(|r| r.five.is_some() && !r.own_rules) && five_ghz(country).await;
    for radio in radios.iter_mut().filter(|r| r.five.is_some() && (allowed || r.own_rules)) {
        for look in 0..8 {
            radio.on_five = capabilities(&radio.phy).await.is_some_and(|caps| may_serve_on_five(&caps));
            if radio.on_five || radio.own_rules || look == 7 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        if !radio.on_five {
            tracing::info!("{} may not serve on 5 GHz here: it stays on 2.4 GHz", radio.interface);
        }
    }
}

/// Whether an interface serves its network, by what `iw dev … info` says of it. The `ssid` line is
/// there only while it does: an interface is `type AP` with a channel already while hostapd selects
/// one, and hostapd that then gives up leaves it with neither a network nor a failed unit.
fn serving(info: &str) -> bool {
    let has = |start: &str| info.lines().any(|l| l.trim_start().starts_with(start));
    info.lines().any(|l| l.trim() == "type AP") && has("channel ") && has("ssid ")
}

/// The standards `caps` (what `iw phy … info` says) lists for `band`: those of the band section that
/// lists a channel of it, `None` where no section does. 802.11ac only on 5 GHz. `iw` prints a
/// frequency as `2412 MHz` or, since it shows fractions, as `2412.0 MHz`.
fn standards(caps: &str, band: char) -> Option<Standards> {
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
    let section = sections.iter().find(of_the_band)?;
    let n = section.iter().any(|l| l.starts_with("Capabilities: 0x"));
    let ac = band == 'a' && section.iter().any(|l| l.starts_with("VHT Capabilities"));
    let wide = ac && section.contains(&"HT20/HT40");
    Some(Standards { n, ac, wide })
}

/// Whether a radio surveys its channels, by what `iw dev … survey dump` lists: a radio that does
/// lists each channel by its frequency, measured yet or not. A Raspberry Pi's lists none, and hostapd's
/// automatic channel selection then gives up, as it does on one of Intel's, whose only entry is of no
/// channel.
fn surveys(dump: &str) -> bool {
    dump.lines().any(|l| l.trim_start().starts_with("frequency:"))
}

/// Whether hostapd runs the whole network on a radio, by the driver its interface has, or the radio's own
/// firmware takes the devices in: the kernel's drivers that say so (`WIPHY_FLAG_HAVE_AP_SME`) and can serve
/// a Wi-Fi. Nothing in `iw` tells. On such a one neither fast handover nor Enhanced Open is asked for: a
/// Raspberry Pi's (`brcmfmac`) drops fast handover from its beacon while hostapd's handshake still
/// announces it, and no device joins.
fn hostapd_runs_it_all(driver: Option<&str>) -> bool {
    !driver.is_some_and(|d| ["brcmfmac", "mwifiex", "ath6kl", "rtl8723bs"].iter().any(|own| d.starts_with(own)))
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

/// Whether a radio can be an access point, by what `iw phy … info` says of it (`caps`).
fn serves(caps: &str) -> bool {
    caps.lines().any(|l| l.trim() == "* AP")
}

/// The box's own radio as the handshake tells of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Told {
    /// One serves a Wi-Fi.
    pub(super) radio: bool,
    /// None does, though the box has a Wi-Fi card.
    pub(super) unusable: bool,
    pub(super) pair: bool,
    pub(super) fast_handover: bool,
    pub(super) survey: bool,
}

/// What the handshake tells of the box's own radios now. A Wi-Fi card counts without an interface too:
/// its driver found no firmware, or Debian has none for it.
pub(super) async fn told(sys: &Path) -> Told {
    let mut radios = radios(sys).await;
    let radio = !radios.is_empty();
    for plain in radios.iter_mut().filter(|r| matches!(Fit::of(&r.interface), Some(Fit::Plain(_)))) {
        *plain = plain.plainly();
    }
    Told {
        radio,
        unusable: !radio && (!interfaces::radio(sys).is_empty() || interfaces::wifi_card(sys)),
        pair: radios.first().is_some_and(|r| r.pair),
        fast_handover: radio && radios.iter().all(|r| r.fast_handover),
        survey: radio && radios.iter().all(|r| r.survey),
    }
}

/// How often the HAL looks whether a radio came or went ([`DebianHal::watch_radios`]).
pub(super) const LOOK_AT_RADIOS_EVERY: std::time::Duration = std::time::Duration::from_secs(3);

/// Every radio the box has in `sys` now, and each interface on one, with what the HAL found out of it: when
/// this changes, so may what the handshake tells, and a radio that came back serves nothing yet.
pub(super) fn there(sys: &Path) -> Vec<String> {
    let phys = fs::read_dir(sys.join("class/ieee80211")).into_iter().flatten().flatten();
    let mut there: Vec<String> = phys.map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    for interface in interfaces::radio(sys).into_iter().filter(|i| !i.starts_with("wwowe")) {
        let fit = match Fit::of(&interface) {
            Some(Fit::Unusable) => ", unusable",
            Some(Fit::Plain(_)) => ", plain",
            None => "",
        };
        there.push(format!("{interface} ({}){fit}", link(sys, &interface)));
    }
    there.sort();
    there
}

pub(super) async fn radios(sys: &Path) -> Vec<Radio> {
    if platform::openwrt() {
        openwrt::radio::make_missing(sys).await;
    }
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(sys.join("class/net")) else { return found };
    let reg = Command::new("iw").args(["reg", "get"]).output().await;
    let reg = reg.map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(phy) = fs::canonicalize(path.join("phy80211")) else { continue };
        let Some(id) = phy.file_name().map(|id| id.to_string_lossy().into_owned()) else { continue };
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("wwowe") || !name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)) {
            continue;
        }
        let Some(caps) = capabilities(&id).await else { continue };
        let (two_four, five) = (standards(&caps, 'g'), standards(&caps, 'a'));
        // One that only joins others' networks, one for neither band (60 GHz), or one that was tried.
        if !serves(&caps) || (two_four.is_none() && five.is_none()) || Fit::of(&name) == Some(Fit::Unusable) {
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
        let hostapds = hostapd_runs_it_all(driver.as_deref());
        found.push(Radio {
            interface: name,
            address,
            pair: hostapds && simultaneous_aps(&caps),
            survey,
            fast_handover: hostapds,
            two_four,
            five,
            on_five: false,
            own_rules: own_rules(&reg, &id),
            blocked: blocked(&phy),
            phy: id,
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
/// With a `country`, by that country's rules, which the beacon carries, but on a radio with rules of its
/// own, and on 5 GHz where it may ([`band`]); a channel the radio picks itself there is never one that needs radar detection.
fn configuration(
    radio: &Radio,
    name: Option<&str>,
    password: Option<&str>,
    country: Option<&str>,
) -> Result<String, String> {
    let interface = &radio.interface;
    let (band, Standards { n, ac, wide }) = band(radio);
    let channel = match (radio.survey, band) {
        (true, 'a') => "channel=acs_survey\nacs_num_scans=1\nacs_exclude_dfs=1\n".to_string(),
        (true, _) => "channel=acs_survey\nacs_num_scans=1\n".to_string(),
        (false, _) => format!("channel={}\n", fixed_channel(band)),
    };
    let rules = match country {
        Some(country) if !country_code(country) => return Err(format!("{country:?} is not a country code")),
        // hostapd would wait 5 seconds for the radio to take the country, which it never does.
        Some(_) if radio.own_rules => String::new(),
        Some(country) => format!("country_code={country}\nieee80211d=1\n"),
        None => String::new(),
    };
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
        "interface={interface}\ndriver=nl80211\nbridge=lan\n{APART}{rules}hw_mode={band}\n{channel}wmm_enabled=1\n{standards}"
    );
    match (name, password) {
        (None, None) if radio.pair => {
            let ssid = setup_name(radio);
            let owe = format!("wwowe{}", &radio.address[6..]);
            Ok(format!(
                "{base}ssid={ssid}\nowe_transition_ifname={owe}\nbss={owe}\nbridge=lan\n{APART}ssid={ssid}-owe\nignore_broadcast_ssid=1\nwpa=2\nwpa_key_mgmt=OWE\nrsn_pairwise=CCMP\nieee80211w=2\nowe_transition_ifname={interface}\n"
            ))
        }
        (None, None) => Ok(format!("{base}ssid={}\n", setup_name(radio))),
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

/// The setup Wi-Fi's name on `radio`, its open network's: `wrenway-` and the last eight hex digits
/// of its hardware address.
fn setup_name(radio: &Radio) -> String {
    format!("wrenway-{}", &radio.address[6..])
}

/// What hostapd said since `since` (seconds since the epoch), from the journal: its own lines, not
/// systemd's about its unit, and not an earlier run's of the same second.
async fn hostapd_said(since: u64) -> String {
    if platform::openwrt() {
        return openwrt::log::said_since("hostapd", since).await;
    }
    let since = format!("@{since}");
    let run = format!("_SYSTEMD_INVOCATION_ID={}", services::invocation(UNIT).await.unwrap_or_default());
    let args = ["_SYSTEMD_UNIT=wrenway-wifi.service", &run, "--since", &since, "-o", "cat", "--no-pager", "-q"];
    match Command::new("journalctl").args(args).output().await {
        Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(),
        Err(_) => String::new(),
    }
}

/// Serves the Wi-Fi asked ([`serve`]), or none of the household's without `on_router`, and shows it on the box's screen where `on_screen`
/// ([`crate::screen`], [`on_the_screen`]).
pub(super) async fn apply(
    sys: &Path,
    name: Option<&str>,
    password: Option<&str>,
    country: Option<&str>,
    on_screen: bool,
    on_router: bool,
) -> Result<(), String> {
    let served = match name.is_some() && !on_router {
        // Turned off (#504): the household's Wi-Fi is for the screen alone.
        true => services::stop(UNIT).await.map(|()| None),
        false => serve(sys, name, password, country).await,
    };
    let shown = on_the_screen(name, &served, on_screen).map(|ssid| (ssid, crate::screen::join_code(ssid, password)));
    let shown = shown.as_ref().map(|(ssid, code)| (*ssid, code.as_str()));
    if let Err(e) = crate::screen::show(Path::new(crate::screen::PICTURE), shown) {
        tracing::warn!("The screen doesn't show the Wi-Fi as asked: {e}");
    }
    served.map(|_| ())
}

/// The name of the Wi-Fi the box's screen shows, where `on_screen`: the household's whenever it is
/// set, whatever serves it (the box's own radio, access points, or both) and whether or not the
/// radio took it; the setup Wi-Fi only where the box's own radio brought it up, since nothing else
/// serves it.
fn on_the_screen<'a>(
    name: Option<&'a str>,
    served: &'a Result<Option<String>, String>,
    on_screen: bool,
) -> Option<&'a str> {
    match (on_screen, name, served) {
        (false, ..) => None,
        (true, Some(name), _) => Some(name),
        (true, None, Ok(setup)) => setup.as_deref(),
        (true, None, Err(_)) => None,
    }
}

/// Brings the box's own radios to the Wi-Fi asked, and tells which network they serve now, by its
/// name: none where the setup Wi-Fi didn't come up, which is no failure.
///
/// A card may say it can do what it then refuses to start with (#504), so each radio is asked for all it
/// says first, and plainly ([`Radio::plainly`]) when it doesn't come up. One that doesn't come up plainly
/// either is left out while another serves: hostapd stops for all of them when one fails. What worked is
/// kept until the box restarts ([`Fit`]), so that the Wi-Fi isn't dropped to find it out again.
async fn serve(
    sys: &Path,
    name: Option<&str>,
    password: Option<&str>,
    country: Option<&str>,
) -> Result<Option<String>, String> {
    if let Some(country) = country.filter(|c| !country_code(c)) {
        return Err(format!("{country:?} is not a country code"));
    }
    let mut radios = radios(sys).await;
    if radios.is_empty() {
        let stopped = services::stop(UNIT).await;
        if stopped.is_err() || name.is_some() {
            return Err("no usable local radio".into());
        }
        tracing::warn!("No radio of its own serves the setup Wi-Fi. Use a cable for setup.");
        return Ok(None);
    }
    // One that is switched off is left alone while another serves.
    let switched_off = |r: &Radio| format!("{} is switched off (rfkill)", r.interface);
    let mut refused = radios.iter().find(|r| r.blocked).map(switched_off);
    radios.retain(|r| !r.blocked);

    let Some((name, password)) = name.zip(password) else {
        // The setup Wi-Fi on one radio: one that serves the pair, before one that serves one network.
        for radio in radios {
            let ask = Ask { household: None, country: None };
            match bring_up_or_plainly(std::slice::from_ref(&radio), &ask).await? {
                Ok(()) => return Ok(Some(setup_name(&radio))),
                Err(why) => {
                    tracing::warn!("{} doesn't serve a Wi-Fi: {why}", radio.interface);
                    Fit::Unusable.keep(&radio.interface);
                    refused = Some(why);
                }
            }
        }
        let _ = services::stop(UNIT).await;
        let refused = refused.unwrap_or_else(|| "it did not come up".into());
        tracing::warn!("Setup Wi-Fi did not start: {refused}. Use a cable for setup.");
        return Ok(None);
    };
    if radios.is_empty() {
        let _ = services::stop(UNIT).await;
        return Err(refused.unwrap_or_else(|| "no usable local radio".into()));
    }

    allow_five_ghz(&mut radios, country).await;
    let ask = Ask { household: Some((name, password)), country };
    let served = || Ok(Some(name.to_string()));
    let why = match bring_up_or_plainly(&radios, &ask).await? {
        Ok(()) => return served(),
        Err(why) => why,
    };
    if radios.len() > 1 {
        // Each alone, to find the ones that come up, then those together.
        let mut fit = Vec::new();
        for radio in radios {
            match bring_up_or_plainly(std::slice::from_ref(&radio), &ask).await? {
                Ok(()) => fit.push(radio),
                Err(why) => tracing::warn!("{} doesn't serve the Wi-Fi: {why}", radio.interface),
            }
        }
        if !fit.is_empty() && bring_up_or_plainly(&fit, &ask).await?.is_ok() {
            return served();
        }
    }
    Err(why)
}

/// What the radios are asked to serve: the household's Wi-Fi by its name and password, by the rules of the
/// country, or the setup Wi-Fi.
struct Ask<'a> {
    household: Option<(&'a str, &'a str)>,
    country: Option<&'a str>,
}

/// Whether `radios` serve what is asked, each with all it says it can do or, when they don't come up so,
/// plainly; why not otherwise. A radio that only comes up plainly is kept so ([`Fit::Plain`]).
async fn bring_up_or_plainly(radios: &[Radio], ask: &Ask<'_>) -> Result<Result<(), String>, String> {
    let fit = Some(Fit::plain(ask.country));
    let as_kept: Vec<Radio> =
        radios.iter().map(|r| if Fit::of(&r.interface) == fit { r.plainly() } else { r.clone() }).collect();
    let why = match bring_up(&as_kept, ask).await? {
        Ok(()) => {
            // Kept for another country's rules: it serves in full by these.
            for (radio, _) in radios.iter().zip(&as_kept).filter(|(radio, kept)| radio == kept) {
                let _ = fs::remove_file(Fit::path(&radio.interface));
            }
            return Ok(Ok(()));
        }
        Err(why) => why,
    };
    let plain: Vec<Radio> = radios.iter().map(Radio::plainly).collect();
    if plain == as_kept {
        return Ok(Err(why));
    }
    tracing::warn!("the Wi-Fi didn't start with all the radio says it can do ({why}): trying it plainly");
    if bring_up(&plain, ask).await?.is_err() {
        return Ok(Err(why));
    }
    for radio in &plain {
        Fit::plain(ask.country).keep(&radio.interface);
    }
    Ok(Ok(()))
}

/// Has hostapd serve what is asked on `radios`, and tells whether every network of it came up; what
/// hostapd refused otherwise. hostapd starts again only when its configuration changed, a radio is another
/// than the one it started on, or it doesn't run.
async fn bring_up(radios: &[Radio], ask: &Ask<'_>) -> Result<Result<(), String>, String> {
    let mut expected = Vec::new();
    let mut configs = Vec::new();
    let mut changed = false;
    for radio in radios {
        let path = format!("/run/wrenway-hal/{}.hostapd", radio.interface);
        let (name, password) = ask.household.unzip();
        let config = configuration(radio, name, password, ask.country)?;
        expected.push(radio.interface.clone());
        if ask.household.is_none() && radio.pair {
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
    let sys = Path::new(crate::interfaces::SYSFS);
    let links: Vec<String> = radios.iter().map(|r| link(sys, &r.interface)).collect();
    let args = format!("CONFIGS={}\nLINKS={}\n", configs.join(" "), links.join(" "));
    changed |= fs::read_to_string(RADIOS).ok().as_ref() != Some(&args);
    fs::write(RADIOS, args).map_err(|e| e.to_string())?;
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let started = match changed || services::state(UNIT).await? != "active" {
        true => services::restart(UNIT).await,
        false => Ok(()),
    };
    if started.is_ok() {
        for _ in 0..28 {
            let mut ready = true;
            for iface in &expected {
                let info = Command::new("iw").args(["dev", iface, "info"]).output().await.map_err(|e| e.to_string())?;
                ready &= serving(&String::from_utf8_lossy(&info.stdout));
            }
            if ready {
                for iface in &expected {
                    set_hairpin(iface).await;
                }
                return Ok(Ok(()));
            }
            // hostapd that gave up isn't waited for. procd tells nothing of one it starts again.
            if !platform::openwrt() && services::state(UNIT).await? != "active" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }
    Ok(Err(refused(&hostapd_said(since).await).unwrap_or_else(|| "it did not come up".into())))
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
    fn a_radio_that_went_and_came_back_under_the_same_name_is_another_one() {
        let sys = tempfile::tempdir().unwrap();
        let interface = sys.path().join("class/net/wlx020000000001");
        fs::create_dir_all(interface.join("phy80211")).unwrap();
        fs::create_dir_all(sys.path().join("class/ieee80211/phy0")).unwrap();
        fs::write(interface.join("ifindex"), "4\n").unwrap();
        let before = there(sys.path());
        assert_eq!(before, ["phy0", "wlx020000000001 (4)"]);
        assert_eq!(there(sys.path()), before);

        fs::write(interface.join("ifindex"), "7\n").unwrap();
        assert_ne!(there(sys.path()), before);
    }

    #[test]
    fn interface_combinations_use_the_ap_quota() {
        assert!(!simultaneous_aps("#{ managed } <= 4, #{ AP } <= 1"));
        assert!(simultaneous_aps("#{ managed } <= 1, #{ AP, mesh point } <= 8"));
        assert!(!simultaneous_aps("#{ AP/VLAN } <= 3"));
    }
    #[test]
    fn a_radio_has_each_band_it_lists_a_channel_of_however_iw_prints_the_frequency() {
        let listing = |channels: &str| format!("\tBand 1:\n\t\tFrequencies:\n{channels}\tSupported commands:\n");
        let both = listing("\t\t\t* 2412 MHz [1] (20.0 dBm)\n\t\t\t* 5180 MHz [36] (20.0 dBm)\n");
        assert!(standards(&both, 'g').is_some() && standards(&both, 'a').is_some());
        let fractions = listing("\t\t\t* 2412.0 MHz [1] (20.0 dBm)\n");
        assert!(standards(&fractions, 'g').is_some() && standards(&fractions, 'a').is_none());
        let five = listing("\t\t\t* 5180.0 MHz [36] (20.0 dBm)\n\t\t\t* 5200.0 MHz [40] (20.0 dBm)\n");
        assert!(standards(&five, 'g').is_none() && standards(&five, 'a').is_some());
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
            phy: "phy0".into(),
            on_five: false,
            own_rules: false,
            address: "020000ba5412".into(),
            pair: true,
            survey: true,
            fast_handover: true,
            two_four: Some(Standards { n: true, ac: false, wide: false }),
            five: None,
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
        let setup = configuration(&radio, None, None, None).unwrap();
        assert!(setup.contains("ssid=wrenway-ba5412\n"));
        assert!(setup.contains("wpa_key_mgmt=OWE"));
        assert_eq!(setup.matches("owe_transition_ifname=").count(), 2);
        let live = configuration(&radio, Some("Den"), Some("example pass"), None).unwrap();
        assert!(live.contains("ssid2=44656e"));
        assert!(!live.contains("wrenway-"));
        assert!(configuration(&radio, Some("Den"), Some("bad\npassword"), None).is_err());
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
        let setup = networks(&configuration(&capable(), None, None, None).unwrap());
        assert_eq!(setup.len(), 2, "the open network and its Enhanced Open one");
        let household = networks(&configuration(&capable(), Some("Den"), Some("example pass"), None).unwrap());
        assert_eq!(household.len(), 1);
        let single = networks(&configuration(&one_network(), None, None, None).unwrap());
        assert_eq!(single.len(), 1, "one open network");
        let plain = networks(&configuration(&one_network(), Some("Den"), Some("example pass"), None).unwrap());
        for network in setup.iter().chain(&household).chain(&single).chain(&plain) {
            assert!(network.lines().any(|l| l == "ap_isolate=1"), "{network}");
            assert!(network.lines().any(|l| l == "bridge=lan"), "{network}");
        }
    }
    #[test]
    fn a_capable_radio_picks_its_own_channel_and_announces_fast_handover_as_before() {
        let setup = configuration(&capable(), None, None, None).unwrap();
        let household = configuration(&capable(), Some("Den"), Some("example pass"), None).unwrap();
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
        let setup = configuration(&one_network(), None, None, None).unwrap();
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
            let config = configuration(&one_network(), name, password, None).unwrap();
            assert!(lines(&config).contains(&"channel=6"), "{config}");
            assert!(!config.contains("acs"), "{config}");
        }
        let five = Radio { two_four: None, five: Some(Standards::default()), ..one_network() };
        assert!(lines(&configuration(&five, None, None, None).unwrap()).contains(&"channel=36"));
    }

    #[test]
    fn a_radio_without_fast_handover_serves_plain_wpa2() {
        let household = configuration(&one_network(), Some("Den"), Some("example pass"), None).unwrap();
        let lines = lines(&household);

        assert!(lines.contains(&"wpa_key_mgmt=WPA-PSK") && lines.contains(&"wpa=2"), "{household}");
        assert!(lines.contains(&"rsn_pairwise=CCMP") && lines.contains(&"wpa_passphrase=example pass"));
        for ft in ["FT-PSK", "mobility_domain", "nas_identifier", "ft_"] {
            assert!(!household.contains(ft), "{ft}: {household}");
        }
        // Fast handover goes with the driver, not with how many networks the radio serves.
        let pair_without = Radio { fast_handover: false, ..capable() };
        assert!(!configuration(&pair_without, Some("Den"), Some("example pass"), None).unwrap().contains("FT-PSK"));
        let one_with = Radio { fast_handover: true, ..one_network() };
        assert!(configuration(&one_with, Some("Den"), Some("example pass"), None).unwrap().contains("FT-PSK"));
    }

    #[test]
    fn a_radio_whose_firmware_takes_the_devices_in_is_told_by_its_driver() {
        for own in ["brcmfmac", "mwifiex_pcie", "mwifiex_usb", "ath6kl_sdio", "rtl8723bs"] {
            assert!(!hostapd_runs_it_all(Some(own)), "{own}");
        }
        for driver in ["ath9k", "mt7921e", "iwlwifi", "rtw89_8852be", "brcmsmac"] {
            assert!(hostapd_runs_it_all(Some(driver)), "{driver}");
        }
        assert!(hostapd_runs_it_all(None));
    }

    #[test]
    fn a_radio_surveys_its_channels_when_its_survey_dump_lists_any() {
        assert!(!surveys(""), "a Raspberry Pi's lists none");
        let intel = "Survey data from wlan0\n\tchannel active time:\t\t4011 ms\n\tchannel receive time:\t\t37 ms\n";
        assert!(!surveys(intel), "times of no channel");
        let dump =
            "Survey data from wlan0\n\tfrequency:\t\t\t2412 MHz\nSurvey data from wlan0\n\tfrequency:\t\t\t2417 MHz\n";
        assert!(surveys(dump), "measured yet or not");
        assert!(surveys("Survey data from wlan0\n\tfrequency:\t2412 MHz\n\tnoise:\t-95 dBm\n"));
    }

    /// The bands of a Raspberry Pi 5's radio, as `iw phy … info` lists them, cut short.
    const PI5: &str = "Wiphy phy0\n\tSupported interface modes:\n\t\t * managed\n\t\t * AP\n\tBand 1:\n\t\tCapabilities: 0x1022\n\t\t\tHT20/HT40\n\t\tFrequencies:\n\t\t\t* 2412.0 MHz [1] (20.0 dBm)\n\t\t\t* 2437.0 MHz [6] (20.0 dBm)\n\tBand 2:\n\t\tCapabilities: 0x1062\n\t\t\tHT20/HT40\n\t\tVHT Capabilities (0x00001020):\n\t\t\tMax MPDU length: 3895\n\t\tFrequencies:\n\t\t\t* 5180.0 MHz [36] (20.0 dBm)\n\tSupported commands:\n\t\t * new_interface\n";

    #[test]
    fn a_radio_runs_at_the_fastest_standards_it_lists_for_its_band() {
        assert_eq!(standards(PI5, 'g'), Some(Standards { n: true, ac: false, wide: false }));
        assert_eq!(standards(PI5, 'a'), Some(Standards { n: true, ac: true, wide: true }));
        // A radio with no HT listed, 802.11g alone.
        let legacy = "Wiphy phy1\n\tBand 1:\n\t\tBitrates (non-HT):\n\t\t\t* 1.0 Mbps\n\t\tFrequencies:\n\t\t\t* 2412 MHz [1] (20.0 dBm)\n";
        assert_eq!(standards(legacy, 'g'), Some(Standards::default()));
        let config =
            configuration(&Radio { two_four: Some(Standards::default()), ..capable() }, None, None, None).unwrap();
        assert!(!config.contains("ieee80211n") && !config.contains("ieee80211ac"), "{config}");
    }

    #[test]
    fn on_5_ghz_a_radio_with_vht_is_80_mhz_wide() {
        let fixed = Radio { two_four: None, five: standards(PI5, 'a'), ..one_network() };
        let config = configuration(&fixed, Some("Den"), Some("example pass"), None).unwrap();
        let lines = lines(&config);
        for line in
            ["hw_mode=a", "channel=36", "ieee80211n=1", "ieee80211ac=1", "ht_capab=[HT40+]", "vht_oper_chwidth=1"]
        {
            assert!(lines.contains(&line), "{line}: {config}");
        }
        assert!(lines.contains(&"vht_oper_centr_freq_seg0_idx=42"), "around channel 42: {config}");
        // Where it picks its channel itself, it picks the centre too.
        let surveying = configuration(&Radio { survey: true, ..fixed }, None, None, None).unwrap();
        assert!(surveying.contains("vht_oper_chwidth=1") && !surveying.contains("seg0"), "{surveying}");
    }

    /// A Raspberry Pi 5's radio as it lists both its bands.
    fn pi5() -> Radio {
        Radio { two_four: standards(PI5, 'g'), five: standards(PI5, 'a'), ..one_network() }
    }

    /// `radio` where it may serve on 5 GHz.
    fn on_five(radio: Radio) -> Radio {
        Radio { on_five: true, ..radio }
    }

    #[test]
    fn a_radio_asked_plainly_serves_one_network_on_a_fixed_channel_on_2_4_ghz() {
        let all = Radio { five: standards(PI5, 'a'), ..on_five(capable()) };
        for (name, password) in [(None, None), (Some("Den"), Some("example pass"))] {
            let config = configuration(&all.plainly(), name, password, Some("NZ")).unwrap();
            let lines = lines(&config);
            assert!(lines.contains(&"hw_mode=g") && lines.contains(&"channel=6"), "{config}");
            for none in ["owe", "acs", "FT-PSK", "ieee80211ac", "HT40"] {
                assert!(!config.contains(none), "{none}: {config}");
            }
        }
        let five_only = Radio { two_four: None, ..all };
        let config = configuration(&five_only.plainly(), Some("Den"), Some("example pass"), None).unwrap();
        assert!(lines(&config).contains(&"channel=36") && !config.contains("HT40"), "{config}");
        assert_eq!(five_only.plainly().plainly(), five_only.plainly());
    }

    #[test]
    fn what_a_radio_was_found_to_serve_reads_back_as_it_was_kept() {
        for fit in [Fit::plain(None), Fit::plain(Some("NZ")), Fit::Unusable] {
            assert_eq!(Fit::read(&fit.written()), Some(fit));
        }
        assert_eq!(Fit::read(""), None);
    }

    #[test]
    fn a_radio_that_may_only_listen_on_5_ghz_doesnt_serve_on_it() {
        let listing = |after: &str| {
            ["5180.0 MHz [36]", "5200.0 MHz [40]", "5220.0 MHz [44]", "5240.0 MHz [48]"]
                .map(|channel| format!("\t\t\t* {channel} {after}\n"))
                .concat()
        };
        assert!(may_serve_on_five(&listing("(22.0 dBm)")));
        assert!(may_serve_on_five(&listing("(22.0 dBm)").replace(".0 MHz", " MHz")), "as iw printed it before");
        // As one of Intel's lists them.
        assert!(!may_serve_on_five(&listing("(22.0 dBm) (no IR)")));
        assert!(!may_serve_on_five(&listing("(22.0 dBm) (no IR, radar detection)")));
        assert!(!may_serve_on_five(&listing("(20.0 dBm) (radar detection)")));
        assert!(!may_serve_on_five(&listing("(disabled)")));
        assert!(!may_serve_on_five("\t\t\t* 5180.0 MHz [36] (22.0 dBm)\n"), "80 MHz takes all four");
        assert!(!may_serve_on_five(""));
    }

    #[test]
    fn a_radio_with_rules_of_its_own_is_told_no_country() {
        let reg = "global\ncountry NZ: DFS-UNSET\n\t(2402 - 2482 @ 40), (N/A, 36), (N/A)\n\nphy#1 (self-managed)\ncountry 00: DFS-UNSET\n\nphy#2\ncountry NZ: DFS-UNSET\n";
        assert!(own_rules(reg, "phy1"));
        assert!(!own_rules(reg, "phy0") && !own_rules(reg, "phy2") && !own_rules(reg, "phy11"));

        let intel = Radio { own_rules: true, ..one_network() };
        let config = configuration(&intel, Some("Den"), Some("example pass"), Some("NZ")).unwrap();
        assert!(!config.contains("country_code") && !config.contains("ieee80211d"), "{config}");
        assert!(configuration(&intel, Some("Den"), Some("example pass"), Some("nz")).is_err());
    }

    #[test]
    fn a_card_serves_a_wifi_when_it_lists_access_point_as_a_mode_of_its_own() {
        assert!(serves(PI5));
        assert!(!serves("\tSupported interface modes:\n\t\t * managed\n\t\t * AP/VLAN\n\t\t * monitor\n"));
        assert!(!serves(""));
    }

    #[test]
    fn without_a_country_a_radio_with_5_ghz_stays_on_2_4_ghz_on_a_channel_every_country_allows() {
        for (name, password) in [(None, None), (Some("Den"), Some("example pass"))] {
            let config = configuration(&pi5(), name, password, None).unwrap();
            let lines = lines(&config);
            assert!(lines.contains(&"hw_mode=g") && lines.contains(&"channel=6"), "{config}");
            assert!(!config.contains("country_code") && !config.contains("ieee80211d"), "{config}");
            assert!(!config.contains("ieee80211ac"), "{config}");
        }
    }

    #[test]
    fn with_a_country_a_radio_with_5_ghz_serves_on_channel_36_by_its_rules() {
        let config = configuration(&on_five(pi5()), Some("Den"), Some("example pass"), Some("NZ")).unwrap();
        let lines = lines(&config);
        for line in ["country_code=NZ", "ieee80211d=1", "hw_mode=a", "channel=36", "ieee80211ac=1"] {
            assert!(lines.contains(&line), "{line}: {config}");
        }
        assert!(lines.contains(&"vht_oper_centr_freq_seg0_idx=42"), "channels 36 to 48: {config}");
        // One that picks its own channel picks none that needs radar detection.
        let surveying = Radio { five: standards(PI5, 'a'), ..capable() };
        let config = configuration(&on_five(surveying), Some("Den"), Some("example pass"), Some("CL")).unwrap();
        let lines = self::lines(&config);
        for line in ["country_code=CL", "hw_mode=a", "channel=acs_survey", "acs_exclude_dfs=1"] {
            assert!(lines.contains(&line), "{line}: {config}");
        }
    }

    #[test]
    fn with_a_country_that_allows_no_5_ghz_without_radar_the_radio_stays_on_2_4_ghz_by_its_rules() {
        let config = configuration(&pi5(), Some("Den"), Some("example pass"), Some("KE")).unwrap();
        let lines = lines(&config);
        for line in ["country_code=KE", "ieee80211d=1", "hw_mode=g", "channel=6"] {
            assert!(lines.contains(&line), "{line}: {config}");
        }
    }

    #[test]
    fn with_a_country_a_radio_without_5_ghz_stays_on_2_4_ghz_by_its_rules() {
        for radio in [capable(), one_network()] {
            let config = configuration(&radio, Some("Den"), Some("example pass"), Some("JP")).unwrap();
            let lines = lines(&config);
            assert!(lines.contains(&"country_code=JP") && lines.contains(&"hw_mode=g"), "{config}");
            assert!(!config.contains("acs_exclude_dfs") && !config.contains("ieee80211ac"), "{config}");
        }
        // One with 5 GHz alone stays there, with a country or without.
        let five_only = Radio { two_four: None, five: standards(PI5, 'a'), ..one_network() };
        for (country, radio) in [(None, five_only.clone()), (Some("JP"), on_five(five_only))] {
            let config = configuration(&radio, Some("Den"), Some("example pass"), country).unwrap();
            assert!(lines(&config).contains(&"hw_mode=a"), "{config}");
        }
    }

    #[test]
    fn a_country_is_two_capital_letters_or_the_configuration_is_refused() {
        assert!(country_code("NZ") && country_code("CL"));
        for country in ["nz", "N", "NZL", "N\n", "1Z", "ÅZ"] {
            assert!(!country_code(country), "{country:?}");
            assert!(configuration(&pi5(), Some("Den"), Some("example pass"), Some(country)).is_err());
        }
    }

    /// What `iw reg get` lists, with the kernel's domain for `country` from the regulatory database
    /// (`rules`), and a radio's own domain after it.
    fn reg(country: &str, rules: &str) -> String {
        format!(
            "global\ncountry {country}: DFS-ETSI\n{rules}\nphy#0\ncountry 99: DFS-UNSET\n\t(2402 - 2482 @ 40), (6, 20), (N/A)\n\t(5170 - 5250 @ 80), (6, 20), (N/A)\n"
        )
    }

    #[test]
    fn the_country_allows_5_ghz_where_its_domain_has_channels_36_to_48_at_80_mhz_without_radar() {
        let open = "\t(2400 - 2483 @ 40), (N/A, 20), (N/A)\n\t(5150 - 5250 @ 80), (N/A, 23), (N/A), NO-OUTDOOR, AUTO-BW\n\t(5250 - 5350 @ 80), (N/A, 20), (0 ms), NO-OUTDOOR, DFS, AUTO-BW\n";
        assert!(five_ghz_allowed(&reg("CH", open), "CH"));
        assert!(!five_ghz_allowed(&reg("CH", open), "AT"), "another country's domain");

        let radar = "\t(2402 - 2482 @ 40), (N/A, 20), (N/A)\n\t(5170 - 5250 @ 80), (N/A, 20), (0 ms), DFS\n";
        let listen_only = "\t(2402 - 2482 @ 40), (N/A, 20), (N/A)\n\t(5170 - 5250 @ 80), (N/A, 20), (N/A), NO-IR\n";
        let passive = "\t(5170 - 5250 @ 80), (N/A, 20), (N/A), AUTO-BW, PASSIVE-SCAN\n";
        let narrow = "\t(2402 - 2482 @ 40), (N/A, 20), (N/A)\n\t(5170 - 5250 @ 20), (N/A, 20), (N/A)\n";
        let two_four = "\t(2402 - 2482 @ 40), (N/A, 20), (N/A)\n";
        let part = "\t(5170 - 5210 @ 80), (N/A, 20), (N/A)\n";
        for rules in [radar, listen_only, passive, narrow, two_four, part] {
            assert!(!five_ghz_allowed(&reg("CH", rules), "CH"), "{rules}");
        }
        // The kernel's domain is still the world's: the radio's own allows nothing.
        assert!(!five_ghz_allowed(&reg("00", passive), "99"));
        assert!(!five_ghz_allowed("", "CH"));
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
    #[test]
    fn the_screen_shows_the_households_wifi_whatever_serves_it_and_the_setup_wifi_where_it_came_up() {
        let household = Some("Attic Loft");
        let no_radio = Err("no usable local radio".to_string());
        assert_eq!(on_the_screen(household, &Ok(Some("Attic Loft".into())), true), household, "on the box's radio");
        assert_eq!(on_the_screen(household, &no_radio, true), household, "on access points alone");
        assert_eq!(on_the_screen(household, &Err("switched off (rfkill)".into()), true), household, "refused");
        assert_eq!(on_the_screen(household, &Ok(Some("Attic Loft".into())), false), None, "taken off the screen");
        assert_eq!(on_the_screen(None, &Ok(Some("wrenway-0a0b0c".into())), true), Some("wrenway-0a0b0c"));
        assert_eq!(on_the_screen(None, &Ok(None), true), None, "no setup Wi-Fi came up");
        assert_eq!(on_the_screen(None, &Ok(Some("wrenway-0a0b0c".into())), false), None);
    }
}
