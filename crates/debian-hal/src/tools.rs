//! Running the OS's own tools (`ip`, `nft -j`, `tc`, `networkctl`, `systemctl`), and reading what they
//! list. A thin edge: what the output means is the readback's (pure) business.

use std::{collections::BTreeMap, process::Stdio};

use tokio::io::AsyncWriteExt;

use crate::{
    readback::{Seen, ip, networkd, nftables, tc},
    render::{
        networkd::DIRECTORY,
        nftables::{Family, TABLE},
    },
};

/// `program ARGS`, waited for: its output, or why it failed.
pub async fn run<S: AsRef<str>>(program: &str, args: &[S]) -> Result<String, String> {
    run_with_input(program, args, None).await
}

/// `program ARGS`, with `input` on its standard input when there is some.
pub async fn run_with_input<S: AsRef<str>>(program: &str, args: &[S], input: Option<&str>) -> Result<String, String> {
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    let command = || format!("{program} {}", args.join(" "));
    let mut child = tokio::process::Command::new(program)
        .args(&args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("can't run {}: {e}", command()))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(input.as_bytes()).await.map_err(|e| format!("{}: {e}", command()))?;
    }
    let out = child.wait_with_output().await.map_err(|e| format!("{}: {e}", command()))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("{} failed ({}): {}", command(), out.status, String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// networkd's description of its links, from `networkctl` (its `Describe` over D-Bus).
pub async fn networkd_links() -> Result<Vec<networkd::Link>, String> {
    networkd::links(&run("networkctl", &["--json=short", "status"]).await?)
}

/// Each file in networkd's runtime directory, by its name. A directory that isn't there holds none.
pub fn networkd_files() -> Result<BTreeMap<String, String>, String> {
    let entries = match std::fs::read_dir(DIRECTORY) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(format!("{DIRECTORY}: {e}")),
    };
    let mut files = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|e| format!("{DIRECTORY}: {e}"))?;
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(entry.path()).map_err(|e| format!("{}: {e}", entry.path().display()))?;
        files.insert(name, text);
    }
    Ok(files)
}

/// What the tools list now, for the networks area's readback. Before networkd first made the bridge
/// it filters nothing and nothing is in it.
pub async fn seen() -> Result<Seen, String> {
    let links = ip::links(&run("ip", &["-j", "address", "show"]).await?)?;
    let bridged = links.iter().any(|l| l.name == crate::render::BRIDGE);
    let (vlan_filtering, vlans) = match bridged {
        true => (
            ip::vlan_filtering(&run("ip", &["-d", "-j", "link", "show", "dev", crate::render::BRIDGE]).await?)?,
            ip::bridge_vlans(&run("bridge", &["-j", "vlan", "show"]).await?)?,
        ),
        false => (false, BTreeMap::new()),
    };
    Ok(Seen {
        rules: ip::rules(&run("ip", &["-j", "-N", "rule", "show"]).await?)?,
        links,
        networkd: networkd_links().await?,
        files: networkd_files()?,
        vlan_filtering,
        vlans,
    })
}

/// The nftables ruleset as listed now (`nft -j list ruleset`).
pub async fn nft_listing() -> Result<nftables::Listing, String> {
    nftables::listing(&run("nft", &["-j", "list", "ruleset"]).await?)
}

/// The set `name` of the HAL's table of `family` as listed now, its elements with their counters
/// (`nft -j list set`).
pub async fn nft_set(family: Family, name: &str) -> Result<String, String> {
    run("nft", &["-j", "list", "set", family.as_str(), TABLE, name]).await
}

/// Carries out `commands` (`{"nftables": […]}`) in one transaction (`nft -j -f -`).
pub async fn nft_apply(commands: &serde_json::Value) -> Result<(), String> {
    run_with_input("nft", &["-j", "-f", "-"], Some(&commands.to_string())).await.map(drop)
}

/// The qdiscs, classes and filters on `interface` as tc lists them now (`tc -j`, never `-s`).
pub async fn tc_listing(interface: &str) -> Result<tc::Listing, String> {
    let show = |what: &'static str| async move { run("tc", &["-j", what, "show", "dev", interface]).await };
    tc::listing(&show("qdisc").await?, &show("class").await?, &show("filter").await?)
}

/// Carries out `lines` (`class add dev …`) with one `tc -batch -`, which stops at the first that
/// fails.
pub async fn tc_batch(lines: &[String]) -> Result<(), String> {
    run_with_input("tc", &["-batch", "-"], Some(&format!("{}\n", lines.join("\n")))).await.map(drop)
}

/// The `InvocationID` of `unit`'s current run: a new one each time systemd starts it. Empty when it
/// has never run.
pub async fn invocation(unit: &str) -> Result<String, String> {
    Ok(run("systemctl", &["show", "--property=InvocationID", "--value", unit]).await?.trim().to_string())
}

/// The box's disks, as an install may use them ([`crate::disks`]): `lsblk`'s listing, the ESP the
/// firmware booted from, and each disk's place on the board, from udev.
pub async fn disks() -> Result<Vec<wrenway_hal::Disk>, String> {
    use crate::disks;
    let text = run("lsblk", &disks::LSBLK).await?;
    let listing: disks::Listing = serde_json::from_str(&text).map_err(|e| format!("lsblk's listing: {e}"))?;
    let loader = std::fs::read(disks::LOADER_DEVICE_PART_UUID).ok().and_then(|v| disks::loader_partition(&v));
    let position =
        |maj_min: &str| std::fs::read_to_string(disks::udev_record(maj_min)).ok().and_then(|r| disks::bus_position(&r));
    Ok(disks::listed(&listing, usr_disk().as_deref(), loader.as_deref(), position))
}

/// The disk `/usr` is on ([`crate::disks::usr_disk`]), from the device it is mounted from.
#[cfg(target_os = "linux")]
fn usr_disk() -> Option<String> {
    let device = rustix::fs::stat("/usr").ok()?.st_dev;
    crate::disks::usr_disk(std::path::Path::new("/sys"), (rustix::fs::major(device), rustix::fs::minor(device)))
}

#[cfg(not(target_os = "linux"))]
fn usr_disk() -> Option<String> {
    None
}

/// `unit`'s run as systemd shows it: its `InvocationID` (new with each start), `ActiveState` and
/// `StatusText`.
pub async fn unit_state(unit: &str) -> Result<(String, String, String), String> {
    let text = run("systemctl", &["show", "--property=InvocationID,ActiveState,StatusText", unit]).await?;
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
            .unwrap_or("")
            .to_owned()
    };
    Ok((value("InvocationID"), value("ActiveState"), value("StatusText")))
}
