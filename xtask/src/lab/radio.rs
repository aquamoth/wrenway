//! `lab wifi radio`: the box's own radio, a simulated one on the Wi-Fi lab's medium, made to serve
//! one network at a time, as a Raspberry Pi's does. `lab/wifi/demo box` boots the box, the client
//! and the station, then runs it.
//!
//! The box gets a cable to the medium: a NIC plugged into its spare PCIe root port while it runs
//! (QMP's `netdev_add` and `device_add`), its tap on the namespace's `medium` bridge. The HAL numbers
//! the box's ports once, as it first starts after a boot, so a NIC plugged in later is no port.
//! The client hands the box, over SSH, as `lab deploy` does: vwifi-client (built by
//! `lab/wifi/prepare`), mac80211_hwsim for the box's kernel with `lab/wifi/hwsim.patch` (built by
//! `lab/wifi/hwsim` the first time a kernel needs it), and `radio.sh`, which loads them, makes the
//! radio, and starts the HAL and the core again, so the core learns the box has a radio.
//!
//! The radio goes with the box: after `lab reset` or a reboot, run it again.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use serde_json::json;

use super::{Lab, agent::Agent, cables, qmp, say};

/// The box's cable to the medium: its NIC's hardware address (`radio.sh` finds it by it), its tap in
/// the namespace, and the spare root port it is plugged into ([`super::box_qemu`]).
pub const AIR_MAC: &str = "02:00:00:00:10:04";
const AIR_TAP: &str = "boxair";
pub const AIR_ROOT_PORT: &str = "rootair";

/// The radio's hardware address, as `radio.sh` asks vwifi-client for it. The setup Wi-Fi is named
/// for its last six hex digits ([`setup_name`]).
const RADIO_MAC: &str = "02:00:00:00:30:01";

/// Where the box keeps what it is handed, and where the client keeps it on the way.
const ON_BOX: &str = "/run/wrenway-lab-radio";
const IN_CLIENT: &str = "/tmp/wrenway-lab-radio.tar.gz";

/// The box's setup Wi-Fi, as the HAL names it for the radio's hardware address: `wrenway-` and its
/// last six hex digits.
pub fn setup_name() -> String {
    format!("wrenway-{}", RADIO_MAC.replace(':', "")[6..].to_ascii_lowercase())
}

pub fn radio(lab: &Lab) -> Result<(), String> {
    let inside = lab.inside().ok_or("the lab isn't up; `lab/wifi/demo box` starts it")?;
    if fs::read_to_string(lab.run.join("profile")).unwrap_or_default() != super::DEBUG {
        return Err("the box runs the shipped image, which has no SSH; `lab/wifi/demo box` boots the debug one".into());
    }
    cables::in_namespace(inside, &["link", "show", "dev", "medium"])
        .map_err(|_| "the medium isn't there; `lab/wifi/demo box` boots the station with it")?;
    let assets = lab.state.join("wifi");
    let vwifi = assets.join("vwifi-client");
    if !vwifi.exists() {
        return Err(format!("{} is missing; `lab/wifi/prepare` builds it", vwifi.display()));
    }
    let (mut agent, kernel, upstream) = started(lab)?;
    let module = hwsim(lab, &assets, &kernel, &upstream)?;

    plug(lab, inside)?;

    let pack = assets.join("radio");
    let _ = fs::remove_dir_all(&pack);
    fs::create_dir_all(&pack).map_err(|e| format!("{}: {e}", pack.display()))?;
    for (from, to) in [(vwifi.as_path(), "vwifi-client"), (module.as_path(), "mac80211_hwsim.ko")] {
        fs::copy(from, pack.join(to)).map_err(|e| format!("{}: {e}", from.display()))?;
    }
    fs::write(pack.join("radio.sh"), include_str!("radio.sh")).map_err(|e| format!("{}: {e}", pack.display()))?;
    let tar = assets.join("radio.tar.gz");
    let packed = Command::new("tar").arg("-czf").arg(&tar).arg("-C").arg(&pack).arg(".").status();
    if !packed.is_ok_and(|s| s.success()) {
        return Err("can't pack the radio's files".into());
    }
    let bytes = fs::read(&tar).map_err(|e| format!("{}: {e}", tar.display()))?;
    agent.write_file(IN_CLIENT, &bytes).map_err(|e| format!("copying into the client: {e}"))?;

    say("the box loads its radio, and starts the HAL and the core again");
    let script = format!(
        "{} < {IN_CLIENT}\nstatus=$?\nrm -f {IN_CLIENT}\nexit $status",
        ssh(&format!("rm -rf {ON_BOX} && mkdir -p {ON_BOX} && tar -xzf - -C {ON_BOX} && sh {ON_BOX}/radio.sh"))
    );
    let ran = agent.exec(&script, Duration::from_secs(5 * 60))?;
    for line in ran.out.lines().chain(ran.err.lines()).filter(|l| !l.starts_with("SERVES ")) {
        say(&format!("the box: {line}"));
    }
    let serves = ran.out.lines().find_map(|l| l.strip_prefix("SERVES "));
    match (ran.code, serves) {
        (Some(0), Some(name)) => {
            say(&format!("the box's radio serves {name}"));
            Ok(())
        }
        (Some(255), _) => Err(format!("the client can't SSH to the box at router.local: {}", ran.err.trim())),
        _ => Err("the box couldn't bring its radio up (it says why above)".into()),
    }
}

/// How long [`started`] waits for the client and the box, as after `lab up`.
const START: Duration = Duration::from_secs(4 * 60);

/// The client's guest agent, once it answers, and the box's kernel and its upstream version, once
/// the box answers SSH from the client and its HAL has numbered the ports: only then may the box get
/// its cable to the medium. Waits up to [`START`] for both.
fn started(lab: &Lab) -> Result<(Agent, String, String), String> {
    let began = Instant::now();
    let mut waiting = false;
    let mut last = String::new();
    while began.elapsed() < START {
        match Agent::connect(&lab.socket("client.agent")) {
            Err(e) => last = format!("the client's guest agent doesn't answer ({e})"),
            Ok(mut agent) => {
                let ran =
                    agent.exec(&ssh("test -s /run/wrenway-hal/ports.conf && uname -rv"), Duration::from_secs(30))?;
                match (ran.code, kernel(&ran.out)) {
                    (Some(0), Some((kernel, upstream))) => return Ok((agent, kernel, upstream)),
                    (Some(255), _) => {
                        last = format!("the client can't SSH to the box at router.local: {}", ran.err.trim())
                    }
                    _ => last = "the box's HAL hasn't started yet".into(),
                }
            }
        }
        if !waiting {
            say("waiting for the client and the box to start");
            waiting = true;
        }
        thread::sleep(Duration::from_secs(3));
    }
    Err(format!("gave up after {} s: {last}", START.as_secs()))
}

/// A command run on the box, over SSH from the client, as `ssh router.local` in its terminal does.
fn ssh(command: &str) -> String {
    format!("runuser -u user -- ssh -o BatchMode=yes -o ConnectTimeout=10 router.local '{command}'")
}

/// The box's kernel, and its upstream version, from `uname -rv`: `6.12.122+deb13-amd64 #1 SMP
/// PREEMPT_DYNAMIC Debian 6.12.122-1 (2025-12-01)`.
fn kernel(uname: &str) -> Option<(String, String)> {
    let kernel = uname.split_whitespace().next()?.to_string();
    let debian = uname.split("Debian ").nth(1)?;
    let upstream = debian.split(['-', ' ', '+']).next()?.to_string();
    Some((kernel, upstream))
}

/// mac80211_hwsim for `kernel`, serving one network at a time: built the first time a kernel needs it.
fn hwsim(lab: &Lab, assets: &Path, kernel: &str, upstream: &str) -> Result<PathBuf, String> {
    let module = assets.join(format!("hwsim-{kernel}.ko"));
    if module.exists() {
        return Ok(module);
    }
    say(&format!("building mac80211_hwsim for the box's kernel, {kernel} (once per kernel; a few minutes)"));
    let log = assets.join("hwsim.log");
    let out = fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| format!("{}: {e}", log.display()))?;
    let mut build = Command::new("timeout");
    build.args(["900", "bash"]).arg(lab.root.join("lab/wifi/hwsim")).args([kernel, upstream]).stdout(out).stderr(err);
    // Podman keeps its state in the user's own runtime directory, not the Wi-Fi lab's.
    if let Some(runtime) = super::user_runtime() {
        build.env("XDG_RUNTIME_DIR", runtime);
    }
    if !build.status().is_ok_and(|s| s.success()) || !module.exists() {
        return Err(format!("the build of mac80211_hwsim failed, or took over 15 minutes:\n{}", super::tail(&log, 10)));
    }
    Ok(module)
}

/// Plugs the box's cable to the medium in: its tap on `medium` (again, after the medium was made
/// anew), then, unless it is there, the NIC into the spare root port.
fn plug(lab: &Lab, inside: u32) -> Result<(), String> {
    if cables::in_namespace(inside, &["link", "show", "dev", AIR_TAP]).is_err() {
        cables::in_namespace(inside, &["tuntap", "add", AIR_TAP, "mode", "tap"])?;
    }
    cables::in_namespace(inside, &["link", "set", AIR_TAP, "master", "medium", "up"])?;
    let qmp = lab.socket("box.qmp");
    let plugged = qmp::execute_with(&qmp, "qom-get", json!({ "path": "/machine/peripheral/air", "property": "type" }));
    if plugged.is_ok() {
        return Ok(());
    }
    // A NIC plugged in before is gone with the box's restart; its netdev may not be.
    let _ = qmp::execute_with(&qmp, "netdev_del", json!({ "id": "air" }));
    qmp::execute_with(
        &qmp,
        "netdev_add",
        json!({ "type": "tap", "id": "air", "ifname": AIR_TAP, "script": "no", "downscript": "no" }),
    )
    .map_err(|e| format!("can't give the box its cable to the medium: {e}"))?;
    qmp::execute_with(
        &qmp,
        "device_add",
        json!({ "driver": "virtio-net-pci", "id": "air", "netdev": "air", "bus": AIR_ROOT_PORT, "mac": AIR_MAC }),
    )
    .map_err(|e| format!("can't plug the box's cable to the medium in: {e}"))?;
    say("the box's cable to the medium is plugged in");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_setup_wifi_is_named_for_the_radio() {
        assert_eq!(setup_name(), "wrenway-003001");
    }

    #[test]
    fn the_kernel_and_its_upstream_version_are_read_from_uname() {
        let uname = "6.12.122+deb13-amd64 #1 SMP PREEMPT_DYNAMIC Debian 6.12.122-1 (2025-12-01)\n";
        assert_eq!(kernel(uname), Some(("6.12.122+deb13-amd64".into(), "6.12.122".into())));
        assert_eq!(kernel("6.12.122+deb13-amd64 #1 SMP\n"), None);
    }
}
