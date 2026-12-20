//! `cargo xtask upgrade-test [--reuse]`: upgrades from a file on a USB stick, end to end, on x86-64
//! in QEMU/KVM, with no network: both of the box's NICs have no backend, so nothing reaches the
//! computer's network (docs/design/upgrades.md).
//!
//! It builds four debug images and their upgrade files (with `--reuse`, those already built are
//! kept): `base`, the normal one, and three variants of it, each another build with a verity hash
//! of its own: `second`, `third`, and `broken`, whose core refuses to start on an installed box,
//! though it runs live from the stick, as a release broken in a way only the installed box shows.
//! Then, on an empty disk:
//!
//! 1. `base` is installed from its stick, through the install API, as the welcome page does, and
//!    the admin password is saved on it: an upgrade is the root account's.
//! 2. `broken`'s file is plugged in on a stick and upgraded to, through the API, into slot B: its
//!    trial boot fails, and the box starts `base` again by itself. The version is withheld.
//! 3. `second` (slot B): its trial passes on its health alone (the box isn't activated, so nothing
//!    is routed by design), its boot entry is kept, and its store is `base`'s, copied. The wizard's
//!    step is changed on it.
//! 4. Going back, through the API: `base` again, on trial, kept, with its own store as it was (the
//!    wizard's step as before 3), and `second` left.
//! 5. `third` (slot B, over `second`): kept.
//! 6. `second` (slot A, over `base`), and the box restarted during its trial: it falls back to
//!    `third`.
//!
//! Each boot checks the running image (its usrhash), the boot entries (a spent trial ends in
//! `+0-1.efi`), the store the core uses, and what `GET /system/firmware` says. At the end both stores
//! are read from the disk's `/var` and checked by SQLite. Everything the box printed is in the work
//! directory under `target/`, one log per machine.
//!
//! What it can't show, the hands-on lab does: the trial waiting for a routed connection after
//! Activate, and keeping the version once one is.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, ExitCode, Stdio},
    sync::mpsc::{self, Receiver, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::{
    image::{self, Platform, Variant},
    lab::{OVMF_CODE, OVMF_VARS, qmp},
    layout::{self, Arch, Kind},
};

/// The box's disk: sparse, as large as the installer wants.
const DISK: u64 = 16 << 30;

/// The machine's SMBIOS UUID, so its machine ID is the same on every boot.
const MACHINE: &str = "5b2e7c1a-93d4-4f60-8a2b-6c1d0e9f4a37";

/// The variants built on top of `base`, and what each adds.
const VARIANTS: [&str; 3] = ["second", "third", "broken"];

/// The drop-in that breaks `broken` once it is installed: its core starts only on a `/var` in
/// memory, as it is when the box runs live from the stick.
const BROKEN: &str = "\
# Made by cargo xtask upgrade-test: a release whose core starts only when the box runs live.
[Service]
ExecStartPre=/bin/sh -c 'test \"$$(stat -f -c %%T /var)\" = tmpfs'
";

/// The admin password the test saves.
const PASSWORD: &str = "upgrade-test-password-4821";

/// How long a boot may take to reach its root shell.
const BOOT: Duration = Duration::from_secs(180);
/// How long a trial may take to pass: three healthy minutes, after the core's start.
const TRIAL: Duration = Duration::from_secs(420);
/// How long writing an upgrade, or the install, may take, up to the box's restart.
const STAGING: Duration = Duration::from_secs(300);
/// How long one command on the console may take.
const ANSWER: Duration = Duration::from_secs(30);

pub fn run(args: &[String]) -> ExitCode {
    let reuse = match args {
        [] => false,
        [flag] if flag == "--reuse" => true,
        _ => {
            eprintln!("usage: cargo xtask upgrade-test [--reuse]");
            return ExitCode::from(2);
        }
    };
    match test(reuse) {
        Ok(work) => {
            println!("xtask: upgrade-test: PASS ({})", work.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("xtask: upgrade-test: FAIL: {e}");
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    println!("xtask: upgrade-test: {what}");
}

/// An image, its upgrade file, and its usrhash: the UUIDs of its `/usr` and its verity hashes, the
/// root hash its kernel image names.
#[derive(Clone)]
struct Image {
    name: &'static str,
    path: PathBuf,
    update: PathBuf,
    hash: String,
}

fn test(reuse: bool) -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask/ is in the repository").to_path_buf();
    let images = images(&root, reuse)?;
    let [base, second, third, broken] = images;

    let work = tempdir(&root.join("target"))?;
    say(&format!("work directory: {}", work.display()));
    let disk = work.join("box.raw");
    fs::File::create(&disk).and_then(|f| f.set_len(DISK)).map_err(|e| format!("{}: {e}", disk.display()))?;
    copy(Path::new(OVMF_VARS), &work.join("vars.fd"))?;
    let w = Work { dir: work.clone(), disk };
    let sticks: Vec<PathBuf> = [&second, &third, &broken].iter().map(|i| w.stick(i)).collect::<Result<_, _>>()?;
    let [second_stick, third_stick, broken_stick] = <[PathBuf; 3]>::try_from(sticks).expect("three");

    // 1. base, installed for real, from its stick; the admin password saved.
    w.install(&base)?;
    w.slots(Some(&base), None)?;
    let mut vm = w.boot("box")?;
    vm.check(&base, Slot::A)?;
    vm.not_on_trial()?;
    vm.core_active()?;
    vm.save_password()?;
    let step = vm.step()?;

    // 2. broken into slot B: it fails, and base comes back; its version is withheld.
    vm.upgrade(&broken_stick, &broken)?;
    vm.settle_on(&base, &[&broken])?;
    vm.check(&base, Slot::A)?;
    vm.not_on_trial()?;
    vm.fell_back_from(&broken)?;
    let firmware = vm.firmware()?;
    expect_other(&firmware, "failed")?;
    if firmware["status"]["withheld"].as_array().is_none_or(Vec::is_empty) {
        return Err(format!("no version is withheld after a fallback: {firmware}"));
    }

    // 3. second into slot B: kept on its health alone, with base's store.
    vm.upgrade(&second_stick, &second)?;
    vm.settle_on(&second, &[])?;
    vm.check(&second, Slot::B)?;
    vm.passes_trial(&second)?;
    expect_other(&vm.firmware()?, "previous")?;
    if vm.step()? != step {
        return Err("second didn't start from base's configuration".into());
    }
    vm.set_step(if step == "check" { "welcome" } else { "check" })?;
    let changed = vm.step()?;

    // 4. Back to base, on trial: kept, with its own configuration as it was; second left.
    vm.go_back()?;
    vm.settle_on(&base, &[])?;
    vm.check(&base, Slot::A)?;
    vm.passes_trial(&base)?;
    expect_other(&vm.firmware()?, "left")?;
    let now = vm.step()?;
    if now != step || now == changed {
        return Err(format!("going back brought the wizard's step {now:?}, not base's {step:?}"));
    }

    // 5. third into slot B, over second: kept.
    vm.upgrade(&third_stick, &third)?;
    vm.settle_on(&third, &[])?;
    vm.check(&third, Slot::B)?;
    vm.passes_trial(&third)?;
    expect_other(&vm.firmware()?, "previous")?;
    w.slots(Some(&base), Some(&third))?;

    // 6. second into slot A, and a restart during its trial: back to third.
    vm.upgrade(&second_stick, &second)?;
    vm.settle_on(&second, &[])?;
    vm.check(&second, Slot::A)?;
    vm.on_trial()?;
    say("restarting the box during the trial");
    vm.send("systemctl reboot")?;
    vm.restarted()?;
    vm.settle_on(&third, &[])?;
    vm.check(&third, Slot::B)?;
    vm.not_on_trial()?;
    expect_other(&vm.firmware()?, "failed")?;
    vm.poweroff()?;

    w.slots(Some(&second), Some(&third))?;
    w.stores()?;
    Ok(work)
}

/// That `GET /system/firmware` says the other slot is `state`.
fn expect_other(firmware: &Value, state: &str) -> Result<(), String> {
    if firmware["status"]["other"]["state"] != state {
        return Err(format!("the other slot should be {state}: {firmware}"));
    }
    Ok(())
}

/// Builds the four images and their upgrade files, or with `reuse`, keeps those already built. Each
/// build writes its upgrade file beside its image under the same name, which a variant's would
/// overwrite: each is moved to a name of its own here.
fn images(root: &Path, reuse: bool) -> Result<[Image; 4], String> {
    let out = root.join("target/image");
    let files = out.join("upgrade-test");
    fs::create_dir_all(&files).map_err(|e| format!("{}: {e}", files.display()))?;
    let built_file = out.join(wrenway_upgrade_file::file_name(
        env!("CARGO_PKG_VERSION"),
        wrenway_upgrade_file::X86_64,
        wrenway_upgrade_file::DEBUG,
    ));
    let keep = |name: &str| -> Result<PathBuf, String> {
        let to = files.join(format!("{name}.wwupdate"));
        fs::rename(&built_file, &to).map_err(|e| format!("{}: {e}", built_file.display()))?;
        Ok(to)
    };
    let base_path = out.join("wrenway-debug.raw");
    let base_file = files.join("base.wwupdate");
    if !(reuse && base_path.exists() && base_file.exists()) {
        image::build(Platform::X86_64, true)?;
        keep("base")?;
    }
    let mut built = vec![image_of("base", base_path, base_file)?];
    for name in VARIANTS {
        let path = out.join(format!("wrenway-debug-{name}.raw"));
        let file = files.join(format!("{name}.wwupdate"));
        if !(reuse && path.exists() && file.exists()) {
            let tree = root.join("target/image-build/variants").join(name);
            image::remove(&tree)?;
            variant_tree(&tree, name)?;
            image::build_variant(Platform::X86_64, true, Some(Variant { name, tree: &tree }))?;
            keep(name)?;
        }
        built.push(image_of(name, path, file)?);
    }
    for (i, a) in built.iter().enumerate() {
        say(&format!("{}: {} (usrhash {})", a.name, a.path.display(), a.hash));
        if let Some(b) = built[i + 1..].iter().find(|b| b.hash == a.hash) {
            return Err(format!(
                "{} and {} are the same build (usrhash {}): build them again without --reuse",
                a.name, b.name, a.hash
            ));
        }
    }
    built.try_into().map_err(|_| "expected four images".to_string())
}

/// The tree a variant lays over the image: its name, and for `broken`, the drop-in that breaks it.
fn variant_tree(tree: &Path, name: &str) -> Result<(), String> {
    let write = |path: &Path, text: &str| {
        fs::create_dir_all(path.parent().expect("a file in a directory"))
            .and_then(|()| fs::write(path, text))
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    write(&tree.join("usr/lib/wrenway/variant"), &format!("{name}\n"))?;
    if name == "broken" {
        write(&tree.join("usr/lib/systemd/system/wrenway-core.service.d/broken.conf"), BROKEN)?;
    }
    Ok(())
}

fn image_of(name: &'static str, path: PathBuf, update: PathBuf) -> Result<Image, String> {
    let partitions = partitions(&path)?;
    let hash = usrhash(&partitions, 1).ok_or_else(|| format!("{}: no /usr and verity pair", path.display()))?;
    // The file's manifest names the same build.
    let mut head = Vec::new();
    fs::File::open(&update)
        .and_then(|f| f.take(1 << 20).read_to_end(&mut head))
        .map_err(|e| format!("{}: {e}", update.display()))?;
    let mut reader = wrenway_upgrade_file::Reader::new(&head[..]);
    let member = reader.next_member().map_err(|e| format!("{}: {e}", update.display()))?;
    let mut manifest = Vec::new();
    if member.is_some_and(|m| m.name == wrenway_upgrade_file::MANIFEST) {
        reader.read_to_end(&mut manifest).map_err(|e| format!("{}: {e}", update.display()))?;
    }
    let manifest: wrenway_upgrade_file::Manifest =
        serde_json::from_slice(&manifest).map_err(|e| format!("{}: its manifest: {e}", update.display()))?;
    if manifest.usrhash != hash {
        return Err(format!("{} isn't {}'s build: build them again without --reuse", update.display(), name));
    }
    Ok(Image { name, path, update, hash })
}

/// The partitions of a disk or an image, from its GPT.
fn partitions(path: &Path) -> Result<Vec<layout::Partition>, String> {
    let mut first = vec![0u8; 34 * 512];
    fs::File::open(path).and_then(|mut f| f.read_exact(&mut first)).map_err(|e| format!("{}: {e}", path.display()))?;
    layout::read(&first, Arch::X86_64)
}

/// The usrhash of the `/usr` partition at `at` and the verity partition after it, if they are one.
fn usrhash(partitions: &[layout::Partition], at: usize) -> Option<String> {
    let (usr, verity) = (partitions.get(at)?, partitions.get(at + 1)?);
    (usr.kind == Kind::Usr && verity.kind == Kind::UsrVerity)
        .then(|| format!("{}{}", usr.uuid, verity.uuid).replace('-', "").to_ascii_lowercase())
}

/// A fresh directory under `target/`, kept for the logs.
fn tempdir(target: &Path) -> Result<PathBuf, String> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let dir = target.join(format!("upgrade-test-{stamp}"));
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    fs::copy(from, to).map(drop).map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
}

/// The installed box's two slots: A is partitions 2 and 3, B 4 and 5; each keeps its own store.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slot {
    A,
    B,
}

impl Slot {
    /// The core's state directory, under `/var/lib/private`, on this slot.
    fn store(self) -> &'static str {
        match self {
            Slot::A => "wrenway",
            Slot::B => "wrenway-b",
        }
    }
}

struct Work {
    dir: PathBuf,
    disk: PathBuf,
}

impl Work {
    /// Boots the machine from its disk, with its own firmware variables, QEMU going on across a
    /// restart, as an upgrade or a failed trial restarts the box. It has a USB controller, for the
    /// sticks the test plugs in.
    fn boot(&self, name: &str) -> Result<Vm, String> {
        say(&format!("boot: {name}"));
        let mut command = self.qemu(&self.dir.join("vars.fd"));
        command.args(["-device", "qemu-xhci,id=xhci"]);
        Vm::start(command, &self.dir.join(format!("{name}.log")), self.dir.join("qmp.sock"))
    }

    fn qemu(&self, vars: &Path) -> Command {
        let qmp = self.dir.join("qmp.sock");
        let _ = fs::remove_file(&qmp);
        let mut command = Command::new("qemu-system-x86_64");
        command
            .args(["-machine", "q35,accel=kvm", "-cpu", "host", "-m", "2048", "-smp", "2", "-uuid", MACHINE])
            .args(["-display", "none", "-serial", "stdio", "-monitor", "none"])
            .arg("-qmp")
            .arg(format!("unix:{},server=on,wait=off", qmp.display()))
            // No network: the NICs have no backend.
            .args(["-nic", "none", "-device", "virtio-net-pci", "-device", "virtio-net-pci"])
            .arg("-drive")
            .arg(format!("if=pflash,format=raw,readonly=on,file={OVMF_CODE}"))
            .arg("-drive")
            .arg(format!("if=pflash,format=raw,file={}", vars.display()))
            .arg("-drive")
            .arg(format!("if=none,id=disk,format=raw,file={}", self.disk.display()))
            .args(["-device", "virtio-blk-pci,drive=disk,bootindex=2"]);
        command
    }

    /// Installs `image` onto the empty disk from its stick, as the welcome page's Install does: with
    /// fresh firmware variables and the stick first, QEMU quitting when the box restarts.
    fn install(&self, image: &Image) -> Result<(), String> {
        say("boot: install");
        let vars = self.dir.join("stick-vars.fd");
        copy(Path::new(OVMF_VARS), &vars)?;
        let mut command = self.qemu(&vars);
        command
            .args(["-no-reboot", "-device", "qemu-xhci,id=xhci", "-drive"])
            .arg(format!("if=none,id=stick-image,format=raw,file={},snapshot=on", image.path.display()))
            .args(["-device", "usb-storage,bus=xhci.0,drive=stick-image,id=stick,bootindex=1"]);
        let mut vm = Vm::start(command, &self.dir.join("install.log"), self.dir.join("qmp.sock"))?;
        vm.check_live(image)?;
        let disk = vm.disk()?;
        let answer = vm.run(
            &format!(
                "curl -ksS -H 'Wrenway-Anti-Forgery: 1' -F disk={disk} -w ' HTTP%{{http_code}}' https://127.0.0.1/api/v1/system/install"
            ),
            Duration::from_secs(60),
        )?;
        if !answer.contains("HTTP202") {
            return Err(format!("the install wasn't accepted: {answer} (see {})", vm.log.display()));
        }
        vm.until_remove_stick()?;
        vm.pull_stick()
    }

    /// A stick with `image`'s upgrade file on it, and something else beside it: a FAT file system
    /// made and filled by mkosi's tools tree.
    fn stick(&self, image: &Image) -> Result<PathBuf, String> {
        let stick = self.dir.join(format!("stick-{}.vfat", image.name));
        let size = fs::metadata(&image.update).map_err(|e| format!("{}: {e}", image.update.display()))?.len();
        fs::File::create(&stick)
            .and_then(|f| f.set_len((size + (64 << 20)).next_multiple_of(1 << 20)))
            .map_err(|e| format!("{}: {e}", stick.display()))?;
        let cache = image::cache_dir()?;
        let mkosi = image::mkosi(&cache)?;
        let tools = image::tools_tree(&cache, &mkosi)?;
        let notes = self.dir.join("notes.txt");
        fs::write(&notes, "not an upgrade\n").map_err(|e| format!("{}: {e}", notes.display()))?;
        let target = format!("::/wrenway-{}-x86-64-debug.wwupdate", image.name);
        image::execute(image::sandbox(&mkosi, &tools).args(["mkfs.vfat", "-n", "UPGRADE"]).arg(&stick))?;
        image::execute(
            image::sandbox(&mkosi, &tools).args(["mcopy", "-i"]).arg(&stick).arg(&image.update).arg(&target),
        )?;
        image::execute(
            image::sandbox(&mkosi, &tools).args(["mcopy", "-i"]).arg(&stick).arg(&notes).arg("::/notes.txt"),
        )?;
        Ok(stick)
    }

    /// Which image each slot holds, by its partitions' UUIDs on the disk.
    fn slots(&self, a: Option<&Image>, b: Option<&Image>) -> Result<(), String> {
        let partitions = partitions(&self.disk)?;
        let kinds: Vec<Kind> = partitions.iter().map(|p| p.kind).collect();
        let expected = [Kind::Esp, Kind::Usr, Kind::UsrVerity, Kind::Usr, Kind::UsrVerity, Kind::Var];
        if kinds != expected {
            return Err(format!("the disk is laid out as {kinds:?}, not {expected:?}"));
        }
        for (slot, at, image) in [(Slot::A, 1, a), (Slot::B, 3, b)] {
            if let Some(image) = image
                && usrhash(&partitions, at).as_deref() != Some(image.hash.as_str())
            {
                return Err(format!("slot {slot:?} doesn't hold {}", image.name));
            }
        }
        Ok(())
    }

    /// Both stores, read from the disk's `/var` after the last shutdown: whole, checkpointed, and
    /// with the root account.
    fn stores(&self) -> Result<(), String> {
        let partitions = partitions(&self.disk)?;
        let var = partitions.iter().find(|p| p.kind == Kind::Var).ok_or("the disk has no /var")?;
        let fs = format!("{}?offset={}", self.disk.display(), var.start);
        for slot in [Slot::A, Slot::B] {
            let dir = format!("/lib/private/{}", slot.store());
            let listing = image::output(Command::new("debugfs").args(["-R", &format!("ls -l {dir}"), &fs]))?;
            if listing.contains("store.sqlite-wal") {
                return Err(format!("slot {slot:?}'s store was left with a write-ahead log: {listing}"));
            }
            let copy = self.dir.join(format!("{}.sqlite", slot.store()));
            image::output(Command::new("debugfs").args([
                "-R",
                &format!("dump {dir}/store.sqlite {}", copy.display()),
                &fs,
            ]))?;
            let db = rusqlite::Connection::open(&copy).map_err(|e| format!("{}: {e}", copy.display()))?;
            let check: String = db
                .query_row("pragma integrity_check", [], |r| r.get(0))
                .map_err(|e| format!("{}: {e}", copy.display()))?;
            if check != "ok" {
                return Err(format!("slot {slot:?}'s store: {check}"));
            }
            let document: String = db
                .query_row("select document from state where id = 1", [], |r| r.get(0))
                .map_err(|e| format!("{}: {e}", copy.display()))?;
            let state: Value = serde_json::from_str(&document).map_err(|e| format!("{}: {e}", copy.display()))?;
            if !has_accounts(&state) {
                return Err(format!("slot {slot:?}'s store has no root account"));
            }
            say(&format!("slot {slot:?}'s store is whole, with the admin password"));
        }
        Ok(())
    }
}

/// Whether a state document holds an account.
fn has_accounts(state: &Value) -> bool {
    match &state["accounts"] {
        Value::Object(map) => !map.is_empty(),
        Value::Array(list) => !list.is_empty(),
        _ => false,
    }
}

/// A running machine and its serial console, a root shell on the debug image.
struct Vm {
    child: Child,
    stdin: ChildStdin,
    output: Receiver<Vec<u8>>,
    /// What it printed and nothing waited for yet.
    seen: String,
    /// Whether it has exited (its console closed).
    gone: bool,
    log: PathBuf,
    qmp: PathBuf,
    /// The next command's number, for its markers.
    next: u32,
}

impl Vm {
    fn start(mut command: Command, log: &Path, qmp: PathBuf) -> Result<Vm, String> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("qemu-system-x86_64: {e}"))?;
        let stdin = child.stdin.take().expect("piped");
        let mut stdout = child.stdout.take().expect("piped");
        let mut file = fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
        let (send, output) = mpsc::channel();
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            while let Ok(n) = stdout.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let _ = file.write_all(&chunk[..n]);
                if send.send(chunk[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut vm =
            Vm { child, stdin, output, seen: String::new(), gone: false, log: log.to_path_buf(), qmp, next: 0 };
        vm.prompt()?;
        Ok(vm)
    }

    /// Waits until `found` finds something in what the machine printed, and drops what it printed
    /// up to there.
    fn expect(
        &mut self,
        what: &str,
        within: Duration,
        mut found: impl FnMut(&str) -> Option<usize>,
    ) -> Result<(), String> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(end) = found(&self.seen) {
                self.seen.drain(..end);
                return Ok(());
            }
            if self.gone {
                return Err(format!("the machine stopped while waiting for {what} (see {})", self.log.display()));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(format!(
                    "gave up waiting for {what} after {}s (see {})",
                    within.as_secs(),
                    self.log.display()
                ));
            }
            match self.output.recv_timeout(left) {
                Ok(chunk) => self.seen.push_str(&String::from_utf8_lossy(&chunk)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => self.gone = true,
            }
        }
    }

    /// Waits for the root shell's prompt, then quiets the kernel on the console and stops it echoing.
    fn prompt(&mut self) -> Result<(), String> {
        self.expect("the root shell", BOOT, prompt_end)?;
        self.send("dmesg -n 1; stty -echo cols 512")?;
        Ok(())
    }

    fn send(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.stdin, "{line}").and_then(|()| self.stdin.flush()).map_err(|e| format!("the console: {e}"))
    }

    /// Runs `command` in the root shell and gives what it printed, trimmed.
    fn run(&mut self, command: &str, within: Duration) -> Result<String, String> {
        self.next += 1;
        let n = self.next;
        // The markers are written with arithmetic, so an echo of the command line never matches.
        self.send(&format!("echo @@B$(({n}))@@; {command}; echo; echo @@E$(({n}))@@"))?;
        let (begin, end) = (format!("@@B{n}@@"), format!("@@E{n}@@"));
        let mut out = String::new();
        self.expect(&format!("`{command}`"), within, |seen| {
            let from = seen.find(&begin)? + begin.len();
            let to = from + seen[from..].find(&end)?;
            out = clean(&seen[from..to]);
            Some(to + end.len())
        })
        .map(|()| out)
    }

    /// Runs `command` every two seconds until what it prints satisfies `done`.
    fn until(
        &mut self,
        command: &str,
        done: impl Fn(&str) -> bool,
        within: Duration,
        what: &str,
    ) -> Result<String, String> {
        let deadline = Instant::now() + within;
        loop {
            let out = self.run(command, ANSWER)?;
            if done(&out) {
                return Ok(out);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "gave up waiting for {what}: `{command}` says {out:?} (see {})",
                    self.log.display()
                ));
            }
            thread::sleep(Duration::from_secs(2));
        }
    }

    /// The usrhash of the running image.
    fn usrhash(&mut self) -> Result<String, String> {
        let cmdline = self.run("cat /proc/cmdline", Duration::from_secs(10))?;
        cmdline
            .split_whitespace()
            .find_map(|option| option.strip_prefix("usrhash="))
            .map(str::to_owned)
            .ok_or_else(|| format!("no usrhash= in {cmdline:?}"))
    }

    /// That the box runs `image` live, from its stick.
    fn check_live(&mut self, image: &Image) -> Result<(), String> {
        let hash = self.usrhash()?;
        if hash != image.hash {
            return Err(format!("the stick booted {hash}, not {} (see {})", image.name, self.log.display()));
        }
        let var = self.run("stat -f -c %T /var", Duration::from_secs(10))?;
        if var != "tmpfs" {
            return Err(format!(
                "{} from the stick doesn't run live: /var is {var} (see {})",
                image.name,
                self.log.display()
            ));
        }
        self.core_active()
    }

    /// That the box runs `image` from its disk, from `slot`, with that slot's store.
    fn check(&mut self, image: &Image, slot: Slot) -> Result<(), String> {
        let hash = self.usrhash()?;
        if hash != image.hash {
            return Err(format!("the box runs {hash}, not {} (see {})", image.name, self.log.display()));
        }
        let store = self.run("systemctl show -p StateDirectory --value wrenway-core", Duration::from_secs(10))?;
        if store != slot.store() {
            return Err(format!(
                "{} should use slot {slot:?}'s store, {}, not {store:?} (see {})",
                image.name,
                slot.store(),
                self.log.display()
            ));
        }
        say(&format!("runs {} from slot {slot:?}, entries {:?}", image.name, self.entries()?));
        Ok(())
    }

    /// The boot entries on the disk's EFI system partition.
    fn entries(&mut self) -> Result<Vec<String>, String> {
        let out = self.run("ls /boot/EFI/Linux", Duration::from_secs(20))?;
        Ok(out.split_whitespace().map(str::to_owned).collect())
    }

    /// That this boot is a trial: its check runs, and the API says so.
    fn on_trial(&mut self) -> Result<(), String> {
        let state = self.run("systemctl show -p SubState --value wrenway-trial", Duration::from_secs(10))?;
        if state != "running" {
            return Err(format!("this boot isn't a trial: wrenway-trial is {state:?} (see {})", self.log.display()));
        }
        if self.firmware()?["status"]["trial"] != true {
            return Err(format!("the API doesn't say the version is on trial (see {})", self.log.display()));
        }
        Ok(())
    }

    fn not_on_trial(&mut self) -> Result<(), String> {
        let state = self.run("systemctl show -p SubState --value wrenway-trial", Duration::from_secs(10))?;
        if state == "running" {
            return Err(format!("this boot is a trial (see {})", self.log.display()));
        }
        Ok(())
    }

    /// That the trial of `image` passes: the trial runs, ends, and its version is kept, by the boot
    /// loader's entry too.
    fn passes_trial(&mut self, image: &Image) -> Result<(), String> {
        self.on_trial()?;
        say(&format!("{}: waiting out the trial", image.name));
        self.until("systemctl show -p SubState --value wrenway-trial", |s| s == "exited", TRIAL, "the trial to pass")?;
        let entries = self.entries()?;
        if !entries.iter().any(|e| e.ends_with(&format!("-{}.efi", image.hash))) {
            return Err(format!("{}'s entry kept its counter: {entries:?} (see {})", image.name, self.log.display()));
        }
        if self.firmware()?["status"]["trial"] != false {
            return Err(format!("the API says {} is still on trial (see {})", image.name, self.log.display()));
        }
        say(&format!("{}: kept", image.name));
        Ok(())
    }

    /// That the boot before this one tried `trial` and its core failed: its spent entry is left.
    fn fell_back_from(&mut self, trial: &Image) -> Result<(), String> {
        let entries = self.entries()?;
        if !entries.iter().any(|e| e.contains(&trial.hash) && e.ends_with("+0-1.efi")) {
            return Err(format!("no spent entry for {} in {entries:?} (see {})", trial.name, self.log.display()));
        }
        let core = self.run("journalctl -b -1 -u wrenway-core -o cat | grep -c 'Failed with result'", ANSWER)?;
        if core.trim() == "0" {
            return Err(format!("{}'s core didn't fail in the boot before (see {})", trial.name, self.log.display()));
        }
        say(&format!("{} was tried, its core failed, and the box fell back", trial.name));
        Ok(())
    }

    /// That the core runs, given a minute to start.
    fn core_active(&mut self) -> Result<(), String> {
        self.until("systemctl is-active wrenway-core", |s| s == "active", Duration::from_secs(60), "the core to run")
            .map(drop)
    }

    /// An API call, signed in when the test has signed in: what it answered, and its HTTP status.
    fn api(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, String), String> {
        let data = body.map_or(String::new(), |b| {
            format!(" -H 'Content-Type: application/json' -d '{}'", b.to_string().replace('\'', ""))
        });
        let out = self.run(
            &format!(
                "curl -ksS -b /run/upgrade-test.cookies -c /run/upgrade-test.cookies -X {method} \
                 -H 'Wrenway-Anti-Forgery: 1'{data} -w '\\n@@%{{http_code}}' https://127.0.0.1/api/v1{path}"
            ),
            Duration::from_secs(60),
        )?;
        let (answer, code) = out.rsplit_once("@@").ok_or_else(|| format!("{method} {path}: {out}"))?;
        let code = code.trim().parse().map_err(|_| format!("{method} {path}: {out}"))?;
        Ok((code, answer.trim().to_owned()))
    }

    /// Saves the admin password, as the wizard does, and signs in as root.
    fn save_password(&mut self) -> Result<(), String> {
        let (code, answer) =
            self.api("POST", "/accounts", Some(&json!({"spec": {"password": PASSWORD, "time_zone": "UTC"}})))?;
        if code != 201 {
            return Err(format!("saving the admin password answered {code}: {answer} (see {})", self.log.display()));
        }
        self.sign_in()
    }

    /// Signs in as root: its store has the root account (and a session it may have lost to a
    /// fallback).
    fn sign_in(&mut self) -> Result<(), String> {
        let (code, answer) = self.api("POST", "/accounts/root/sessions", Some(&json!({"password": PASSWORD})))?;
        if !(200..300).contains(&code) {
            return Err(format!("signing in answered {code}: {answer} (see {})", self.log.display()));
        }
        Ok(())
    }

    /// `GET /system/firmware`.
    fn firmware(&mut self) -> Result<Value, String> {
        let (code, answer) = self.api("GET", "/system/firmware", None)?;
        if code != 200 {
            return Err(format!("GET /system/firmware answered {code}: {answer} (see {})", self.log.display()));
        }
        serde_json::from_str(&answer).map_err(|e| format!("GET /system/firmware: {e}: {answer}"))
    }

    /// The wizard's step, a piece of the configuration each slot keeps.
    fn step(&mut self) -> Result<String, String> {
        let (code, answer) = self.api("GET", "/setup", None)?;
        let setup: Value = serde_json::from_str(&answer).map_err(|e| format!("GET /setup ({code}): {e}: {answer}"))?;
        setup["spec"]["step"].as_str().map(str::to_owned).ok_or_else(|| format!("GET /setup: {answer}"))
    }

    fn set_step(&mut self, step: &str) -> Result<(), String> {
        let (code, answer) = self.api("PATCH", "/setup", Some(&json!({"spec": {"step": step}})))?;
        if code != 200 {
            return Err(format!("moving the wizard to {step} answered {code}: {answer}"));
        }
        Ok(())
    }

    /// Plugs in `stick`, upgrades from the upgrade file on it through the API, as the Settings tab
    /// does, and follows the box's restart into it. The stick comes out once the box is back.
    fn upgrade(&mut self, stick: &Path, image: &Image) -> Result<(), String> {
        say(&format!("upgrading to {}", image.name));
        qmp::execute_with(
            &self.qmp,
            "blockdev-add",
            json!({"driver": "raw", "node-name": "stick-image", "read-only": true,
                   "file": {"driver": "file", "filename": stick.display().to_string(), "read-only": true}}),
        )?;
        qmp::execute_with(
            &self.qmp,
            "device_add",
            json!({"driver": "usb-storage", "bus": "xhci.0", "drive": "stick-image", "id": "stick", "removable": true}),
        )?;
        let wanted = format!("wrenway-{}-", image.name);
        let mut id = String::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        while id.is_empty() {
            let firmware = self.firmware()?;
            let files = firmware["status"]["files"].as_array().cloned().unwrap_or_default();
            if let Some(file) = files.iter().find(|f| f["name"].as_str().is_some_and(|n| n.starts_with(&wanted))) {
                if !file["refused"].is_null() {
                    return Err(format!("the box refuses {}: {file}", image.name));
                }
                id = file["id"].as_str().unwrap_or_default().to_owned();
            } else if Instant::now() >= deadline {
                return Err(format!("the stick's file isn't listed: {firmware} (see {})", self.log.display()));
            } else {
                thread::sleep(Duration::from_secs(2));
            }
        }
        let (code, answer) = self.api("POST", "/system/firmware/upgrade", Some(&json!({"file": id})))?;
        if code != 202 {
            return Err(format!("the upgrade wasn't accepted: {code} {answer} (see {})", self.log.display()));
        }
        self.restarted()?;
        qmp::execute_with(&self.qmp, "device_del", json!({"id": "stick"}))?;
        // The device goes once the guest lets it go; its drive after it.
        let deadline = Instant::now() + Duration::from_secs(30);
        while qmp::execute_with(&self.qmp, "blockdev-del", json!({"node-name": "stick-image"})).is_err() {
            if Instant::now() >= deadline {
                return Err("the stick's drive didn't go".into());
            }
            thread::sleep(Duration::from_millis(500));
        }
        Ok(())
    }

    /// Goes back to the previous version through the API, and follows the box's restart.
    fn go_back(&mut self) -> Result<(), String> {
        say("going back");
        let (code, answer) = self.api("POST", "/system/firmware/back", None)?;
        if code != 202 {
            return Err(format!("going back wasn't accepted: {code} {answer} (see {})", self.log.display()));
        }
        self.restarted()
    }

    /// Waits for the box to restart: the kernel's last line.
    fn restarted(&mut self) -> Result<(), String> {
        let line = "reboot: Restarting system";
        self.expect("the box to restart", STAGING, |seen| seen.find(line).map(|at| at + line.len()))
    }

    /// Waits until the box runs `image`, through any boots of `passing` on the way (a broken
    /// version restarts the box before its shell, or soon after), and signs in again.
    fn settle_on(&mut self, image: &Image, passing: &[&Image]) -> Result<(), String> {
        let deadline = Instant::now() + 2 * TRIAL;
        loop {
            self.prompt()?;
            let hash = self.usrhash()?;
            if hash == image.hash {
                break;
            }
            if !passing.iter().any(|p| p.hash == hash) || Instant::now() >= deadline {
                return Err(format!("the box runs {hash}, not {} (see {})", image.name, self.log.display()));
            }
            say(&format!("{hash} is up on the way to {}: waiting for its restart", image.name));
            self.restarted()?;
        }
        self.core_active()?;
        self.sign_in()
    }

    /// The disk to install onto, as `GET /system` offers it.
    fn disk(&mut self) -> Result<String, String> {
        let answer = self.run("curl -ksS https://127.0.0.1/api/v1/system", Duration::from_secs(30))?;
        let system: Value = serde_json::from_str(&answer).map_err(|e| format!("GET /system: {e}: {answer}"))?;
        let disks = system["status"]["disks"].as_array().cloned().unwrap_or_default();
        let fit: Vec<&Value> = disks.iter().filter(|d| d["boot"] != true).collect();
        match fit.as_slice() {
            [disk] => disk["id"].as_str().map(str::to_owned).ok_or_else(|| format!("a disk with no id: {answer}")),
            _ => Err(format!("expected one disk, the router offers {answer} (see {})", self.log.display())),
        }
    }

    /// Waits until the install says to remove the stick, or fails.
    fn until_remove_stick(&mut self) -> Result<(), String> {
        let out = self.until(
            "systemctl show -p StatusText --value wrenway-install; systemctl is-failed --quiet wrenway-install && echo FAILED",
            |s| s.contains("remove_media") || s.contains("FAILED"),
            STAGING,
            "the stick to be ready to remove",
        )?;
        if out.contains("FAILED") {
            let journal = self.run("journalctl -u wrenway-install --no-pager | tail -30", Duration::from_secs(20))?;
            return Err(format!("the install failed:\n{journal}"));
        }
        Ok(())
    }

    /// Pulls the stick: the box restarts from its disk, and QEMU, started with `-no-reboot`, quits.
    fn pull_stick(mut self) -> Result<(), String> {
        qmp::execute_with(&self.qmp, "device_del", serde_json::json!({ "id": "stick" }))?;
        self.exited(Duration::from_secs(90))
    }

    /// Shuts the box down, and waits for QEMU to quit.
    fn poweroff(mut self) -> Result<(), String> {
        self.send("systemctl poweroff")?;
        self.exited(Duration::from_secs(120))
    }

    fn exited(&mut self, within: Duration) -> Result<(), String> {
        let deadline = Instant::now() + within;
        loop {
            if let Some(status) = self.child.try_wait().map_err(|e| e.to_string())? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(format!("QEMU exited with {status} (see {})", self.log.display()))
                };
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                return Err(format!(
                    "the machine didn't stop within {}s (see {})",
                    within.as_secs(),
                    self.log.display()
                ));
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
}

impl Drop for Vm {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Where a root shell's prompt ends, if `seen` has one: `root@<host>:<dir># `.
fn prompt_end(seen: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(at) = seen[from..].find("root@") {
        let start = from + at;
        let line_end = seen[start..].find(['\r', '\n']).map_or(seen.len(), |n| start + n);
        if let Some(hash) = seen[start..line_end].find("# ") {
            return Some(start + hash + 2);
        }
        from = start + 5;
    }
    None
}

/// A command's output without carriage returns and terminal escapes, trimmed.
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {}
            '\u{1b}' => {
                // A CSI sequence: ESC [ parameters, then a final letter.
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for c in chars.by_ref() {
                        if c.is_ascii_alphabetic() || c == '~' {
                            break;
                        }
                    }
                }
            }
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_found_after_what_comes_before_it() {
        let seen = "Debian GNU/Linux 13 router ttyS0\r\nroot@router:~# ";
        assert_eq!(prompt_end(seen), Some(seen.len()));
    }

    #[test]
    fn a_login_line_is_no_prompt() {
        assert_eq!(prompt_end("router login: root (automatic login)\r\n"), None);
        assert_eq!(prompt_end("root@router:~#"), None);
    }

    #[test]
    fn output_loses_escapes_and_carriage_returns() {
        assert_eq!(clean("\r\n\u{1b}[?2004lactive\r\n"), "active");
    }

    #[test]
    fn the_usrhash_is_both_uuids_without_dashes() {
        let part = |kind, uuid: &str| layout::Partition {
            kind,
            label: "wrenway_0.1.0".into(),
            uuid: uuid.into(),
            start: 0,
            size: 0,
        };
        let partitions = [
            part(Kind::Esp, "00000000-0000-0000-0000-000000000000"),
            part(Kind::Usr, "DB68C4D7-42D7-9CE4-C41F-67B7681343FA"),
            part(Kind::UsrVerity, "184EA977-8644-6315-0089-185A2C8AF859"),
        ];
        assert_eq!(
            usrhash(&partitions, 1).as_deref(),
            Some("db68c4d742d79ce4c41f67b7681343fa184ea977864463150089185a2c8af859")
        );
        assert_eq!(usrhash(&partitions, 0), None);
    }

    #[test]
    fn the_broken_drop_in_escapes_what_systemd_would_expand() {
        assert!(BROKEN.contains("$$(stat -f -c %%T /var)"));
    }

    #[test]
    fn accounts_are_found_in_a_map_or_a_list() {
        assert!(has_accounts(&serde_json::json!({ "accounts": { "root": {} } })));
        assert!(!has_accounts(&serde_json::json!({ "accounts": {} })));
        assert!(!has_accounts(&serde_json::json!({})));
    }
}
