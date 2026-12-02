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
        os::unix::fs::{MetadataExt, PermissionsExt},
        path::{Path, PathBuf},
        process::ExitCode,
        time::Duration,
    };

    use wrenway_debian_hal::{
        install::{self, Request},
        live, tools,
    };
    use wrenway_hal::InstallPhase;

    pub fn main() -> ExitCode {
        tracing_subscriber::fmt().without_time().with_writer(std::io::stderr).with_ansi(false).init();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a Tokio runtime");
        let stick = match runtime.block_on(prepare()) {
            Ok(stick) => stick,
            Err(why) => {
                tracing::error!("the install failed: {why}");
                notify(&install::failed(&why));
                return ExitCode::FAILURE;
            }
        };
        drop(runtime);
        finish(&stick)
    }

    /// Says `status` as the unit's status text, which the HAL follows.
    fn notify(status: &str) {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Status(status)]);
    }

    fn phase(phase: InstallPhase) {
        tracing::info!("{}", install::status(phase));
        notify(install::status(phase));
    }

    /// Tells the box's screen, through Plymouth: `installing` or `remove-stick`.
    async fn screen(what: &str) {
        let _ = tools::run("plymouth", &["display-message", &format!("--text=wrenway-install:{what}")]).await;
    }

    /// Everything up to the disk being ready: it gives the stick's disks, to wait for.
    async fn prepare() -> Result<Vec<String>, String> {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Ready]);
        phase(InstallPhase::Erasing);
        screen("installing").await;
        let request = std::fs::read_to_string(install::REQUEST).map_err(|e| format!("{}: {e}", install::REQUEST))?;
        let request: Request = serde_json::from_str(&request).map_err(|e| format!("{}: {e}", install::REQUEST))?;
        if !live::of(Path::new(live::VAR)) {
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
        stage(&request.carry)?;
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
        let _ = std::fs::remove_dir_all(install::WORK);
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

    /// Makes the directory `to` with `from`'s owner and mode.
    fn make_like(from: &Path, to: &Path) -> Result<(), String> {
        let meta = std::fs::metadata(from).map_err(|e| format!("{}: {e}", from.display()))?;
        match std::fs::create_dir(to) {
            Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(format!("{}: {e}", to.display())),
            _ => {}
        }
        std::os::unix::fs::chown(to, Some(meta.uid()), Some(meta.gid()))
            .map_err(|e| format!("{}: {e}", to.display()))?;
        std::fs::set_permissions(to, std::fs::Permissions::from_mode(meta.mode() & 0o7777))
            .map_err(|e| format!("{}: {e}", to.display()))
    }

    /// Copies the directory `from` to `to`, files and directories, with their owners and modes.
    fn copy_tree(from: &Path, to: &Path) -> Result<(), String> {
        make_like(from, to)?;
        for entry in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let (source, target) = (entry.path(), to.join(entry.file_name()));
            let meta = entry.metadata().map_err(|e| format!("{}: {e}", source.display()))?;
            if meta.is_dir() {
                copy_tree(&source, &target)?;
            } else if meta.is_file() {
                std::fs::copy(&source, &target).map_err(|e| format!("{}: {e}", source.display()))?;
                std::os::unix::fs::chown(&target, Some(meta.uid()), Some(meta.gid()))
                    .map_err(|e| format!("{}: {e}", target.display()))?;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(meta.mode() & 0o7777))
                    .map_err(|e| format!("{}: {e}", target.display()))?;
            }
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

    /// The disk is ready: says so, locks the program in memory, waits for the stick to go and restarts
    /// the box at once. Nothing is loaded from /usr from here on, since the stick holds it.
    fn finish(stick: &[String]) -> ExitCode {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a Tokio runtime");
        runtime.block_on(screen("remove-stick"));
        drop(runtime);
        phase(InstallPhase::RemoveMedia);
        // SAFETY: mlockall only changes how the kernel keeps this process's pages: every page mapped
        // now and later stays in memory.
        if unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) } != 0 {
            tracing::warn!("can't lock the install in memory: {}", std::io::Error::last_os_error());
        }
        let present: Vec<PathBuf> = stick.iter().map(|id| Path::new("/sys/block").join(id)).collect();
        install::wait_until_gone(
            || present.iter().any(|path| path.exists()),
            || std::thread::sleep(Duration::from_millis(100)),
        );
        rustix::fs::sync();
        // SAFETY: reboot(2) restarts the box at once; the disks are synced, and /var was in memory.
        unsafe { libc::reboot(libc::RB_AUTOBOOT) };
        ExitCode::FAILURE
    }
}
