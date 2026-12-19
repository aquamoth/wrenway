//! networkd's files: written only where they differ, as networkd would read them, and every file
//! in its runtime directory that isn't the HAL's removed. Then one `networkctl reload`, and each
//! link whose file changed is reconfigured: networkd may leave a port that left the bridge
//! unmanaged otherwise. A device whose `.netdev` file went (a group VLAN's) is deleted then:
//! networkd leaves it, and fails to make it again once its file is back (#298).

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    readback::files::settings,
    render::networkd::{DIRECTORY, Files},
    tools,
};

/// What to change in networkd's directory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// The files to write, by name.
    pub write: BTreeSet<String>,
    /// The files to remove, by name.
    pub remove: BTreeSet<String>,
    /// The links to reconfigure once networkd has read the files again.
    pub reconfigure: BTreeSet<String>,
    /// The devices to delete once networkd has read the files again: those the removed `.netdev`
    /// files made, unless a file still there makes it.
    pub delete: BTreeSet<String>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.write.is_empty() && self.remove.is_empty()
    }
}

/// What to change so that `on_disk` becomes `rendered`.
pub fn plan(on_disk: &BTreeMap<String, String>, rendered: &Files) -> Plan {
    let write: BTreeSet<String> = rendered
        .files
        .iter()
        .filter(|(name, text)| on_disk.get(*name).is_none_or(|now| settings(now) != settings(text)))
        .map(|(name, _)| name.clone())
        .collect();
    let remove: BTreeSet<String> = on_disk.keys().filter(|name| !rendered.files.contains_key(*name)).cloned().collect();
    let reconfigure =
        rendered.links.iter().filter(|(_, link)| write.contains(&link.file)).map(|(name, _)| name.clone()).collect();
    let made: BTreeSet<String> = rendered.files.iter().filter_map(|(name, text)| netdev(name, text)).collect();
    let delete = remove.iter().filter_map(|name| netdev(name, &on_disk[name])).filter(|d| !made.contains(d)).collect();
    Plan { write, remove, reconfigure, delete }
}

/// The device the file `name` makes, when it is a `.netdev` file: its `[NetDev]` section's `Name=`.
fn netdev(name: &str, text: &str) -> Option<String> {
    if !name.ends_with(".netdev") {
        return None;
    }
    settings(text).into_iter().find(|(section, key, _)| section == "NetDev" && key == "Name").map(|(_, _, value)| value)
}

/// Brings networkd's files to `rendered`, and has networkd read them when any changed.
pub async fn converge(rendered: &Files) -> Result<(), String> {
    let plan = plan(&tools::networkd_files()?, rendered);
    if plan.is_empty() {
        return Ok(());
    }
    tracing::info!("networkd: writing {:?}, removing {:?}", plan.write, plan.remove);
    std::fs::create_dir_all(DIRECTORY).map_err(|e| format!("{DIRECTORY}: {e}"))?;
    for name in &plan.write {
        // Written aside and renamed, so networkd never reads half a file.
        let (aside, path) = (format!("{DIRECTORY}/.{name}.new"), format!("{DIRECTORY}/{name}"));
        std::fs::write(&aside, &rendered.files[name]).map_err(|e| format!("{aside}: {e}"))?;
        std::fs::rename(&aside, &path).map_err(|e| format!("{path}: {e}"))?;
    }
    for name in &plan.remove {
        let path = format!("{DIRECTORY}/{name}");
        std::fs::remove_file(&path).map_err(|e| format!("{path}: {e}"))?;
    }
    tools::run("networkctl", &["reload"]).await?;
    for device in plan.delete.iter().filter(|d| exists(d)) {
        tracing::info!("networkd: deleting {device}, whose .netdev file went");
        tools::run("ip", &["link", "delete", "dev", device]).await?;
    }
    let present: Vec<&str> = plan.reconfigure.iter().map(String::as_str).filter(|l| exists(l)).collect();
    reconfigure(&present).await
}

/// Has networkd configure `links` again from their files.
pub async fn reconfigure(links: &[&str]) -> Result<(), String> {
    if links.is_empty() {
        return Ok(());
    }
    let mut args = vec!["reconfigure"];
    args.extend(links);
    tools::run("networkctl", &args).await.map(|_| ())
}

/// Whether the interface is there now. The bridge isn't, before networkd first makes it.
fn exists(interface: &str) -> bool {
    std::path::Path::new("/sys/class/net").join(interface).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{
        render,
        tests::{desired, ports},
    };

    fn files(wan: Option<u32>, served: &[u32]) -> Files {
        render(&desired(wan, served), &ports()).unwrap().networkd
    }

    #[test]
    fn the_same_files_again_change_nothing_and_a_comment_is_no_change() {
        let rendered = files(Some(1), &[2, 3]);
        let mut on_disk = rendered.files.clone();
        on_disk.get_mut("10-wrenway-lan.netdev").unwrap().insert_str(0, "# a note\n");

        assert!(plan(&on_disk, &rendered).is_empty());
    }

    #[test]
    fn a_port_that_moves_into_the_bridge_gets_its_file_written_and_is_reconfigured() {
        let before = files(Some(3), &[2]);
        let after = files(Some(3), &[1, 2]);

        let plan = plan(&before.files, &after);

        assert_eq!(plan.write, ["20-wrenway-port-1.network".to_string()].into());
        assert_eq!(plan.reconfigure, ["wp1".to_string()].into());
        assert!(plan.remove.is_empty());
    }

    #[test]
    fn a_file_that_isnt_the_hals_is_removed_and_a_missing_one_written() {
        let rendered = files(None, &[1, 2, 3]);
        let mut on_disk = rendered.files.clone();
        on_disk.remove("10-wrenway-lan.netdev");
        on_disk.insert("50-by-hand.network".into(), "[Match]\nName=wp1\n".into());

        let plan = plan(&on_disk, &rendered);

        assert_eq!(plan.write, ["10-wrenway-lan.netdev".to_string()].into());
        assert_eq!(plan.remove, ["50-by-hand.network".to_string()].into());
        assert!(plan.reconfigure.is_empty(), "a .netdev configures no link: networkd makes the bridge");
        assert!(plan.delete.is_empty(), "the bridge's .netdev is written, not removed");
    }

    /// The files with Home's subnet, on VLAN 10 when `vlan` is.
    fn with_home(vlan: Option<u16>) -> Files {
        let mut desired = desired(Some(1), &[2, 3]);
        desired.networks.groups =
            vec![wrenway_hal::GroupNetwork { id: "home".into(), address: "192.168.42.1".into(), prefix: 24, vlan }];
        render(&desired, &ports()).unwrap().networkd
    }

    #[test]
    fn a_group_vlan_that_goes_has_its_device_deleted_which_networkd_would_leave() {
        let (before, after) = (with_home(Some(10)), with_home(None));

        let plan = plan(&before.files, &after);

        assert_eq!(
            plan.remove,
            ["11-wrenway-lan.10.netdev".to_string(), "11-wrenway-lan.10.network".to_string()].into()
        );
        assert_eq!(plan.delete, ["lan.10".to_string()].into());
        assert!(super::plan(&after.files, &before).delete.is_empty(), "a VLAN that comes is networkd's to make");
    }

    #[test]
    fn a_device_a_file_still_makes_is_never_deleted_and_a_removed_network_file_deletes_nothing() {
        let rendered = with_home(Some(10));
        let mut on_disk = rendered.files.clone();
        on_disk.insert("50-by-hand.netdev".into(), "[NetDev]\nName=lan.10\nKind=vlan\n".into());
        on_disk.insert("50-by-hand.network".into(), "[Match]\nName=wp1\n".into());

        let plan = plan(&on_disk, &rendered);

        assert_eq!(plan.remove.len(), 2);
        assert!(plan.delete.is_empty(), "{:?}", plan.delete);
    }
}
