//! `wrenway-install`: installs the system onto the box's disk from the install stick it runs from,
//! carrying the core's snapshot onto the new `/var`. It runs in the image's `wrenway-install.service`,
//! which the HAL starts with a request (`/run/wrenway-hal/install.json`); what it does, step by step,
//! is in `wrenway_debian_hal::install`. It says each phase as the unit's status, and ends by
//! restarting the box itself once the stick is pulled. Linux only.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("wrenway-install runs on Linux only");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        path::{Path, PathBuf},
        process::ExitCode,
        time::Duration,
    };

    use wrenway_debian_hal::{
        install::{self, Request, Status},
        live,
        staging::{copy_tree, make_like},
        tools,
    };
    use wrenway_hal::InstallPhase;

    pub fn main() -> ExitCode {
        tracing_subscriber::fmt().without_time().with_writer(std::io::stderr).with_ansi(false).init();
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(e) => return failed(format!("can't start the install's runtime: {e}")),
        };
        let stick = match runtime.block_on(prepare()) {
            Ok(stick) => stick,
            Err(why) => return failed(why),
        };
        runtime.block_on(screen("remove-stick"));
        drop(runtime);
        finish(&stick)
    }

    /// Says the install failed, and why, as the unit's status, which the HAL streams as the install's
    /// error; the unit fails with it.
    fn failed(why: String) -> ExitCode {
        tracing::error!("the install failed: {why}");
        notify(&Status::Failed(why));
        ExitCode::FAILURE
    }

    /// Says `status` as the unit's status text, which the HAL follows.
    fn notify(status: &Status) {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Status(&status.text())]);
    }

    fn phase(phase: InstallPhase) {
        let status = Status::Phase(phase);
        tracing::info!("{}", status.text());
        notify(&status);
    }

    /// Tells the box's screen, through Plymouth: `installing` or `remove-stick`.
    async fn screen(what: &str) {
        let _ = tools::run("plymouth", &["display-message", &format!("--text=wrenway-install:{what}")]).await;
    }

    /// Everything up to the disk being ready: it gives the stick's disks, to wait for.
    async fn prepare() -> Result<Vec<String>, String> {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Ready]);
        screen("installing").await;
        let request = std::fs::read_to_string(install::REQUEST).map_err(|e| format!("{}: {e}", install::REQUEST))?;
        let request: Request = serde_json::from_str(&request).map_err(|e| format!("{}: {e}", install::REQUEST))?;
        if !live::of(Path::new(live::VAR), Path::new("/")).live {
            return Err("the box doesn't run live from the install stick".into());
        }
        let disks = tools::disks().await?;
        let disk = disks
            .iter()
            .find(|d| d.id == request.disk && d.can_take_an_install())
            .ok_or_else(|| format!("no disk {:?} can take an install", request.disk))?;
        let stick: Vec<String> = disks.iter().filter(|d| d.boot).map(|d| d.id.clone()).collect();
        if stick.is_empty() {
            return Err("the disk the box runs from can't be found".into());
        }
        let Some(carry) = request.carry else {
            if !disk.upgradeable || stick.len() != 1 {
                return Err("Cannot identify the installation and its upgrade stick.".into());
            }
            phase(InstallPhase::Copying);
            let source = disks.iter().find(|d| d.boot).expect("one boot disk");
            tools::run("/usr/libexec/wrenway/wrenway-upgrade", &[&source.device_path, &disk.device_path]).await?;
            phase(InstallPhase::Finishing);
            rustix::fs::sync();
            return Ok(stick);
        };
        phase(InstallPhase::Erasing);
        stage(&carry)?;
        // Looking into the stick's ESP mounts it, read-only: /boot is an automount.
        let loader = Path::new(install::STICK_ESP).join("loader");
        if !loader.is_dir() {
            return Err(format!("{} isn't there: the stick's ESP isn't mounted", loader.display()));
        }

        phase(InstallPhase::Copying);
        let copied = tools::run("systemd-repart", &install::repart(&disk.device_path)).await;
        if let Err(e) = tools::run("umount", &[install::STICK_ESP]).await {
            tracing::warn!("{e}");
        }
        copied?;

        phase(InstallPhase::Finishing);
        register(&disk.id).await;
        rustix::fs::sync();
        Ok(stick)
    }

    /// Copies the carried snapshot into the staging tree for the new `/var`, with the owners and
    /// modes of each directory on the way to it, as the core's dynamic user has them.
    fn stage(carry: &str) -> Result<(), String> {
        // The unit makes its working directory afresh (RuntimeDirectory=); a staging tree left in it
        // goes all the same.
        let _ = std::fs::remove_dir_all(install::STAGING);
        std::fs::create_dir_all(install::STAGING).map_err(|e| format!("{}: {e}", install::STAGING))?;
        let carry = std::fs::canonicalize(carry).map_err(|e| format!("{carry}: {e}"))?;
        let staged = install::staged(&carry).ok_or_else(|| format!("{} isn't on /var", carry.display()))?;
        // Each directory between /var and the snapshot, as it is on the live /var.
        let mut from = PathBuf::from("/var");
        let mut to = PathBuf::from(install::STAGING);
        for part in carry.strip_prefix("/var").map_err(|e| e.to_string())?.components() {
            from.push(part);
            to.push(part);
            if from == carry {
                break;
            }
            make_like(&from, &to)?;
        }
        copy_tree(&carry, &staged)?;
        // A dynamic user's state directory is reached through /var/lib/<name>, a link systemd makes
        // again at the core's start; it is made here too, as on the live /var.
        if let Ok(link) = std::fs::read_link("/var/lib/wrenway") {
            let _ = std::os::unix::fs::symlink(link, Path::new(install::STAGING).join("lib/wrenway"));
        }
        Ok(())
    }

    /// Registers the new disk in the firmware's boot menu: its ESP mounted, `bootctl install`. A
    /// firmware that refuses is only logged: the fallback path boots the disk anyway.
    async fn register(disk: &str) {
        let esp = match esp_of(disk).await {
            Ok(esp) => esp,
            Err(e) => return tracing::warn!("the new disk isn't in the boot menu: {e}"),
        };
        if let Err(e) = std::fs::create_dir_all(install::ESP_MOUNT) {
            return tracing::warn!("the new disk isn't in the boot menu: {}: {e}", install::ESP_MOUNT);
        }
        if let Err(e) = tools::run("mount", &["-o", "umask=0077", "-t", "vfat", &esp, install::ESP_MOUNT]).await {
            return tracing::warn!("the new disk isn't in the boot menu: {e}");
        }
        match bootctl().await {
            Ok(_) => tracing::info!("the new disk is in the firmware's boot menu"),
            Err(e) => tracing::warn!("the new disk isn't in the boot menu, the fallback path boots it: {e}"),
        }
        if let Err(e) = tools::run("umount", &[install::ESP_MOUNT]).await {
            tracing::warn!("{e}");
        }
    }

    /// `bootctl` with [`install::bootctl`]'s arguments, told that the new ESP may serve as `$BOOT` too
    /// ([`install::BOOTCTL_ENV`]).
    async fn bootctl() -> Result<String, String> {
        let out = tokio::process::Command::new("bootctl")
            .args(install::bootctl())
            .env(install::BOOTCTL_ENV, "1")
            .output()
            .await
            .map_err(|e| format!("can't run bootctl: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!("bootctl failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim()))
        }
    }

    /// The EFI system partition on `disk`: the stick's, or the one the install made.
    async fn esp_of(disk: &str) -> Result<String, String> {
        // udev may take a moment to see the new partitions.
        let _ = tools::run("udevadm", &["settle", "--timeout=10"]).await;
        let text = tools::run("lsblk", &wrenway_debian_hal::disks::LSBLK).await?;
        let listing: wrenway_debian_hal::disks::Listing = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        listing
            .blockdevices
            .iter()
            .find(|d| d.name == disk)
            .and_then(|d| d.esp())
            .ok_or_else(|| format!("no EFI system partition on {disk}"))
    }

    /// The disk is ready, and the screen says to remove the stick: says so as the status too, locks
    /// the program in memory, waits for the stick to go and restarts the box at once. Nothing is
    /// loaded from /usr from here on, since the stick holds it.
    fn finish(stick: &[String]) -> ExitCode {
        phase(InstallPhase::RemoveMedia);
        // Every page mapped now and later stays in memory.
        if let Err(e) = rustix::mm::mlockall(rustix::mm::MlockAllFlags::CURRENT | rustix::mm::MlockAllFlags::FUTURE) {
            tracing::warn!("can't lock the install in memory: {e}");
        }
        let present: Vec<PathBuf> = stick.iter().map(|id| Path::new("/sys/block").join(id)).collect();
        install::wait_until_gone(
            || present.iter().any(|path| path.exists()),
            || std::thread::sleep(Duration::from_millis(100)),
        );
        rustix::fs::sync();
        // The disks are synced, and /var was in memory.
        let restarted = rustix::system::reboot(rustix::system::RebootCommand::Restart);
        if let Err(e) = restarted {
            tracing::error!("can't restart the box: {e}");
        }
        ExitCode::FAILURE
    }
}
