//! An interface for each radio of the box's own. OpenWrt patches the kernel's Wi-Fi to make none by
//! itself, and a radio may come long after boot, once its firmware is loaded, so the HAL makes a
//! missing one each time it looks for the radios.

use std::{collections::BTreeSet, path::Path};

use crate::tools::run;

/// The radios in `sys` (normally `/sys`) that no interface is on, by name (`phy0`).
fn without_interface(sys: &Path) -> Vec<String> {
    let names = |dir: &str| -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(sys.join(dir)) else { return vec![] };
        entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    };
    let of_interface = |name: &String| {
        let phy = std::fs::canonicalize(sys.join("class/net").join(name).join("phy80211")).ok()?;
        Some(phy.file_name()?.to_string_lossy().into_owned())
    };
    let have: BTreeSet<String> = names("class/net").iter().filter_map(of_interface).collect();
    let mut without: Vec<String> = names("class/ieee80211").into_iter().filter(|phy| !have.contains(phy)).collect();
    without.sort();
    without
}

/// Makes an interface on each radio without one: `wlan0` on `phy0`.
pub async fn make_missing(sys: &Path) {
    for phy in without_interface(sys) {
        let interface = format!("wlan{}", phy.trim_start_matches(|c: char| !c.is_ascii_digit()));
        match run("iw", &["phy", &phy, "interface", "add", &interface, "type", "managed"]).await {
            Ok(_) => tracing::info!("made {interface} on the radio {phy}"),
            Err(e) => tracing::warn!("{e}"),
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_radio_without_an_interface_is_found_and_one_with_any_left_alone() {
        let sys = tempfile::tempdir().unwrap();
        let of = |path: &str| sys.path().join(path);
        for phy in ["phy0", "phy1"] {
            std::fs::create_dir_all(of(&format!("class/ieee80211/{phy}"))).unwrap();
        }
        std::fs::create_dir_all(of("class/net/ap1")).unwrap();
        std::fs::create_dir_all(of("class/net/lan")).unwrap();
        symlink(of("class/ieee80211/phy1"), of("class/net/ap1/phy80211")).unwrap();

        assert_eq!(without_interface(sys.path()), ["phy0"]);
    }
}
