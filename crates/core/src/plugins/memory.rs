//! How the memory the plugins may use together, which the HAL tells, is shared among those installed. Each
//! has what its version says it takes in ordinary use; one that doesn't fit beside the others doesn't run,
//! and isn't fetched. Pure.

use std::collections::BTreeMap;

use wrenway_plugin_file::{ListedVersion, Platform};

use super::{Live, Offer};
use crate::{
    refusal::Refusal,
    state::{PluginId, PluginVersion},
    store::KeptPlugin,
};

/// What each installed plugin has of the memory, or lacks, in MiB.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shares {
    /// What no plugin has; `None` when the HAL can't tell, and then every plugin fits.
    left: Option<u32>,
    has: BTreeMap<PluginId, u32>,
    lacks: BTreeMap<PluginId, u32>,
}

impl Shares {
    /// How much more plugin `id` needs, one that is installed and doesn't fit.
    pub fn lacks(&self, id: &PluginId) -> Option<u32> {
        self.lacks.get(id).copied()
    }

    /// Whether plugin `id`, installed or not, fits at `usual_mib`, the others having what they have. One that
    /// doesn't fit as it is isn't updated either.
    pub fn fits(&self, id: &PluginId, usual_mib: u32) -> Result<(), Refusal> {
        if let Some(lacks) = self.lacks(id) {
            return Err(no_memory(lacks));
        }
        let Some(left) = self.left else { return Ok(()) };
        match usual_mib.saturating_sub(left + self.has.get(id).unwrap_or(&0)) {
            0 => Ok(()),
            lacks => Err(no_memory(lacks)),
        }
    }
}

/// Refuses a plugin that needs `mib` MiB more memory than there is for it.
pub fn no_memory(mib: u32) -> Refusal {
    Refusal::conflict("no_memory", format!("Needs {mib} MB more memory."))
}

impl Live {
    /// Shares the memory among `installed`. Those that run come first, so nothing stops for another; then
    /// those whose files are here; then the rest, in the order of their ids.
    pub fn shares<'a>(
        &self,
        installed: impl IntoIterator<Item = &'a PluginId>,
        kept: &BTreeMap<PluginId, KeptPlugin>,
    ) -> Shares {
        let mut shares = Shares { left: self.told.as_ref().and_then(|told| told.memory_mib), ..Shares::default() };
        let mut installed: Vec<&PluginId> = installed.into_iter().collect();
        installed.sort_by_key(|id| {
            // Between two versions of an update neither runs, but the HAL was handed one.
            let runs = self.running(id).is_some() || self.handed_version(id).is_some();
            (!runs, self.on_disk(id).is_empty(), *id)
        });
        for id in installed {
            let Some(left) = &mut shares.left else { break };
            let usual = self.usual_mib(id, kept.get(id));
            match usual.checked_sub(*left).filter(|lacks| *lacks > 0) {
                Some(lacks) => drop(shares.lacks.insert(id.clone(), lacks)),
                None => {
                    *left -= usual;
                    shares.has.insert(id.clone(), usual);
                }
            }
        }
        shares
    }

    /// The memory plugin `id` is to have: what the version here takes, or the one it is updated to if that is
    /// more, or else the one on offer. None while the router knows no version of it.
    fn usual_mib(&self, id: &PluginId, kept: Option<&KeptPlugin>) -> u32 {
        let here = self.preferred(id, kept).and_then(|version| self.usual_of(id, &version));
        let update = self.updates.get(id).and_then(|update| self.usual_of(id, &update.version));
        here.max(update).unwrap_or_else(|| match self.offer(id, kept) {
            Offer::Version(listed) => listed.needs.memory().usual_mib,
            _ => 0,
        })
    }

    /// The memory `version` of plugin `id` takes in ordinary use, as its files here or the index say.
    pub fn usual_of(&self, id: &PluginId, version: &PluginVersion) -> Option<u32> {
        let on_disk = self.on_disk(id).into_iter().find(|(here, _)| here == version);
        let needs = match on_disk {
            Some((_, on_disk)) => super::needs_of(on_disk)?,
            None => self.listed(id, version)?.needs.clone(),
        };
        Some(needs.memory().usual_mib)
    }

    fn listed(&self, id: &PluginId, version: &PluginVersion) -> Option<&ListedVersion> {
        let listed = self.index.as_ref()?.plugin(id)?;
        listed.for_box(Platform::here(), &self.hardware).find(|listed| listed.version == *version)
    }
}

#[cfg(test)]
mod tests {
    use wrenway_hal::{PluginActivity, PluginOnDisk, PluginState, PluginStates, Plugins};
    use wrenway_plugin_file::{Memory, Needs};

    use super::*;
    use crate::plugins::{
        Update,
        tests::{id, index, listed, on_disk, told, version},
    };

    fn needs(usual_mib: u32) -> Needs {
        Memory { usual_mib, most_mib: 256 }.into()
    }

    /// A plugin's versions on the disk, each with the memory it takes, and the one that runs.
    fn plugin(name: &str, versions: &[(&str, u32)], running: Option<&str>) -> PluginState {
        let on_disk = |(text, usual): &(&str, u32)| PluginOnDisk {
            needs: serde_json::to_value(needs(*usual)).unwrap(),
            ..on_disk(text)
        };
        let example = told(&[], running, PluginActivity::Stopped).plugins.remove(0);
        PluginState { id: name.into(), on_disk: versions.iter().map(on_disk).collect(), ..example }
    }

    fn live(memory_mib: u32, plugins: Vec<PluginState>) -> Live {
        let mut live = Live::default();
        live.hears(PluginStates { memory_mib: Some(memory_mib), plugins, ..PluginStates::default() });
        live
    }

    fn shares(live: &Live, installed: &[&str]) -> Shares {
        let installed: Vec<PluginId> = installed.iter().map(|name| id(name)).collect();
        live.shares(&installed, &BTreeMap::new())
    }

    fn lacks(shares: &Shares, name: &str) -> Option<u32> {
        shares.lacks(&id(name))
    }

    #[test]
    fn one_that_doesnt_fit_beside_the_others_lacks_the_rest() {
        let live = live(100, vec![]);
        let shares = shares(&live, &[]);
        assert!(shares.fits(&id("example"), 100).is_ok());
        assert_eq!(shares.fits(&id("example"), 140).unwrap_err().message(), "Needs 40 MB more memory.");
    }

    #[test]
    fn those_that_run_come_first_then_those_that_are_here() {
        let there = |running| {
            let (a, b) = (plugin("aa", &[("1.0.0", 60)], None), plugin("bb", &[("1.0.0", 60)], running));
            live(100, vec![a, b])
        };
        let runs = shares(&there(Some("1.0.0")), &["aa", "bb"]);
        assert_eq!((lacks(&runs, "aa"), lacks(&runs, "bb")), (Some(20), None));
        let stopped = shares(&there(None), &["aa", "bb"]);
        assert_eq!((lacks(&stopped, "aa"), lacks(&stopped, "bb")), (None, Some(20)));

        // One without files comes last, though its name comes first.
        let mut live = live(100, vec![plugin("zz", &[("1.0.0", 60)], None)]);
        live.index = index(vec![ListedVersion { needs: needs(60), ..listed("1.0.0", 2) }]);
        let shares = shares(&live, &["example", "zz"]);
        assert_eq!((lacks(&shares, "example"), lacks(&shares, "zz")), (Some(20), None));
    }

    #[test]
    fn one_that_is_removed_makes_room() {
        let live = live(100, vec![plugin("aa", &[("1.0.0", 60)], Some("1.0.0"))]);
        assert!(shares(&live, &["aa"]).fits(&id("example"), 60).is_err());
        assert!(shares(&live, &[]).fits(&id("example"), 60).is_ok());
    }

    #[test]
    fn an_update_has_the_memory_of_the_larger_version_until_it_is_over() {
        let mut live = live(100, vec![plugin("example", &[("1.0.0", 40)], Some("1.0.0"))]);
        live.index = index(vec![ListedVersion { needs: needs(70), ..listed("1.1.0", 2) }]);
        let room = |live: &Live| shares(live, &["example"]).fits(&id("another"), 60).is_ok();
        assert!(room(&live));
        assert!(shares(&live, &["example"]).fits(&id("example"), 100).is_ok(), "its own counts for its update");
        assert!(shares(&live, &["example"]).fits(&id("example"), 101).is_err());
        let small = PluginStates { memory_mib: Some(30), ..live.told.clone().unwrap() };
        live.hears(small);
        assert!(shares(&live, &["example"]).fits(&id("example"), 20).is_err(), "it doesn't run, so it stays as it is");
        live.told.as_mut().unwrap().memory_mib = Some(100);
        live.updates.insert(id("example"), Update::to(version("1.1.0")));
        assert!(!room(&live));
    }

    #[test]
    fn between_two_versions_of_an_update_nothing_takes_its_memory() {
        let two = |running| vec![plugin("aa", &[("1.0.0", 60)], None), plugin("bb", &[("1.0.0", 60)], running)];
        let mut live = live(100, two(Some("1.0.0")));
        let run = wrenway_hal::PluginRun { id: "bb".into(), version: "1.1.0".into(), file: None };
        live.handed = Some(Plugins { serial: 1, run: vec![run], erase: vec![] });
        live.hears(PluginStates { memory_mib: Some(100), plugins: two(None), ..PluginStates::default() });
        let shares = shares(&live, &["aa", "bb"]);
        assert_eq!((lacks(&shares, "aa"), lacks(&shares, "bb")), (Some(20), None));
    }

    #[test]
    fn with_a_hal_that_cant_tell_all_fit_and_one_nobody_knows_takes_nothing() {
        let mut live = live(100, vec![plugin("aa", &[("1.0.0", 60)], None), plugin("bb", &[("1.0.0", 60)], None)]);
        assert_eq!(shares(&live, &["unknown"]).left, Some(100));
        live.told.as_mut().unwrap().memory_mib = None;
        let shares = shares(&live, &["aa", "bb"]);
        assert_eq!((lacks(&shares, "aa"), lacks(&shares, "bb")), (None, None));
        assert!(shares.fits(&id("example"), u32::MAX).is_ok());
    }

    #[test]
    fn a_plugin_listed_for_other_hardware_isnt_what_is_on_offer() {
        let mut live = live(100, vec![]);
        let pi: Needs = serde_json::from_value(serde_json::json!({ "hardware": ["raspberry-pi"] })).unwrap();
        live.index = index(vec![ListedVersion { needs: pi, ..listed("1.0.0", 2) }]);
        assert_eq!(live.offer(&id("example"), None), Offer::OtherHardware);
        live.hears(PluginStates { hardware: vec!["raspberry-pi".into()], ..PluginStates::default() });
        assert!(matches!(live.offer(&id("example"), None), Offer::Version(_)));
        live.hal_gone();
        assert!(matches!(live.offer(&id("example"), None), Offer::Version(_)), "the box is what it was");
    }
}
