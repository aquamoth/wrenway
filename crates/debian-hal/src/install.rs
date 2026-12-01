//! Installing onto the box's disk from the install stick: what the HAL and the install program
//! (`wrenway-install`, `src/bin/`) agree on, and their decisions (pure). See "Install on this box" in
//! `docs/design/hal.md`.
//!
//! The HAL writes the request ([`Request`], at [`REQUEST`]) and starts the image's [`UNIT`] through
//! PID 1, as it starts the factory reset's unit (ADR 0002: the unit is the HAL's own, with the
//! privileges partitioning needs). The program says each phase as the unit's status text
//! (`sd_notify` `STATUS=`, [`status`]), which the HAL follows over the system bus and streams
//! ([`seen`]). The program:
//!
//! 1. checks the box runs live and the disk can still take an install;
//! 2. copies the core's carried snapshot into a staging tree for the new `/var` ([`staged`]);
//! 3. mounts the stick's ESP read-only ([`STICK_ESP`]) and runs `systemd-repart` with the image's
//!    definitions ([`repart`]): a fresh ESP with the stick ESP's files, slot A copied from the stick, an empty slot B, and `/var` from the staging tree;
//! 4. registers the disk in the firmware's boot menu ([`bootctl`]; a firmware that refuses is only
//!    logged, since the fallback path boots the disk anyway);
//! 5. syncs, says "remove the stick" on the page and the screen, locks itself in memory, and waits
//!    for the stick to go ([`wait_until_gone`]): pulling it takes `/usr` away, so nothing may be
//!    loaded from it after;
//! 6. restarts the box with `reboot(2)`, not through PID 1, whose shutdown runs programs from `/usr`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use wrenway_hal::InstallPhase;

/// The image's unit that runs the install program.
pub const UNIT: &str = "wrenway-install.service";

/// Where the HAL writes the request: its own runtime directory.
pub const REQUEST: &str = "/run/wrenway-hal/install.json";

/// Where the install program works: the staging tree for `/var`, and where it mounts the new ESP.
pub const WORK: &str = "/run/wrenway-install";

/// The staging tree for the new `/var`, which the `/var` definition copies its files from.
pub const STAGING: &str = "/run/wrenway-install/var";

/// Where the new ESP is mounted for `bootctl`.
pub const ESP_MOUNT: &str = "/run/wrenway-install/esp";

/// What `bootctl` is run with: `--boot-path` names the new ESP, whose partition type is the ESP's,
/// not XBOOTLDR's, which `bootctl` checks otherwise. (The live box's `/boot` is the stick's
/// automount, which fails on the read-only stick, and `bootctl` looks there unless told.)
pub const BOOTCTL_ENV: &str = "SYSTEMD_RELAX_XBOOTLDR_CHECKS";

/// Where the stick's ESP is mounted, read-only, for the new ESP to copy its files from. Not `/boot`:
/// the live box's automount there checks the file system first, which fails on a read-only stick.
pub const STICK_ESP: &str = "/run/wrenway-install/stick-esp";

/// The installed disk's layout: where `systemd-sysinstall` looks for it too.
pub const DEFINITIONS: &str = "/usr/lib/repart.sysinstall.d";

/// What the HAL asks the install program to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The disk to install onto, by its kernel name (`nvme0n1`).
    pub disk: String,
    /// The directory the core wrote its snapshot into, on the live `/var`: the same place on the new
    /// `/var` gets it.
    pub carry: String,
}

/// `systemd-repart`'s arguments: the disk erased whole and laid out from the image's definitions, every
/// partition it makes with a fresh UUID (slot A keeps the stick's, which it copies).
pub fn repart(device: &str) -> Vec<String> {
    ["--definitions", DEFINITIONS, "--empty=force", "--seed=random", "--dry-run=no", "--no-pager", device]
        .map(String::from)
        .to_vec()
}

/// `bootctl`'s arguments: systemd-boot onto the new ESP, and a boot entry for it at the top of the
/// firmware's boot menu. No entry directory and the machine ID as the entry token, so it
/// writes nothing to `/etc`, which is read-only (it would keep the token in `/etc/kernel/` otherwise);
/// and the new ESP as `$BOOT` too, since the live box's `/boot` is the stick's automount, which fails.
pub fn bootctl() -> Vec<String> {
    [
        "install",
        "--esp-path",
        ESP_MOUNT,
        "--boot-path",
        ESP_MOUNT,
        "--make-entry-directory=no",
        "--entry-token=machine-id",
        "--no-pager",
    ]
    .map(String::from)
    .to_vec()
}

/// Where `carry`, a directory on the live `/var` as the core named it (resolved through any link,
/// such as a dynamic user's `/var/lib/<name>`), goes in the staging tree: the same place under it.
/// `None` for a directory that isn't on `/var`.
pub fn staged(carry: &Path) -> Option<PathBuf> {
    let on_var = carry.strip_prefix("/var").ok()?;
    if on_var.as_os_str().is_empty() || on_var.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return None;
    }
    Some(Path::new(STAGING).join(on_var))
}

/// The unit's status text for a phase, as the program says it.
pub fn status(phase: InstallPhase) -> &'static str {
    match phase {
        InstallPhase::Erasing => "erasing",
        InstallPhase::Copying => "copying",
        InstallPhase::Finishing => "finishing",
        InstallPhase::RemoveMedia => "remove_media",
    }
}

/// The status text of a failed install: `failed: ` and why.
pub fn failed(why: &str) -> String {
    format!("failed: {why}")
}

/// What the HAL sees of the unit: a phase, a failure, or nothing yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seen {
    /// Not started yet, or no phase said yet.
    Nothing,
    Phase(InstallPhase),
    Failed(String),
}

/// What the unit's `ActiveState` and `StatusText` say, once it was seen running (`started`): a unit
/// that failed or stopped before it said "remove the stick" failed, with its last words.
pub fn seen(active_state: &str, status_text: &str, started: bool) -> Seen {
    if let Some(why) = status_text.strip_prefix("failed: ") {
        return Seen::Failed(why.to_owned());
    }
    let phase = [InstallPhase::Erasing, InstallPhase::Copying, InstallPhase::Finishing, InstallPhase::RemoveMedia]
        .into_iter()
        .find(|p| status(*p) == status_text);
    match active_state {
        "failed" => Seen::Failed(format!(
            "the install stopped, at {:?}",
            if status_text.is_empty() { "its start" } else { status_text }
        )),
        "inactive" if started && phase != Some(InstallPhase::RemoveMedia) => {
            Seen::Failed("the install stopped before the disk was ready".into())
        }
        _ => phase.map_or(Seen::Nothing, Seen::Phase),
    }
}

/// Waits until `present` says the stick is gone, calling `pause` between looks. It only looks: it
/// may load nothing, since the stick holds `/usr`.
pub fn wait_until_gone(mut present: impl FnMut() -> bool, mut pause: impl FnMut()) {
    while present() {
        pause();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repart_erases_the_disk_whole_and_lays_it_out_from_the_images_definitions() {
        assert_eq!(
            repart("/dev/nvme0n1"),
            [
                "--definitions",
                "/usr/lib/repart.sysinstall.d",
                "--empty=force",
                "--seed=random",
                "--dry-run=no",
                "--no-pager",
                "/dev/nvme0n1"
            ]
        );
        assert_eq!(
            bootctl(),
            [
                "install",
                "--esp-path",
                "/run/wrenway-install/esp",
                "--boot-path",
                "/run/wrenway-install/esp",
                "--make-entry-directory=no",
                "--entry-token=machine-id",
                "--no-pager"
            ]
        );
    }

    #[test]
    fn the_carried_snapshot_goes_to_the_same_place_on_the_new_var() {
        assert_eq!(
            staged(Path::new("/var/lib/private/wrenway/snapshot")),
            Some(PathBuf::from("/run/wrenway-install/var/lib/private/wrenway/snapshot"))
        );
        assert_eq!(staged(Path::new("/etc/passwd")), None, "only from /var");
        assert_eq!(staged(Path::new("/var")), None);
        assert_eq!(staged(Path::new("/var/../etc")), None);
    }

    #[test]
    fn the_hal_reads_each_phase_from_the_units_status() {
        assert_eq!(seen("activating", "", false), Seen::Nothing);
        assert_eq!(seen("active", "erasing", true), Seen::Phase(InstallPhase::Erasing));
        assert_eq!(seen("active", "copying", true), Seen::Phase(InstallPhase::Copying));
        assert_eq!(seen("active", "remove_media", true), Seen::Phase(InstallPhase::RemoveMedia));
        for phase in [InstallPhase::Erasing, InstallPhase::Copying, InstallPhase::Finishing, InstallPhase::RemoveMedia]
        {
            assert_eq!(seen("active", status(phase), true), Seen::Phase(phase));
        }
    }

    #[test]
    fn a_unit_that_says_it_failed_or_stops_before_the_disk_is_ready_failed() {
        assert_eq!(
            seen("failed", &failed("systemd-repart failed: no space"), true),
            Seen::Failed("systemd-repart failed: no space".into())
        );
        assert!(matches!(seen("failed", "copying", true), Seen::Failed(why) if why.contains("copying")));
        assert!(matches!(seen("inactive", "finishing", true), Seen::Failed(_)));
        assert_eq!(seen("inactive", "", false), Seen::Nothing, "not started yet");
        assert_eq!(
            seen("deactivating", "remove_media", true),
            Seen::Phase(InstallPhase::RemoveMedia),
            "the box goes down"
        );
    }

    #[test]
    fn it_waits_for_the_stick_to_go() {
        let mut looks = 0;
        let mut pauses = 0;
        wait_until_gone(
            || {
                looks += 1;
                looks < 4
            },
            || pauses += 1,
        );
        assert_eq!((looks, pauses), (4, 3));
    }
}
