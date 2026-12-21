//! `wrenway-upgrade`: the box's privileged half of upgrades (docs/design/upgrades.md), in four
//! commands, each run by a unit of its own, root and bounded to what it needs:
//!
//! - `boot` (`wrenway-upgrade-boot.service`, at each boot before the core): brings the upgrade
//!   record up to date with how the box booted, and leaves the slots for the HAL ([`firmware::SLOTS`]).
//! - `scan` (`wrenway-upgrade-scan.service`, at boot and whenever a USB disk comes or goes): lists
//!   the upgrade files at the top of each FAT file system on a USB disk, read with mtools, so the
//!   kernel never mounts a stick; checks each file's signature and whether the box takes it, and
//!   leaves them for the HAL ([`firmware::FILES`]).
//! - `run` (`wrenway-upgrade.service`, which the HAL starts with its request,
//!   [`firmware::REQUEST`]): writes a file into the other slot and restarts the box into it on
//!   trial, or goes back to the previous version. It says how far it got as its status
//!   ([`firmware::writing_status`]), which the HAL follows.
//! - `commit` (the last step of `wrenway-trial.service`): keeps the slot on trial: on x86
//!   systemd-boot's blessing, on a card `autoboot.txt` rewritten in place.
//!
//! What it decides is in `wrenway_debian_hal::firmware` and `::upgrade`, pure and tested. Linux only.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("wrenway-upgrade runs on Linux only");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        fs::{File, OpenOptions},
        io::{Read, Seek, SeekFrom, Write},
        os::unix::fs::OpenOptionsExt,
        path::Path,
        process::{Command, ExitCode, Stdio},
        sync::atomic::{AtomicBool, Ordering},
    };

    use serde::Deserialize;
    use wrenway_debian_hal::{
        firmware::{
            self, Booted, Destination, Files, Found, Layout, Record, Request, Slot, SlotPartitions, Slots,
            boot_partition,
        },
        upgrade::{self, Partition},
    };
    use wrenway_hal::UpgradeFile;
    use wrenway_upgrade_file::{self as file, Manifest, Running, Sha256, Target};

    const MIB: usize = 1024 * 1024;
    /// What is written goes to the disk this often, before it counts as written: so the percent
    /// follows the disk, not the page cache.
    const SYNC_EVERY: usize = 8 * MIB;
    /// The boot entries' directory, on the EFI system partition the box mounts at /boot (x86).
    const ENTRIES: &str = "/boot/EFI/Linux";
    /// A new entry while it is written: without `.efi`, systemd-boot doesn't list it.
    const PENDING: &str = "wrenway.pending";
    /// systemd-boot's variable on a boot with a counter: a trial.
    const BOOT_COUNT: &str = "/sys/firmware/efi/efivars/LoaderBootCountPath-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
    const EFIVARS: &str = "/sys/firmware/efi/efivars";
    /// systemd-boot's variables' vendor GUID.
    const LOADER_GUID: &str = "4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
    /// Non-volatile, and seen by the boot loader and the running system.
    const EFI_VARIABLE_NV_BS_RT: u32 = 0x7;
    /// The Pi firmware's word on how it booted.
    const TRYBOOT: &str = "/proc/device-tree/chosen/bootloader/tryboot";
    const PARTITION: &str = "/proc/device-tree/chosen/bootloader/partition";
    /// Left by the commit: the version on trial was kept during this boot. The boot loader's word
    /// (the variable, the device tree) stays that it is a trial until the box restarts.
    const KEPT: &str = "/run/wrenway-upgrade/kept";

    /// Set by SIGUSR1, the HAL's Cancel: the writing stops at its next mebibyte, leaving the slot
    /// unbootable as any failure does. Once the slot is written, it is too late.
    static CANCELLED: AtomicBool = AtomicBool::new(false);

    extern "C" fn cancel(_: libc::c_int) {
        CANCELLED.store(true, Ordering::SeqCst);
    }

    /// Whether to go on writing: not once cancelled.
    fn go_on() -> Result<(), String> {
        match CANCELLED.load(Ordering::SeqCst) {
            true => Err(firmware::CANCELLED.into()),
            false => Ok(()),
        }
    }

    pub fn main() -> ExitCode {
        tracing_subscriber::fmt().without_time().with_writer(std::io::stderr).with_ansi(false).init();
        let command = std::env::args().nth(1).unwrap_or_default();
        let done = match command.as_str() {
            "boot" => boot(),
            "scan" => scan(),
            "run" => {
                // Before the first percent, which is when the HAL may ask.
                // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
                unsafe { libc::signal(libc::SIGUSR1, cancel as *const () as libc::sighandler_t) };
                let _ = sd_notify::notify(&[sd_notify::NotifyState::Ready]);
                run().map_err(|why| {
                    let _ = sd_notify::notify(&[sd_notify::NotifyState::Status(&format!("failed: {why}"))]);
                    why
                })
            }
            "commit" => commit(),
            _ => Err("usage: wrenway-upgrade boot|scan|run|commit".into()),
        };
        match done {
            Ok(()) => ExitCode::SUCCESS,
            Err(why) => {
                tracing::error!("{command}: {why}");
                ExitCode::FAILURE
            }
        }
    }

    /// The disk the box runs from, as far as upgrades go.
    struct Disk {
        /// Its kernel name: `sda`, `mmcblk0`.
        name: String,
        layout: Layout,
        parts: Vec<Partition>,
        booted: Booted,
        /// The verity root hash of the running slot.
        usrhash: String,
    }

    impl Disk {
        fn slot(&self, slot: Slot) -> SlotPartitions {
            firmware::slot_partitions(self.layout, &self.parts, slot)
        }

        fn device(&self) -> String {
            format!("/dev/{}", self.name)
        }

        fn partition(&self, number: u32) -> String {
            format!("/dev/{}", firmware::partition_device(&self.name, number))
        }

        /// The version a slot holds, by its `/usr` partition's label.
        fn version(&self, slot: Slot) -> Option<String> {
            firmware::version_of_label(&self.slot(slot).usr.name)
        }

        fn running(&self) -> String {
            self.version(self.booted.slot).unwrap_or_default()
        }
    }

    fn cmdline() -> Result<String, String> {
        std::fs::read_to_string("/proc/cmdline").map_err(|e| format!("/proc/cmdline: {e}"))
    }

    /// The disk the box runs from, found by the partition UUID the kernel's `usrhash=` names, and
    /// how the box booted from it.
    fn disk() -> Result<Disk, String> {
        let usrhash = firmware::usrhash_of(&cmdline()?).ok_or("the box wasn't started with a verity root hash")?;
        let partuuid = firmware::usr_partuuid(&usrhash).ok_or("the verity root hash is malformed")?;
        let listing = output(Command::new("lsblk").args(["-nro", "NAME,PKNAME,PARTUUID"]))?;
        let name = listing
            .lines()
            .map(|l| l.split_whitespace().collect::<Vec<_>>())
            .find(|f| f.len() == 3 && f[2].eq_ignore_ascii_case(&partuuid))
            .map(|f| f[1].to_owned())
            .ok_or("the disk the box runs from can't be found")?;
        let (layout, parts) = firmware::layout(&partitions(&format!("/dev/{name}"))?)?;
        let number = parts.iter().find(|p| p.guid == partuuid).map(|p| p.number).ok_or("no partition holds /usr")?;
        let slot = firmware::slot_of_usr(layout, number).ok_or("/usr isn't in a slot")?;
        let tried = match layout {
            Layout::Installed => Path::new(BOOT_COUNT).exists(),
            Layout::Card => std::fs::read(TRYBOOT).ok().and_then(|b| firmware::device_tree_number(&b)) == Some(1),
        };
        let trial = tried && !Path::new(KEPT).exists();
        Ok(Disk { name, layout, parts, booted: Booted { slot, trial }, usrhash })
    }

    /// What `partx` lists of a disk's partitions, as the disk holds them (not the kernel's view).
    fn partitions(device: &str) -> Result<String, String> {
        output(Command::new("partx").args(["-gr", "-o", "NR,START,SECTORS,UUID,TYPE,NAME", device]))
    }

    /// Whether `/var` is the box's own, not a RAM drive (a live box, or a card that couldn't take
    /// its layout).
    fn var_kept() -> bool {
        // f_type is of another integer type on each architecture.
        #[allow(clippy::unnecessary_cast)]
        rustix::fs::statfs("/var").is_ok_and(|s| s.f_type as i64 != libc::TMPFS_MAGIC as i64)
    }

    fn read_record() -> Record {
        std::fs::read(firmware::RECORD).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save_record(record: &Record) -> Result<(), String> {
        write_atomically(Path::new(firmware::RECORD), &serde_json::to_vec_pretty(record).expect("serialises"))
    }

    /// Writes a file whole or not at all: a sibling written and synced, then renamed over it.
    fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), String> {
        let dir = path.parent().expect("a file in a directory");
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let tmp = path.with_extension("new");
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut f = File::create(&tmp).map_err(failed)?;
        f.write_all(bytes).map_err(failed)?;
        f.sync_all().map_err(failed)?;
        std::fs::rename(&tmp, path).map_err(failed)?;
        File::open(dir).and_then(|d| d.sync_all()).map_err(failed)
    }

    /// Leaves the slots for the HAL.
    fn leave_slots(disk: Option<&Disk>, record: &Record) -> Result<(), String> {
        let slots = match disk {
            Some(disk) => Slots {
                upgradeable: true,
                version: disk.running(),
                trial: disk.booted.trial,
                other: record.other(disk.booted, disk.version(disk.booted.slot.other()).as_deref()),
                withheld: record.withheld.clone(),
            },
            None => Slots::default(),
        };
        write_atomically(Path::new(firmware::SLOTS), &serde_json::to_vec(&slots).expect("serialises"))
    }

    /// At each boot: the record brought up to date with how the box booted, and the slots left for
    /// the HAL. A box that can't take upgrades (live, or a card of an older layout) says so.
    fn boot() -> Result<(), String> {
        let disk = match disk() {
            Ok(disk) if var_kept() => disk,
            Ok(_) => return leave_slots(None, &Record::default()),
            Err(why) => {
                tracing::info!("the box takes no upgrades: {why}");
                return leave_slots(None, &Record::default());
            }
        };
        let record = read_record();
        let reconciled = record.clone().reconciled(disk.booted);
        if reconciled != record {
            tracing::info!("the upgrade record, at this boot: {reconciled:?}");
            save_record(&reconciled)?;
        }
        leave_slots(Some(&disk), &reconciled)
    }

    /// The keys the box takes files from: its image's signers file, and a development image's
    /// development key.
    fn trust() -> file::Trust {
        let signers = match std::fs::read(firmware::SIGNERS) {
            Ok(bytes) => {
                file::Signers::parse(&bytes).inspect_err(|e| tracing::error!("{}: {e}", firmware::SIGNERS)).ok()
            }
            Err(_) => None,
        };
        let keys = match std::fs::read_dir(firmware::KEYS) {
            Ok(dir) => dir
                .filter_map(Result::ok)
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty())
                .collect(),
            Err(_) => vec![],
        };
        file::Trust { signers, keys }
    }

    /// What the box is, for what files it takes. A box whose disk isn't of a layout this version
    /// knows (a card of an older layout) is of layout 0, which no file needs.
    fn running(disk: Option<&Disk>) -> Result<Running, String> {
        let cmdline = cmdline()?;
        let version = match disk {
            Some(disk) => disk.running(),
            None => std::fs::read_to_string("/usr/lib/os-release")
                .ok()
                .and_then(|t| firmware::version_of_os_release(&t))
                .unwrap_or_default(),
        };
        Ok(Running {
            platform: firmware::platform().into(),
            profile: firmware::profile(&cmdline).into(),
            version,
            usrhash: firmware::usrhash_of(&cmdline).unwrap_or_default(),
            layout: u32::from(disk.is_some()),
        })
    }

    /// `lsblk`'s tree, as read here.
    #[derive(Deserialize)]
    struct Listing {
        blockdevices: Vec<Block>,
    }

    #[derive(Deserialize)]
    struct Block {
        name: String,
        #[serde(default)]
        tran: Option<String>,
        #[serde(default)]
        fstype: Option<String>,
        #[serde(default)]
        children: Vec<Block>,
    }

    /// The FAT file systems on USB disks, by kernel name: a whole disk's, or its partitions'. Not
    /// the disk the box runs from.
    fn sticks(running_from: Option<&str>) -> Result<Vec<String>, String> {
        let text = output(Command::new("lsblk").args(["--json", "--tree", "-o", "NAME,TRAN,FSTYPE"]))?;
        let listing: Listing = serde_json::from_str(&text).map_err(|e| format!("lsblk's listing: {e}"))?;
        let mut found = Vec::new();
        for disk in listing.blockdevices {
            if disk.tran.as_deref() != Some("usb") || Some(disk.name.as_str()) == running_from {
                continue;
            }
            for block in std::iter::once(&disk).chain(&disk.children) {
                if block.fstype.as_deref() == Some("vfat") {
                    found.push(block.name.clone());
                }
            }
        }
        Ok(found)
    }

    /// mtools on a stick's FAT file system, untrusted: read in this sandboxed process, never by the
    /// kernel.
    fn mtools(program: &str, device: &str) -> Command {
        let mut command = Command::new(program);
        command.env("MTOOLS_SKIP_CHECK", "1").args(["-i", &format!("/dev/{device}")]);
        command
    }

    /// The upgrade files at the top of `device`'s file system.
    fn files_on(device: &str) -> Vec<String> {
        let Ok(listed) = output(mtools("mdir", device).args(["-b", "::/"])) else { return vec![] };
        listed
            .lines()
            .filter_map(|l| l.trim().strip_prefix("::/"))
            .filter(|n| !n.contains('/'))
            .filter(|n| n.to_ascii_lowercase().ends_with(&format!(".{}", file::EXTENSION)))
            .map(str::to_owned)
            .collect()
    }

    /// A file on a stick, read as a stream through mtools.
    struct Stream {
        child: std::process::Child,
    }

    impl Stream {
        fn open(device: &str, name: &str) -> Result<Stream, String> {
            let child = mtools("mcopy", device)
                .args(["-n", &format!("::/{name}"), "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("can't run mcopy: {e}"))?;
            Ok(Stream { child })
        }
    }

    impl Read for Stream {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.child.stdout.as_mut().expect("piped").read(buf)
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Lists the upgrade files on the box's USB sticks, each with whether the box takes it.
    fn scan() -> Result<(), String> {
        let disk = disk().ok();
        let files = if var_kept() { found(disk.as_ref())? } else { vec![] };
        write_atomically(Path::new(firmware::FILES), &serde_json::to_vec(&Files { files }).expect("serialises"))
    }

    fn found(disk: Option<&Disk>) -> Result<Vec<Found>, String> {
        let running = running(disk)?;
        let trust = trust();
        let mut found = Vec::new();
        for device in sticks(disk.map(|d| d.name.as_str()))? {
            for name in files_on(&device) {
                let opened = Stream::open(&device, &name)
                    .map_err(|_| file::Refusal::Unreadable)
                    .and_then(|s| file::open(s, &trust).map(|opened| opened.manifest));
                // A signed file the box can't take still says which version it holds.
                let (version, refused) = match opened {
                    Ok(manifest) => match file::check(&manifest, &running) {
                        Ok(()) => (manifest.version, None),
                        Err(refusal) => (manifest.version, Some(firmware::file_refusal(&refusal))),
                    },
                    Err(refusal) => (String::new(), Some(firmware::file_refusal(&refusal))),
                };
                tracing::info!("{device}: {name}: {}", refused.map_or("taken", |_| "refused"));
                found.push(Found {
                    device: device.clone(),
                    file: UpgradeFile { id: firmware::file_id(&device, &name), name, version, refused },
                });
            }
        }
        Ok(found)
    }

    /// The HAL's request: an upgrade written and tried, or going back.
    fn run() -> Result<(), String> {
        let text = std::fs::read_to_string(firmware::REQUEST).map_err(|e| format!("{}: {e}", firmware::REQUEST))?;
        let request: Request = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", firmware::REQUEST))?;
        if !var_kept() {
            return Err("the box runs without its own /var".into());
        }
        let disk = disk()?;
        match request {
            Request::Upgrade { file } => upgrade(&disk, &file),
            Request::Back => back(&disk),
        }
    }

    fn status(percent: u32) {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Status(&firmware::writing_status(percent))]);
    }

    /// Writes the file `id` names into the other slot and restarts the box into it, on trial.
    fn upgrade(disk: &Disk, id: &str) -> Result<(), String> {
        status(0);
        if disk.booted.trial {
            return Err("a version is on trial: it must be kept or fall back first".into());
        }
        let (device, name) = firmware::parse_file_id(id).ok_or("no such upgrade file")?;
        if !sticks(Some(&disk.name))?.iter().any(|d| d == device) || !files_on(device).iter().any(|n| n == name) {
            return Err("the upgrade file isn't there any more".into());
        }
        let opened = file::open(Stream::open(device, name)?, &trust()).map_err(|r| r.text().to_owned())?;
        let manifest = opened.manifest;
        file::check(&manifest, &running(Some(disk))?).map_err(|r| r.text().to_owned())?;
        let target = disk.booted.slot.other();
        let slot = disk.slot(target);
        let plan = firmware::plan(&manifest, disk.layout, &disk.parts, &slot)?;
        // On x86, the boot entries decide the new one's generation, and must agree with the slots.
        let entries = match disk.layout {
            Layout::Installed => Some(entries(disk)?),
            Layout::Card => None,
        };
        tracing::info!("writing {} into slot {target:?}", manifest.version);

        let mut record = read_record();
        record.writing(target);
        save_record(&record)?;
        leave_slots(Some(disk), &record)?;

        // Unbootable first: no boot entry or boot partition may name a half-written slot.
        match (&entries, &slot.boot) {
            (Some(entries), _) => {
                if let Some(previous) = &entries.previous {
                    remove_entry(previous)?;
                }
            }
            (None, Some(boot)) => zero(&disk.partition(boot.number), boot.size.min(MIB as u64))?,
            (None, None) => unreachable!("a card's slot has a boot partition"),
        }

        // Each byte is written, then read back, in the image's order, the boot part held back: on a
        // card its first block, on x86 its name, until the rest is written and the partitions are
        // named.
        let total: u64 = 2 * manifest.payloads.iter().map(|p| p.size).sum::<u64>();
        let mut progress = Progress { done: 0, total, said: 0 };
        let mut image = opened.image;
        let mut held = None;
        for (payload, destination) in manifest.payloads.iter().zip(&plan) {
            let mut from = image.payload(payload).map_err(|e| format!("reading the upgrade file: {e}"))?;
            match destination {
                Destination::Partition { number, .. } if payload.target == Target::Boot => {
                    let device = disk.partition(*number);
                    let first = write_partition(&device, &mut from, payload, true, &mut progress)?;
                    held = Some(Held::Boot { device, first, payload });
                }
                Destination::Partition { number, .. } => {
                    write_partition(&disk.partition(*number), &mut from, payload, false, &mut progress)?;
                }
                Destination::Entry => {
                    write_entry(&mut from, payload, &manifest, &mut progress)?;
                    held = Some(Held::Entry);
                }
            }
        }
        name_partitions(disk, &manifest, &slot)?;
        match held.ok_or("the upgrade file has no boot part")? {
            Held::Boot { device, first, payload } => finish_boot(&device, &first, payload, &mut progress)?,
            Held::Entry => {
                let entries = entries.as_ref().expect("x86 has entries");
                publish_entry(&manifest, entries.generation)?
            }
        }

        record.written(target, &manifest.version);
        save_record(&record)?;
        leave_slots(Some(disk), &record)?;
        status(100);
        rustix::fs::sync();
        tracing::info!("{} is written into slot {target:?}: restarting into it, on trial", manifest.version);
        try_slot(disk, &manifest.usrhash)
    }

    /// Restarts the box into the other slot, whose usrhash is `hash`, once.
    fn try_slot(disk: &Disk, hash: &str) -> Result<(), String> {
        match disk.layout {
            // Its entry has one try, and systemd-boot starts it next, once: it would sort an older
            // version after the one running, whatever its name.
            Layout::Installed => {
                set_loader_entry("LoaderEntryOneShot", hash)?;
                restart(&[])
            }
            // The firmware tries the selector's [tryboot] partition once.
            Layout::Card => restart(&["--reboot-argument=0 tryboot"]),
        }
    }

    /// Sets systemd-boot's variable `name` (`LoaderEntryOneShot`, `LoaderEntryDefault`) to the entry
    /// of the slot whose usrhash is `hash`, whatever its generation and boot counter: a pattern. The
    /// variable is written whole, in one write, as efivarfs takes it. efivarfs makes a variable
    /// that is there immutable: that is lifted for the write, and put back.
    fn set_loader_entry(name: &str, hash: &str) -> Result<(), String> {
        use rustix::fs::{IFlags, ioctl_getflags, ioctl_setflags};
        let path = format!("{EFIVARS}/{name}-{LOADER_GUID}");
        let failed = |e: &dyn std::fmt::Display| format!("{path}: {e}");
        let mut bytes = EFI_VARIABLE_NV_BS_RT.to_le_bytes().to_vec();
        for unit in format!("*{hash}*").encode_utf16().chain([0]) {
            bytes.extend(unit.to_le_bytes());
        }
        let there = match File::open(&path) {
            Ok(file) => Some(file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(failed(&e)),
        };
        let flags = match &there {
            Some(file) => ioctl_getflags(file).map_err(|e| failed(&e))?,
            None => IFlags::empty(),
        };
        if let Some(file) = &there
            && flags.contains(IFlags::IMMUTABLE)
        {
            ioctl_setflags(file, flags - IFlags::IMMUTABLE).map_err(|e| failed(&e))?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            // efivarfs replaces the variable with what one write gives.
            .truncate(false)
            .open(&path)
            .map_err(|e| failed(&e))?;
        file.write_all(&bytes).map_err(|e| failed(&e))?;
        if flags.contains(IFlags::IMMUTABLE) {
            ioctl_setflags(&file, flags).map_err(|e| failed(&e))?;
        }
        Ok(())
    }

    /// Says it is done, gives the HAL and the core a moment to answer whoever asked, and restarts
    /// the box.
    fn restart(how: &[&str]) -> Result<(), String> {
        let _ = sd_notify::notify(&[sd_notify::NotifyState::Status(firmware::RESTARTING)]);
        std::thread::sleep(std::time::Duration::from_secs(3));
        execute(Command::new("systemctl").args(["reboot", "--no-block"]).args(how))
    }

    struct Progress {
        done: u64,
        total: u64,
        said: u32,
    }

    impl Progress {
        fn add(&mut self, bytes: usize) {
            self.done += bytes as u64;
            // 99 at most until the box is told to restart.
            let percent = ((self.done * 100) / self.total.max(1)).min(99) as u32;
            if percent != self.said {
                self.said = percent;
                status(percent);
            }
        }
    }

    /// Opens a partition of the disk the box runs from to write it: exclusively, so the kernel
    /// refuses while anything has it mounted or open.
    fn open_partition(device: &str) -> Result<File, String> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_EXCL)
            .open(device)
            .map_err(|e| format!("{device} is in use or can't be opened: {e}"))
    }

    /// Zeroes `size` bytes of a partition from its start: a boot partition the firmware then finds
    /// nothing in. Its first mebibyte is enough: the boot sector, its FAT32 backup and the start of
    /// the FAT.
    fn zero(device: &str, size: u64) -> Result<(), String> {
        let mut to = open_partition(device)?;
        let failed = |e: std::io::Error| format!("{device}: {e}");
        let zeros = vec![0; MIB];
        let mut left = size;
        while left > 0 {
            let n = left.min(MIB as u64) as usize;
            to.write_all(&zeros[..n]).map_err(failed)?;
            left -= n as u64;
        }
        to.sync_all().map_err(failed)
    }

    /// What the writing holds back until the rest of the slot is written and its partitions are
    /// named: a card's boot partition's first block, or the x86 boot entry's name.
    enum Held<'a> {
        Boot { device: String, first: Vec<u8>, payload: &'a file::Payload },
        Entry,
    }

    /// Writes one payload onto a partition, hashing it as it goes, then reads it back. A boot
    /// partition's first block is held back (`hold_first`) and given back, unwritten: the firmware
    /// finds a file system there only once [`finish_boot`] writes it, last, and reads it all back.
    fn write_partition(
        device: &str,
        from: &mut impl Read,
        payload: &file::Payload,
        hold_first: bool,
        progress: &mut Progress,
    ) -> Result<Vec<u8>, String> {
        let mut to = open_partition(device)?;
        let failed = |e: std::io::Error| format!("writing {device}: {e}");
        let mut hash = Sha256::default();
        let mut buffer = vec![0; MIB];
        let mut first = Vec::new();
        let mut unsynced = 0;
        let mut left = payload.size;
        while left > 0 {
            let n = left.min(MIB as u64) as usize;
            from.read_exact(&mut buffer[..n]).map_err(|e| format!("reading the upgrade file: {e}"))?;
            hash.update(&buffer[..n]);
            let mut chunk = &buffer[..n];
            if hold_first && first.is_empty() {
                let head = chunk.len().min(4096);
                first.extend_from_slice(&chunk[..head]);
                chunk = &chunk[head..];
                to.seek(SeekFrom::Start(head as u64)).map_err(failed)?;
            }
            to.write_all(chunk).map_err(failed)?;
            left -= n as u64;
            unsynced += n;
            if unsynced >= SYNC_EVERY || left == 0 {
                to.sync_data().map_err(failed)?;
                progress.add(std::mem::take(&mut unsynced));
            }
            go_on()?;
        }
        if hash.finish() != payload.sha256 {
            return Err(format!("the {} part isn't as the upgrade file's manifest says", payload.target.name()));
        }
        to.sync_all().map_err(failed)?;
        if !hold_first {
            read_back(&mut to, device, payload, progress)?;
        }
        Ok(first)
    }

    /// Writes a boot partition's first block, held back by [`write_partition`], and reads the whole
    /// payload back.
    fn finish_boot(device: &str, first: &[u8], payload: &file::Payload, progress: &mut Progress) -> Result<(), String> {
        let mut to = open_partition(device)?;
        let failed = |e: std::io::Error| format!("writing {device}: {e}");
        to.write_all(first).map_err(failed)?;
        to.sync_all().map_err(failed)?;
        read_back(&mut to, device, payload, progress)
    }

    /// Reads back what was written, past the page cache, and compares its hash.
    fn read_back(from: &mut File, what: &str, payload: &file::Payload, progress: &mut Progress) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("reading back {what}: {e}");
        // Written and synced, the pages are clean: dropped, they are read from the disk again.
        let _ = rustix::fs::fadvise(&*from, 0, None, rustix::fs::Advice::DontNeed);
        from.seek(SeekFrom::Start(0)).map_err(failed)?;
        let mut hash = Sha256::default();
        let mut buffer = vec![0; MIB];
        let mut left = payload.size;
        while left > 0 {
            let n = left.min(MIB as u64) as usize;
            from.read_exact(&mut buffer[..n]).map_err(failed)?;
            hash.update(&buffer[..n]);
            left -= n as u64;
            progress.add(n);
            go_on()?;
        }
        if hash.finish() != payload.sha256 {
            return Err(format!("{what} didn't read back as written"));
        }
        Ok(())
    }

    /// Gives the slot's `/usr` and its hashes the UUIDs and labels the file names, in the disk's
    /// partition table, and checks that nothing else in it changed.
    fn name_partitions(disk: &Disk, manifest: &Manifest, slot: &SlotPartitions) -> Result<(), String> {
        let mut args = Vec::new();
        for (target, part) in [(Target::Usr, &slot.usr), (Target::UsrVerity, &slot.verity)] {
            let payload = manifest.payload(target).expect("planned");
            let (uuid, label) =
                (payload.uuid.as_deref().unwrap_or_default(), payload.label.as_deref().unwrap_or_default());
            args.extend([format!("-u{}:{uuid}", part.number), format!("-c{}:{label}", part.number)]);
        }
        args.push(disk.device());
        // The kernel keeps its view of the partitions in use; the disk's table is what the next
        // boot reads.
        let _ = output(Command::new("sgdisk").args(&args));
        let (_, now) = firmware::layout(&partitions(&disk.device())?)?;
        for (old, new) in disk.parts.iter().zip(&now) {
            let renamed = if old == &slot.usr {
                Some(Target::Usr)
            } else if old == &slot.verity {
                Some(Target::UsrVerity)
            } else {
                None
            };
            match renamed {
                Some(target) => {
                    let payload = manifest.payload(target).expect("planned");
                    let uuid = payload.uuid.as_deref().unwrap_or_default().to_ascii_lowercase();
                    if (old.start, old.size, uuid.as_str(), payload.label.as_deref().unwrap_or_default())
                        != (new.start, new.size, new.guid.as_str(), new.name.as_str())
                    {
                        return Err("the slot's partition table didn't update as written".into());
                    }
                }
                None if old != new => return Err("a partition outside the slot changed".into()),
                None => {}
            }
        }
        Ok(())
    }

    /// The boot entries on x86, as they stand: the new one's generation, and the other slot's
    /// entry, which goes before the slot is written.
    fn entries(disk: &Disk) -> Result<upgrade::Slots, String> {
        let a = disk.slot(Slot::A);
        let b = disk.slot(Slot::B);
        let hashes = [upgrade::root_hash(&a.usr, &a.verity), upgrade::root_hash(&b.usr, &b.verity)];
        let names: Vec<String> = std::fs::read_dir(ENTRIES)
            .map_err(|e| format!("{ENTRIES}: {e}"))?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let slots = upgrade::slots(&names, [&hashes[0], &hashes[1]])?;
        if slots.active != disk.usrhash {
            return Err("the boot entries and the running slot disagree".into());
        }
        Ok(slots)
    }

    fn remove_entry(name: &str) -> Result<(), String> {
        let path = Path::new(ENTRIES).join(name);
        std::fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        sync_dir(Path::new(ENTRIES))
    }

    fn sync_dir(dir: &Path) -> Result<(), String> {
        File::open(dir).and_then(|d| d.sync_all()).map_err(|e| format!("{}: {e}", dir.display()))?;
        // vfat syncs its directories with the file system.
        rustix::fs::syncfs(File::open(dir).map_err(|e| format!("{}: {e}", dir.display()))?)
            .map_err(|e| format!("{}: {e}", dir.display()))
    }

    /// Writes the new kernel image under a name that can't boot, and reads it back: the slot's boot
    /// entry once [`publish_entry`] renames it, last.
    fn write_entry(
        from: &mut impl Read,
        payload: &file::Payload,
        manifest: &Manifest,
        progress: &mut Progress,
    ) -> Result<(), String> {
        let pending = Path::new(ENTRIES).join(PENDING);
        let failed = |e: std::io::Error| format!("{}: {e}", pending.display());
        let mut to = File::create(&pending).map_err(failed)?;
        let mut hash = Sha256::default();
        let mut image = Vec::with_capacity(payload.size as usize);
        let mut buffer = vec![0; MIB];
        let mut unsynced = 0;
        let mut left = payload.size;
        while left > 0 {
            let n = left.min(MIB as u64) as usize;
            from.read_exact(&mut buffer[..n]).map_err(|e| format!("reading the upgrade file: {e}"))?;
            hash.update(&buffer[..n]);
            image.extend_from_slice(&buffer[..n]);
            to.write_all(&buffer[..n]).map_err(failed)?;
            left -= n as u64;
            unsynced += n;
            if unsynced >= SYNC_EVERY || left == 0 {
                to.sync_data().map_err(failed)?;
                progress.add(std::mem::take(&mut unsynced));
            }
            go_on()?;
        }
        if hash.finish() != payload.sha256 {
            return Err("the kernel image isn't as the upgrade file's manifest says".into());
        }
        let line = upgrade::kernel_command_line(&image)?;
        if !line.contains(&format!("usrhash={}", manifest.usrhash)) || !line.iter().any(|o| o == "wrenway.ab=1") {
            return Err("the new kernel image doesn't boot the new slot on trial".into());
        }
        to.sync_all().map_err(failed)?;
        drop(to);
        sync_dir(Path::new(ENTRIES))?;
        let mut back = File::open(&pending).map_err(failed)?;
        read_back(&mut back, &pending.display().to_string(), payload, progress)
    }

    /// Publishes the kernel image [`write_entry`] wrote as the slot's boot entry, with one try.
    fn publish_entry(manifest: &Manifest, generation: u64) -> Result<(), String> {
        let pending = Path::new(ENTRIES).join(PENDING);
        let entry = Path::new(ENTRIES).join(firmware::trial_entry(generation, &manifest.usrhash));
        std::fs::rename(&pending, &entry).map_err(|e| format!("{}: {e}", pending.display()))?;
        sync_dir(Path::new(ENTRIES))?;
        tracing::info!("published {}", entry.display());
        Ok(())
    }

    /// Goes back to the previous version: on trial, a plain restart, which falls back; otherwise a
    /// trial of the other slot, recorded as going back, its own configuration as it was.
    fn back(disk: &Disk) -> Result<(), String> {
        if disk.booted.trial {
            tracing::info!("going back from a trial: restarting");
            return restart(&[]);
        }
        let mut record = read_record();
        let other = disk.booted.slot.other();
        let version = disk.version(other);
        match record.other(disk.booted, version.as_deref()) {
            Some(wrenway_hal::OtherSlot { state: wrenway_hal::OtherState::Previous, .. }) => {}
            _ => return Err("there is no previous version to go back to".into()),
        }
        let version = version.expect("the other slot holds one");
        let hash = {
            let other = disk.slot(other);
            upgrade::root_hash(&other.usr, &other.verity)
        };
        if disk.layout == Layout::Installed {
            // The previous slot's entry again, as the newest, with one try.
            let entries = entries(disk)?;
            let previous = entries.previous.ok_or("the previous version has no boot entry")?;
            let entry = firmware::trial_entry(entries.generation, &hash);
            std::fs::rename(Path::new(ENTRIES).join(&previous), Path::new(ENTRIES).join(&entry))
                .map_err(|e| format!("{ENTRIES}/{previous}: {e}"))?;
            sync_dir(Path::new(ENTRIES))?;
        }
        record.going_back(other, &version, &disk.running());
        save_record(&record)?;
        leave_slots(Some(disk), &record)?;
        rustix::fs::sync();
        tracing::info!("going back to {version} in slot {other:?}, on trial");
        try_slot(disk, &hash)
    }

    /// The trial passed: the slot on trial is the box's from now on.
    fn commit() -> Result<(), String> {
        let disk = disk()?;
        if !disk.booted.trial {
            tracing::info!("not on trial: nothing to keep");
            return Ok(());
        }
        match disk.layout {
            Layout::Installed => {
                execute(Command::new("/usr/lib/systemd/systemd-bless-boot").arg("good"))?;
                // From now on systemd-boot starts this one, an older version than the other too.
                set_loader_entry("LoaderEntryDefault", &disk.usrhash)?
            }
            Layout::Card => select(&disk)?,
        }
        let kept = Path::new(KEPT);
        std::fs::create_dir_all(kept.parent().expect("a directory"))
            .and_then(|()| std::fs::write(kept, ""))
            .map_err(|e| format!("{KEPT}: {e}"))?;
        let mut record = read_record();
        record.kept();
        save_record(&record)?;
        let booted = Booted { trial: false, ..disk.booted };
        leave_slots(Some(&Disk { booted, ..disk }), &record)?;
        tracing::info!("the version on trial is kept");
        Ok(())
    }

    /// The card's selector names the slot on trial as the one to start, the other to try: its one
    /// sector rewritten in place, after checking it holds what the firmware tried, then read back.
    fn select(disk: &Disk) -> Result<(), String> {
        let booted = boot_partition(disk.booted.slot);
        let other = boot_partition(disk.booted.slot.other());
        let from_firmware = std::fs::read(PARTITION).ok().and_then(|b| firmware::device_tree_number(&b));
        if from_firmware != Some(booted) {
            return Err(format!("the firmware says it booted partition {from_firmware:?}, not {booted}"));
        }
        let device = disk.partition(1);
        let mut selector = open_partition(&device)?;
        let failed = |e: std::io::Error| format!("{device}: {e}");
        let mut fs = Vec::new();
        selector.read_to_end(&mut fs).map_err(failed)?;
        let (at, size) = firmware::fat_file(&fs, b"AUTOBOOTTXT").ok_or("the selector holds no autoboot.txt")?;
        let now = &fs[at as usize..at as usize + size as usize];
        let wanted = firmware::selector(booted, other);
        if now == wanted.as_bytes() {
            return Ok(());
        }
        if now != firmware::selector(other, booted).as_bytes() {
            return Err("the selector isn't as this box wrote it".into());
        }
        selector.seek(SeekFrom::Start(at)).map_err(failed)?;
        selector.write_all(wanted.as_bytes()).map_err(failed)?;
        selector.sync_all().map_err(failed)?;
        let _ = rustix::fs::fadvise(&selector, 0, None, rustix::fs::Advice::DontNeed);
        let mut back = vec![0; size as usize];
        selector.seek(SeekFrom::Start(at)).map_err(failed)?;
        selector.read_exact(&mut back).map_err(failed)?;
        if back != wanted.as_bytes() {
            return Err("the selector didn't read back as written".into());
        }
        Ok(())
    }

    fn output(command: &mut Command) -> Result<String, String> {
        let out = command.output().map_err(|e| format!("can't run {:?}: {e}", command.get_program()))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "{:?} failed ({}): {}",
                command.get_program(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }

    fn execute(command: &mut Command) -> Result<(), String> {
        output(command).map(|_| ())
    }
}
