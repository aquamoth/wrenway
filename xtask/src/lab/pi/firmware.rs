//! The Pi 5's firmware, as the lab plays it (`lab pi-firmware`, which the lab's namespace runs as the
//! box's machine): at each start it reads the card as the board's EEPROM does, and starts QEMU with
//! what it found, with `-no-reboot`, so that a restart ends QEMU and the card is read again.
//!
//! 1. `autoboot.txt`, on the card's first partition (the selector), names the boot partition:
//!    `[all]`'s `boot_partition=`, or `[tryboot]`'s when the run before asked for a trial boot.
//! 2. From that partition: `config.txt`, the kernel and the initrd it names, and `cmdline.txt`.
//!    A partition with none of them to start (boot B as flashed, or one being written) is passed
//!    over, as the firmware moves on: the normal one is started instead, and not on trial.
//! 3. The device tree gets `/chosen/bootloader`, with `tryboot` (1 on a trial boot) and
//!    `partition` (the one started), each a 32-bit big-endian number.
//! 4. QEMU runs until the box stops. A run whose serial console shows the kernel's
//!    `reboot: Restarting system with command '0 tryboot'` makes the next start, only the next, a
//!    trial; any other restart (`reboot: Restarting system`, or a panic's `Rebooting in`) starts the
//!    normal partition. Anything else, the box powering off (`reboot: Power down`) or QEMU told to
//!    quit, ends it.
//!
//! The initrd QEMU gets is the started partition's with the lab's own appended (`lab-initrd`, made
//! once by `lab up` from the initrd the card starts with then): the lab's virtio modules load into that
//! one's kernel only, so a slot with another kernel won't find its disk until the next `lab up`.

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use super::{boot_files, device_tree, firmware_cmdline};
use crate::{
    fat::Fat,
    lab::{Lab, cables},
    layout::{self, Arch},
};

/// What the firmware needs, as `lab up` writes it for the box ([`super::prepare`]).
pub struct Spec {
    pub card: PathBuf,
    /// The lab's own initrd, appended to each start's.
    pub lab_initrd: PathBuf,
    /// `virt`'s device tree with the board's serial number and model.
    pub device_tree: PathBuf,
    /// Where each start's files go.
    pub work: PathBuf,
    /// The serial console's log, which QEMU appends to.
    pub serial_log: PathBuf,
    /// The lab, for its QMP socket and the cables pulled.
    pub lab: Lab,
    /// QEMU's command line, but for the kernel, the initrd, the command line and the device tree.
    pub qemu: Vec<String>,
}

impl Spec {
    pub fn to_json(&self) -> Value {
        json!({
            "card": self.card,
            "lab_initrd": self.lab_initrd,
            "device_tree": self.device_tree,
            "work": self.work,
            "serial_log": self.serial_log,
            "root": self.lab.root,
            "state": self.lab.state,
            "run": self.lab.run,
            "qemu": self.qemu,
        })
    }

    fn from_json(value: &Value) -> Option<Spec> {
        let path = |key: &str| value[key].as_str().map(PathBuf::from);
        Some(Spec {
            card: path("card")?,
            lab_initrd: path("lab_initrd")?,
            device_tree: path("device_tree")?,
            work: path("work")?,
            serial_log: path("serial_log")?,
            lab: Lab { root: path("root")?, state: path("state")?, run: path("run")? },
            qemu: value["qemu"].as_array()?.iter().map(|a| a.as_str().map(String::from)).collect::<Option<_>>()?,
        })
    }
}

/// `lab pi-firmware <spec>`: starts the box again and again, as the firmware, until it stops.
pub fn run(spec: &Path) -> ExitCode {
    match firmware(spec) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            say(&e);
            ExitCode::FAILURE
        }
    }
}

fn say(what: &str) {
    eprintln!("firmware: {what}");
}

fn firmware(spec: &Path) -> Result<(), String> {
    let text = fs::read_to_string(spec).map_err(|e| format!("{}: {e}", spec.display()))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", spec.display()))?;
    let spec = Spec::from_json(&value).ok_or_else(|| format!("{} isn't the firmware's", text.trim()))?;
    // A new box's console log, as QEMU started afresh would have it; from now on it is appended to.
    fs::write(&spec.serial_log, "").map_err(|e| format!("{}: {e}", spec.serial_log.display()))?;
    let mut tryboot = false;
    loop {
        let start = chosen(&spec.card, tryboot)?;
        say(&start.said);
        let argv = files(&spec, &start)?;
        let logged = fs::metadata(&spec.serial_log).map(|m| m.len()).unwrap_or(0);
        let mut qemu = Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("can't start QEMU: {e}"))?;
        repull(&spec.lab);
        let status = qemu.wait().map_err(|e| format!("QEMU: {e}"))?;
        if status.code().is_some_and(|code| code != 0) {
            return Err(format!("QEMU failed ({status})"));
        }
        let console = console_since(&spec.serial_log, logged);
        match restart(&console) {
            Restart::Trial => {
                say(&format!("the box restarts, asking for a trial boot ({status})"));
                tryboot = true;
            }
            Restart::Normal => {
                say(&format!("the box restarts ({status})"));
                tryboot = false;
            }
            Restart::None => {
                say(&format!("the box is off ({status})"));
                return Ok(());
            }
        }
    }
}

/// What one start boots: the partition, whether on trial, and the files it loads.
#[derive(Debug)]
pub(crate) struct Start {
    partition: u32,
    tryboot: bool,
    kernel: Vec<u8>,
    initrd: Vec<u8>,
    cmdline: String,
    said: String,
}

impl Start {
    /// What the firmware says of this start.
    pub(crate) fn said(&self) -> &str {
        &self.said
    }
}

/// The initrd `card` starts with when not on trial, as it is now.
pub fn initrd_now(card: &Path) -> Result<Vec<u8>, String> {
    Ok(chosen(card, false)?.initrd)
}

/// What starts now from `card`: the trial partition when `tryboot` asks and it has a kernel to
/// start, else the normal one.
pub(crate) fn chosen(card: &Path, tryboot: bool) -> Result<Start, String> {
    let partitions = partitions(card)?;
    let selector = partitions.iter().find(|p| p.number == 1).ok_or("the card has no first partition")?;
    let autoboot = open(card, selector)
        .and_then(|mut fat| fat.read("autoboot.txt"))
        .map_err(|e| format!("the selector: {e}"))?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let (normal, trial) = autoboot.as_deref().map(boot_partitions).unwrap_or((1, None));
    if tryboot {
        match trial {
            Some(number) => match load(card, &partitions, number) {
                Ok(mut start) => {
                    start.tryboot = true;
                    start.said = format!("tryboot: starting partition {number} on trial ([tryboot] in autoboot.txt)");
                    return Ok(start);
                }
                Err(e) => {
                    say(&format!("tryboot: partition {number} has nothing to start ({e}); the normal one starts"))
                }
            },
            None => say("tryboot: autoboot.txt names no partition to try; the normal one starts"),
        }
    }
    let mut start =
        load(card, &partitions, normal).map_err(|e| format!("partition {normal} has nothing to start: {e}"))?;
    start.said = format!("starting partition {normal} ([all] in autoboot.txt)");
    Ok(start)
}

/// The normal boot partition `autoboot.txt` names, and the one it tries on a trial boot. Its
/// sections other than `[all]` and `[tryboot]` are read as `[all]` (the box is a Pi 5), but `[none]`.
fn boot_partitions(autoboot: &str) -> (u32, Option<u32>) {
    let (mut normal, mut trial) = (1, None);
    let mut section = "all".to_string();
    for line in autoboot.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_ascii_lowercase();
        } else if let Some(value) = line.strip_prefix("boot_partition=") {
            let Ok(number) = value.trim().parse() else { continue };
            match section.as_str() {
                "tryboot" => trial = Some(number),
                "none" => {}
                _ => normal = number,
            }
        }
    }
    (normal, trial)
}

/// What partition `number` loads, as the firmware: `config.txt`, the kernel and the initrd it
/// names, and `cmdline.txt`. An error when it has no FAT or no kernel.
fn load(card: &Path, partitions: &[layout::Partition], number: u32) -> Result<Start, String> {
    let partition = partitions.iter().find(|p| p.number == number).ok_or("the card has no such partition")?;
    let mut fat = open(card, partition)?;
    let text = |fat: &mut Fat<fs::File>, name: &str| -> Result<String, String> {
        Ok(fat.read(name)?.map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default())
    };
    let config = text(&mut fat, "config.txt")?;
    let (kernel_name, initrd_name) = boot_files(&config);
    let kernel = fat.read(&kernel_name)?.ok_or(format!("no {kernel_name}"))?;
    let initrd = fat.read(&initrd_name)?.ok_or(format!("no {initrd_name}"))?;
    let cmdline = text(&mut fat, "cmdline.txt")?;
    Ok(Start { partition: number, tryboot: false, kernel, initrd, cmdline, said: String::new() })
}

fn partitions(card: &Path) -> Result<Vec<layout::Partition>, String> {
    let mut first = vec![0u8; 34 * 512];
    fs::File::open(card)
        .and_then(|mut file| file.read_exact(&mut first))
        .map_err(|e| format!("{}: {e}", card.display()))?;
    layout::read(&first, Arch::Arm64).map_err(|e| format!("{}: {e}", card.display()))
}

fn open(card: &Path, partition: &layout::Partition) -> Result<Fat<fs::File>, String> {
    let file = fs::File::open(card).map_err(|e| format!("{}: {e}", card.display()))?;
    Fat::open(file, partition.start)
}

/// Writes what `start` loads where QEMU takes it, with the lab's initrd appended and the device
/// tree saying how the box started, and gives QEMU's command line.
pub(crate) fn files(spec: &Spec, start: &Start) -> Result<Vec<String>, String> {
    let write = |name: &str, bytes: &[u8]| -> Result<PathBuf, String> {
        let path = spec.work.join(name);
        fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    };
    let kernel = write("kernel", &start.kernel)?;
    let mut initrd = start.initrd.clone();
    initrd.extend(fs::read(&spec.lab_initrd).map_err(|e| format!("{}: {e}", spec.lab_initrd.display()))?);
    let initrd = write("initrd", &initrd)?;
    let base = fs::read(&spec.device_tree).map_err(|e| format!("{}: {e}", spec.device_tree.display()))?;
    let tryboot = u32::from(start.tryboot).to_be_bytes();
    let partition = start.partition.to_be_bytes();
    let dtb =
        device_tree::with_node(&base, "chosen", "bootloader", &[("tryboot", &tryboot), ("partition", &partition)])
            .map_err(|e| format!("{}: {e}", spec.device_tree.display()))?;
    let dtb = write("started.dtb", &dtb)?;
    let mut argv = spec.qemu.clone();
    argv.extend([
        "-dtb".into(),
        dtb.display().to_string(),
        "-kernel".into(),
        kernel.display().to_string(),
        "-initrd".into(),
        initrd.display().to_string(),
        "-append".into(),
        firmware_cmdline(&start.cmdline),
    ]);
    Ok(argv)
}

/// Pulls again the cables `lab cable` pulled, once the new QEMU answers: each starts with every
/// cable in. Tries for a bounded time.
fn repull(lab: &Lab) {
    let since = Instant::now();
    for port in cables::pulled(lab) {
        loop {
            match cables::box_link(lab, port, false) {
                Ok(()) => {
                    say(&format!("port {port}'s cable is still pulled"));
                    break;
                }
                Err(e) if since.elapsed() > Duration::from_secs(30) => {
                    say(&format!("can't pull port {port}'s cable again: {e}"));
                    break;
                }
                Err(_) => thread::sleep(Duration::from_millis(200)),
            }
        }
    }
}

/// What the serial console logged from `from` bytes on.
fn console_since(log: &Path, from: u64) -> String {
    let mut text = Vec::new();
    if let Ok(mut file) = fs::File::open(log) {
        let _ = file.seek(SeekFrom::Start(from)).and_then(|_| file.read_to_end(&mut text));
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// How a run of the box ended, by what its kernel said last on the console.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Restart {
    /// It restarted asking for a trial boot.
    Trial,
    /// It restarted.
    Normal,
    /// It powered off, or QEMU was stopped.
    None,
}

pub(crate) fn restart(console: &str) -> Restart {
    let last = console.lines().rfind(|line| {
        line.contains("reboot: Restarting system")
            || line.contains("reboot: Power down")
            || line.contains("Rebooting in")
    });
    match last {
        Some(line) if line.contains("with command '0 tryboot'") => Restart::Trial,
        Some(line) if line.contains("reboot: Power down") => Restart::None,
        Some(_) => Restart::Normal,
        None => Restart::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autoboot_txt_names_the_normal_partition_and_the_one_tried() {
        let flashed = "[all]\ntryboot_a_b=1\nboot_partition=2\n[tryboot]\nboot_partition=3\n";
        let committed = "[all]\ntryboot_a_b=1\nboot_partition=3\n[tryboot]\nboot_partition=2\n";

        assert_eq!(boot_partitions(flashed), (2, Some(3)));
        assert_eq!(boot_partitions(committed), (3, Some(2)));
        assert_eq!(boot_partitions("boot_partition=2\n"), (2, None), "no section is [all]");
        assert_eq!(boot_partitions("[none]\nboot_partition=5\n"), (1, None));
    }

    #[test]
    fn a_restart_asking_for_tryboot_makes_the_next_start_a_trial() {
        let tryboot =
            "[  OK  ] Reached target reboot.target\r\n[  101.2] reboot: Restarting system with command '0 tryboot'\r\n";
        let plain = "[  101.2] reboot: Restarting system\r\n";
        let panic = "Kernel panic - not syncing: Attempted to kill init!\r\nRebooting in 15 seconds..\r\n";
        let off = "[  55.0] reboot: Power down\r\n";

        assert_eq!(restart(tryboot), Restart::Trial);
        assert_eq!(restart(plain), Restart::Normal);
        assert_eq!(restart(panic), Restart::Normal);
        assert_eq!(restart(off), Restart::None);
        assert_eq!(restart("login: "), Restart::None, "QEMU stopped from outside");
    }

    #[test]
    fn the_spec_reads_back_as_written() {
        let spec = Spec {
            card: "/s/card.raw".into(),
            lab_initrd: "/s/lab-initrd".into(),
            device_tree: "/s/device-tree.dtb".into(),
            work: "/s".into(),
            serial_log: "/s/box-serial.log".into(),
            lab: Lab { root: "/r".into(), state: "/r/target/lab".into(), run: "/run/lab".into() },
            qemu: vec!["qemu-system-aarch64".into(), "-no-reboot".into()],
        };

        let back = Spec::from_json(&spec.to_json()).unwrap();

        assert_eq!(back.to_json(), spec.to_json());
    }
}
