//! The simulated box's two slots and the upgrade files on its USB sticks (`docs/design/upgrades.md`):
//! what the HAL's `Firmware` tells, and how an upgrade, going back, a trial's end and a restart
//! change them. Pure: the world holds one, and restarts the box when it says so.

use wrenway_fakes::releases::Published;
use wrenway_hal::{FileRefusal, Firmware, OtherSlot, OtherState, UpgradeFile};
use wrenway_upgrade_file::compare;

/// The slots, as the box's upgrade record would hold them.
#[derive(Debug, Clone)]
pub struct Slots {
    /// The version the running slot holds.
    version: String,
    /// The trial under way, if the running version is on one.
    trial: Option<Trial>,
    /// What the other slot holds, when it holds a version.
    other: Option<OtherSlot>,
    /// The upgrade files on the sticks plugged in (`upgrade-stick in`), each with the refusal it was
    /// plugged in with.
    files: Vec<UpgradeFile>,
    /// How many files were plugged in since the simulator started: the next one's id is one more.
    plugged: u32,
    /// The versions the box fell back from or went back from.
    withheld: Vec<String>,
    /// What the next start boots, once an upgrade is written or the owner went back.
    next_boot: Option<NextBoot>,
    /// The version an upgrade writes now.
    writing: Option<String>,
}

/// Why the running version is on trial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trial {
    Upgrade,
    GoingBack,
}

/// What the next start boots into, on trial.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NextBoot {
    /// The version just written into the other slot.
    Upgrade(String),
    /// The other slot's, the previous version.
    GoingBack,
}

impl Slots {
    /// A box running `version`, kept, with nothing in its other slot and no stick plugged in.
    pub fn running(version: &str) -> Self {
        Slots {
            version: version.to_owned(),
            trial: None,
            other: None,
            files: Vec::new(),
            plugged: 0,
            withheld: Vec::new(),
            next_boot: None,
            writing: None,
        }
    }

    /// The firmware as the HAL tells it: upgradeable unless the box runs `live`, and each file
    /// refused as it was plugged in, or as the very build running, or an older one.
    pub fn firmware(&self, live: bool) -> Firmware {
        let files = self.files.iter().map(|file| UpgradeFile { refused: self.refusal(file), ..file.clone() }).collect();
        Firmware {
            upgradeable: !live,
            version: self.version.clone(),
            takes: Published::takes(),
            trial: self.trial.is_some(),
            other: self.other.clone(),
            files,
            withheld: self.withheld.clone(),
        }
    }

    /// Why the box doesn't take `file`; `None` when it does.
    fn refusal(&self, file: &UpgradeFile) -> Option<FileRefusal> {
        file.refused.or_else(|| match compare(&file.version, &self.version) {
            std::cmp::Ordering::Equal => Some(FileRefusal::Running),
            std::cmp::Ordering::Less => Some(FileRefusal::Older),
            std::cmp::Ordering::Greater => None,
        })
    }

    /// A stick holding one upgrade file is plugged in: `name` (`wrenway-<version>-sim.img.zst` unless
    /// given), holding `version`, refused for `refused` whatever its version.
    pub fn plug(&mut self, version: &str, name: Option<String>, refused: Option<FileRefusal>) {
        self.plugged += 1;
        let name = name.unwrap_or_else(|| format!("wrenway-{version}-sim.img.zst"));
        self.files.push(UpgradeFile { id: self.plugged.to_string(), name, version: version.to_owned(), refused });
    }

    /// Every stick holding upgrade files is pulled.
    pub fn unplug(&mut self) {
        self.files.clear();
    }

    /// An upgrade starts, from the stick's file `file`, or from a file the core fetched, which holds
    /// the version `fetched`: refused as the HAL refuses it, otherwise the version it writes.
    pub fn start_upgrade(&mut self, file: &str, fetched: Option<String>, live: bool) -> Result<String, String> {
        if live {
            return Err("not_upgradeable: the box runs live".into());
        }
        if self.trial.is_some() {
            return Err("trial: the running version is on trial".into());
        }
        if self.writing.is_some() {
            return Err("upgrading: an upgrade is being written".into());
        }
        let found = match fetched {
            Some(version) => UpgradeFile { id: file.into(), name: file.into(), version, refused: None },
            None => {
                let on_a_stick = self.files.iter().find(|f| f.id == file);
                on_a_stick.cloned().ok_or(format!("no_such_file: no stick holds {file}"))?
            }
        };
        if let Some(why) = self.refusal(&found) {
            return Err(format!("refused: the box doesn't take {} ({why:?})", found.name));
        }
        self.writing = Some(found.version.clone());
        Ok(found.version)
    }

    /// The upgrade being written is cancelled: the box runs on as it was. Refused while none is.
    pub fn cancel(&mut self) -> Result<(), String> {
        self.writing.take().map(|_| ()).ok_or_else(|| "not_writing: no upgrade is being written".into())
    }

    /// Whether an upgrade is being written.
    pub fn writing(&self) -> bool {
        self.writing.is_some()
    }

    /// The upgrade running is written whole: the next start boots it, on trial. The box restarts.
    pub fn written(&mut self) {
        if let Some(version) = self.writing.take() {
            self.next_boot = Some(NextBoot::Upgrade(version));
        }
    }

    /// The owner goes back: on trial, a restart, which falls back; otherwise the next start boots
    /// the previous version, on trial. Refused with no previous version. Either way the box restarts.
    pub fn go_back(&mut self) -> Result<(), String> {
        if self.trial.is_some() {
            return Ok(());
        }
        match &self.other {
            Some(OtherSlot { state: OtherState::Previous, .. }) => {
                self.next_boot = Some(NextBoot::GoingBack);
                Ok(())
            }
            _ => Err("no_previous: there is no previous version".into()),
        }
    }

    /// The trial ends: passed, the version is kept (the one gone back from is left then); failed,
    /// the box restarts, which falls back. Refused while no trial runs. Gives whether the box
    /// restarts.
    pub fn end_trial(&mut self, passed: bool) -> Result<bool, String> {
        let trial = self.trial.ok_or("no trial runs")?;
        if !passed {
            return Ok(true);
        }
        self.trial = None;
        if trial == Trial::GoingBack
            && let Some(other) = &mut self.other
        {
            other.state = OtherState::Left;
        }
        Ok(false)
    }

    /// The box starts again: into what an upgrade wrote or going back asked for, on trial; or, after
    /// a restart on trial, back on the other slot's version, the one tried failed and withheld.
    pub fn boot(&mut self) {
        self.writing = None;
        match self.next_boot.take() {
            Some(NextBoot::Upgrade(version)) => {
                let before = std::mem::replace(&mut self.version, version.clone());
                self.other = Some(OtherSlot { version: before, state: OtherState::Previous });
                self.withheld.retain(|v| *v != version);
                self.trial = Some(Trial::Upgrade);
            }
            Some(NextBoot::GoingBack) => {
                let Some(previous) = self.other.take() else { return };
                let left = std::mem::replace(&mut self.version, previous.version);
                self.withhold(&left);
                self.other = Some(OtherSlot { version: left, state: OtherState::Previous });
                self.trial = Some(Trial::GoingBack);
            }
            None if self.trial.is_some() => {
                self.trial = None;
                let Some(other) = self.other.take() else { return };
                let tried = std::mem::replace(&mut self.version, other.version);
                self.withhold(&tried);
                self.other = Some(OtherSlot { version: tried, state: OtherState::Failed });
            }
            None => {}
        }
    }

    fn withhold(&mut self, version: &str) {
        if !self.withheld.iter().any(|v| v == version) {
            self.withheld.push(version.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn other(version: &str, state: OtherState) -> Option<OtherSlot> {
        Some(OtherSlot { version: version.into(), state })
    }

    /// A box on 1.1.0 with 1.2.0 plugged in, upgraded to it: on trial now.
    fn on_trial() -> Slots {
        let mut slots = Slots::running("1.1.0");
        slots.plug("1.2.0", None, None);
        assert_eq!(slots.start_upgrade("1", None, false), Ok("1.2.0".into()));
        slots.written();
        slots.boot();
        slots
    }

    #[test]
    fn a_file_is_taken_when_newer_and_refused_as_plugged_in_or_when_older_or_running() {
        let mut slots = Slots::running("1.1.0");
        slots.plug("1.2.0", None, None);
        slots.plug("1.2.0", Some("wrenway-1.2.0-x86-64.img.zst".into()), Some(FileRefusal::AnotherPlatform));
        slots.plug("1.0.0", None, None);
        slots.plug("1.1.0", None, None);

        let refused: Vec<_> = slots.firmware(false).files.iter().map(|f| (f.name.clone(), f.refused)).collect();

        assert_eq!(
            refused,
            [
                ("wrenway-1.2.0-sim.img.zst".into(), None),
                ("wrenway-1.2.0-x86-64.img.zst".into(), Some(FileRefusal::AnotherPlatform)),
                ("wrenway-1.0.0-sim.img.zst".into(), Some(FileRefusal::Older)),
                ("wrenway-1.1.0-sim.img.zst".into(), Some(FileRefusal::Running)),
            ]
        );
        assert_eq!(slots.start_upgrade("2", None, false).map_err(|e| e.starts_with("refused:")), Err(true));
        assert!(!slots.firmware(true).upgradeable, "a live box takes none");
    }

    #[test]
    fn an_upgrade_boots_the_new_version_on_trial_and_a_pass_keeps_it() {
        let mut slots = on_trial();
        let trial = slots.firmware(false);
        assert_eq!(slots.start_upgrade("1", None, false).map_err(|e| e.starts_with("trial:")), Err(true));

        assert_eq!(slots.end_trial(true), Ok(false));

        assert_eq!((trial.version.as_str(), trial.trial), ("1.2.0", true));
        assert_eq!(trial.other, other("1.1.0", OtherState::Previous));
        let kept = slots.firmware(false);
        assert_eq!((kept.version.as_str(), kept.trial), ("1.2.0", false));
        assert_eq!(kept.other, other("1.1.0", OtherState::Previous), "the owner may go back to it");
    }

    #[test]
    fn a_restart_on_trial_falls_back_and_withholds_the_version_tried() {
        let mut slots = on_trial();

        assert_eq!(slots.end_trial(false), Ok(true), "the box restarts");
        slots.boot();

        let fell_back = slots.firmware(false);
        assert_eq!((fell_back.version.as_str(), fell_back.trial), ("1.1.0", false));
        assert_eq!(fell_back.other, other("1.2.0", OtherState::Failed));
        assert_eq!(fell_back.withheld, ["1.2.0"]);
    }

    #[test]
    fn going_back_from_a_kept_version_boots_the_previous_on_trial_and_leaves_the_newer_once_kept() {
        let mut slots = on_trial();
        slots.end_trial(true).unwrap();

        slots.go_back().unwrap();
        slots.boot();
        let trial = slots.firmware(false);
        slots.end_trial(true).unwrap();

        assert_eq!((trial.version.as_str(), trial.trial), ("1.1.0", true));
        assert_eq!(trial.withheld, ["1.2.0"], "withheld at once");
        let kept = slots.firmware(false);
        assert_eq!((kept.version.as_str(), kept.trial), ("1.1.0", false));
        assert_eq!(kept.other, other("1.2.0", OtherState::Left));
        assert_eq!(slots.go_back().map_err(|e| e.starts_with("no_previous:")), Err(true));
    }

    #[test]
    fn going_back_on_trial_is_a_restart_that_falls_back() {
        let mut slots = on_trial();

        slots.go_back().unwrap();
        slots.boot();

        assert_eq!(slots.firmware(false).other, other("1.2.0", OtherState::Failed));
    }

    #[test]
    fn a_fetched_file_is_taken_by_the_version_it_holds() {
        let mut slots = Slots::running("1.1.0-nightly.3");

        let older = slots.start_upgrade("/cache/older", Some("1.1.0-nightly.2".into()), false);
        let newer = slots.start_upgrade("/cache/newer", Some("1.1.0-nightly.10".into()), false);

        assert_eq!(older.map_err(|e| e.starts_with("refused:")), Err(true));
        assert_eq!(newer, Ok("1.1.0-nightly.10".into()));
    }
}
