//! Plugins, apart from the engine that runs them (`docs/design/plugins.md`):
//! - [`source`]: where the plugin index and the plugin files come from, over HTTPS or in a folder;
//! - [`memory`]: which of them fit in the router's memory together (pure);
//! - [`reconcile`]: what the HAL should be handed, from what the owner wants, what is on the disk and
//!   what is going on (pure), and how a trial ends (pure).
//!
//! Here is what the core knows of plugins since it started ([`Live`]), in memory only. What must
//! outlive it is in the store: the plugins the owner wants ([`crate::state::State::plugins`]) and the
//! little that is no setting ([`crate::store::KeptPlugin`]). So whatever stops the core, it starts again
//! from what is wanted and what is on the disk.

pub mod memory;
pub mod reconcile;
pub mod source;

use std::{collections::BTreeMap, path::PathBuf, sync::Arc, time::Duration};

use tokio::time::Instant;
use wrenway_hal::{PluginActivity, PluginOnDisk, PluginRefusal, PluginState, PluginStates, Plugins as Area};
use wrenway_plugin::{INTERFACES, Status};
use wrenway_plugin_file::{
    Index, ListedVersion, Needs, Platform, file_name,
    settings::{Kind, Setting},
};

use memory::Shares;
pub use source::{DEFAULT_SOURCE, Source};

use crate::{
    name_lists::{Kept, ListId, Made},
    refusal::Refusal,
    resources::PluginUndoneWhy,
    state::{Plugin, PluginId, PluginSpecPatch, PluginVersion, State},
    store::KeptPlugin,
};

/// Plugins are stopped with less than this free on their disk (`docs/design/plugins.md`), and nothing
/// is fetched that would leave less.
pub const LEAST_FREE: u64 = 64 * 1024 * 1024;

/// Once stopped for the room, they start again only with this much more, so that a plugin that fills
/// the disk doesn't start and stop at the edge.
const FREE_AGAIN: u64 = LEAST_FREE + 16 * 1024 * 1024;

/// How often, and for how long, the core does what it does for plugins. Tests have it all go faster.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// How often a plugin is asked how it is.
    pub ask_every: Duration,
    /// How often in the half minute after it started or its settings changed, and while it is on trial.
    pub ask_eagerly: Duration,
    /// How long a new version is on trial.
    pub trial: Duration,
    /// How long the box has to run a new version once its file is here: it unpacks and checks it first,
    /// after whatever else it is at. An update that takes longer is given up.
    pub starts_within: Duration,
    /// A download that brings no more than a trickle for this long is given up, and so is one that takes
    /// longer than this and its size allow ([`source`]).
    pub stalled: Duration,
    /// How long after a failure it is tried again: twice as long each time, up to the second.
    pub again: (Duration, Duration),
    /// How often the index is asked for while any plugin is installed.
    pub index_every: Duration,
}

impl Timing {
    pub const REAL: Timing = Timing {
        ask_every: Duration::from_secs(10),
        ask_eagerly: Duration::from_secs(2),
        trial: Duration::from_secs(60),
        starts_within: Duration::from_secs(5 * 60),
        stalled: Duration::from_secs(60),
        again: (Duration::from_secs(60), Duration::from_secs(3600)),
        index_every: Duration::from_secs(24 * 3600),
    };
}

/// Whether the core has the plugin index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Offers {
    /// Nobody asked for it since the router started: a router without plugins doesn't by itself.
    #[default]
    Unasked,
    /// It is being fetched.
    Checking,
    /// The router has it: what is on offer is as it said when it was last fetched.
    Known,
    /// It couldn't be fetched the last time. What is on offer, if anything, is as before, here and below.
    Unreachable,
    /// What came the last time isn't to be used: it isn't signed as it should be, say, or is an old one.
    Unusable,
    /// The list is of a format that only a newer Wrenway reads.
    NeedsNewerWrenway,
}

/// What the core knows of plugins since it started.
#[derive(Debug, Clone, Default)]
pub struct Live {
    /// The newest index accepted since the core started. Only this one says that a plugin is no longer
    /// on offer: a router that can't reach it knows nothing of that.
    pub index: Option<Arc<Index>>,
    pub offers: Offers,
    /// When that index was last fetched.
    pub index_came: Option<Instant>,
    /// Whether an owner waits for it to be fetched now.
    pub index_asked: bool,
    /// When it is asked for again, after it couldn't be fetched.
    pub index_later: Option<Later>,
    /// The HAL's latest report; `None` while no HAL that has reported any is connected.
    pub told: Option<PluginStates>,
    /// What the box is ([`PluginStates::hardware`]), as the last HAL that reported said: the next one says
    /// the same.
    pub hardware: Vec<String>,
    /// The area the HAL that is connected was last handed.
    pub handed: Option<Area>,
    /// Whether Wrenway itself is on trial, as the HAL says; `None` until it was asked.
    pub wrenway_on_trial: Option<bool>,
    /// Whether the plugins are stopped, since their disk is full.
    pub full: bool,
    /// The updates the owner asked for, until each passed its trial or failed.
    pub updates: BTreeMap<PluginId, Update>,
    /// The file being fetched, and those fetched that the HAL hasn't unpacked yet.
    pub fetches: BTreeMap<PluginId, Fetch>,
    /// The version of each plugin whose file couldn't be used. It isn't fetched again until another
    /// index comes, or the owner asks for the update again. In memory alone: the file may have been
    /// damaged on its way, and the next be whole.
    pub refused: BTreeMap<PluginId, PluginVersion>,
    /// The last update of each plugin that ended before its version ever ran, until it is asked for again.
    pub undone: BTreeMap<PluginId, Undone>,
    /// What went wrong and is tried again later.
    pub later: BTreeMap<PluginId, Later>,
    /// What each plugin that runs last said of itself.
    pub answers: BTreeMap<PluginId, Answer>,
    /// The lists of names the router has, for the filters of plugins (#383).
    pub lists: BTreeMap<ListId, Kept>,
    /// The lists that couldn't be had the last time. The one before, if there was one, holds meanwhile.
    pub lists_later: BTreeMap<ListId, Later>,
    /// Whether newer lists are being fetched, some of which came: they are handed over together.
    pub lists_renewing: bool,
    /// What the HAL that is connected last took of each plugin's filter.
    pub filters_taken: BTreeMap<PluginId, Made>,
    /// When the HAL is handed the name filters again, which it couldn't take.
    pub filters_later: Option<Later>,
}

/// An update under way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub version: PluginVersion,
    /// When the new version was here first, its file or what was unpacked of it: from then on the box has
    /// [`Timing::starts_within`] to run it.
    pub here: Option<Instant>,
    /// When the new version began to run: its trial goes on from then.
    pub since: Option<Instant>,
    /// How much of its trial is over, in percent.
    pub tried: u32,
}

impl Update {
    pub fn to(version: PluginVersion) -> Self {
        Update { version, here: None, since: None, tried: 0 }
    }
}

/// An update that ended before its version ever ran. The version before runs on, and this one stays on offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub version: PluginVersion,
    pub why: PluginUndoneWhy,
}

/// A plugin file on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetch {
    pub version: PluginVersion,
    /// How much of it is here, in percent.
    pub percent: u32,
    /// The file, once it is here whole and its signature stands.
    pub file: Option<PathBuf>,
    /// The room on the disk it still takes, in bytes: the file, until it is here, and what it unpacks to.
    pub takes: u64,
}

impl Fetch {
    /// `listed`, of which nothing is here yet.
    pub fn of(listed: &ListedVersion) -> Self {
        Fetch { version: listed.version.clone(), percent: 0, file: None, takes: listed.size + listed.unpacked }
    }

    /// `listed`, whose whole file is at `file`.
    pub fn here(listed: &ListedVersion, file: PathBuf) -> Self {
        Fetch { version: listed.version.clone(), percent: 100, file: Some(file), takes: listed.unpacked }
    }
}

/// Something that is tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Later {
    pub why: Trouble,
    pub at: Instant,
    /// How long it waited this time.
    pub waited: Duration,
    /// The number of the area in which the HAL failed at it, when it did.
    pub area: Option<u64>,
}

impl Later {
    /// The next try after a failure at `now`: `before` is the one that just failed too.
    pub fn after(before: Option<&Later>, why: Trouble, now: Instant, again: (Duration, Duration)) -> Later {
        let waited = before.map_or(again.0, |l| (l.waited * 2).min(again.1));
        Later { why, at: now + waited, waited, area: None }
    }
}

/// Why something is tried again later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// It couldn't be fetched.
    Internet,
    /// There is no room for it on the disk.
    Room,
    /// The HAL failed at it.
    Failed,
}

/// What a plugin said the last time it was asked, or that it didn't answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The version asked.
    pub version: PluginVersion,
    pub said: Option<Status>,
}

/// What the index offers of a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer<'a> {
    /// No index came since the core started.
    Unknown,
    /// It isn't in the index, or no longer made.
    Withdrawn,
    /// It is in the index, and every version is for another processor or other hardware than this router's.
    OtherHardware,
    /// Every version for this router speaks an interface, or needs something, that this Wrenway doesn't know.
    TooNew,
    /// This version, the newest that fits, but for one whose trial failed here while there is another.
    Version(&'a ListedVersion),
}

impl Live {
    /// What the index offers of plugin `id`.
    pub fn offer(&self, id: &PluginId, kept: Option<&KeptPlugin>) -> Offer<'_> {
        let Some(index) = &self.index else { return Offer::Unknown };
        let Some(listed) = index.plugin(id).filter(|listed| !listed.versions.is_empty()) else {
            return Offer::Withdrawn;
        };
        let here = Platform::here();
        if listed.for_box(here, &self.hardware).next().is_none() {
            return Offer::OtherHardware;
        }
        let failed = kept.and_then(|k| k.failed.as_ref());
        listed.newest(here, &self.hardware, INTERFACES, failed).map_or(Offer::TooNew, Offer::Version)
    }

    /// Whether the index says that `version` of plugin `id` was withdrawn, though another may be on offer.
    pub fn is_withdrawn(&self, id: &PluginId, version: &PluginVersion) -> bool {
        let listed = self.index.as_ref().and_then(|index| index.plugin(id));
        listed.is_some_and(|listed| listed.withdrawn.contains(&file_name(id, version, Platform::here())))
    }

    /// What the HAL last told of plugin `id`.
    pub fn told_of(&self, id: &PluginId) -> Option<&PluginState> {
        self.told.as_ref()?.plugins.iter().find(|p| p.id == id.as_str())
    }

    /// Whether the HAL's report is about the area it was last handed: only then does it say what came of
    /// it.
    pub fn told_of_this_area(&self) -> bool {
        let handed = self.handed.as_ref().map(|area| area.serial);
        handed.is_some() && self.told.as_ref().and_then(|told| told.serial) == handed
    }

    /// Why the HAL doesn't run plugin `id` as it was last handed it, if it refused it.
    pub fn refusal(&self, id: &PluginId) -> Option<PluginRefusal> {
        let told = self.told_of(id).filter(|p| p.state == PluginActivity::Refused)?;
        self.told_of_this_area().then_some(told.reason.unwrap_or(PluginRefusal::Failed))
    }

    /// The version of plugin `id` that runs, or is being started again.
    pub fn running(&self, id: &PluginId) -> Option<PluginVersion> {
        self.told_of(id)?.running.as_ref()?.parse().ok()
    }

    /// The versions of plugin `id` on the disk that can run here: they speak an interface this core knows, and
    /// need nothing that it doesn't, nor other hardware.
    pub fn on_disk(&self, id: &PluginId) -> Vec<(PluginVersion, &PluginOnDisk)> {
        let all = self.told_of(id).map(|p| p.on_disk.as_slice()).unwrap_or_default();
        let fits = |needs: Needs| needs.are_known() && needs.is_for(&self.hardware);
        let known = all.iter().filter(|v| INTERFACES.contains(&v.interface) && needs_of(v).is_some_and(fits));
        known.filter_map(|v| Some((v.version.parse().ok()?, v))).collect()
    }

    /// The version of plugin `id` that is to run, of those on the disk: the one last known to work here,
    /// or else the newest, but for one whose trial failed while there is another.
    pub fn preferred(&self, id: &PluginId, kept: Option<&KeptPlugin>) -> Option<PluginVersion> {
        let on_disk: Vec<PluginVersion> = self.on_disk(id).into_iter().map(|(version, _)| version).collect();
        let kept = kept.cloned().unwrap_or_default();
        if let Some(version) = kept.version.filter(|v| on_disk.contains(v)) {
            return Some(version);
        }
        let failed = |v: &&PluginVersion| Some(*v) == kept.failed.as_ref();
        on_disk.iter().filter(|v| !failed(v)).max().or(on_disk.iter().max()).cloned()
    }

    /// The newer version of plugin `id` that the owner may update to from `version`: the newest that
    /// fits, unless its trial failed, or that of one newer still.
    pub fn newer(&self, id: &PluginId, version: &PluginVersion, kept: Option<&KeptPlugin>) -> Option<&ListedVersion> {
        let Offer::Version(listed) = self.offer(id, kept) else { return None };
        let failed = kept.and_then(|k| k.failed.as_ref());
        (listed.version > *version && failed.is_none_or(|failed| listed.version > *failed)).then_some(listed)
    }

    /// How many bytes more must be free for there to be room for `listed`: for its file, and what it
    /// unpacks to beside it, once every other file on its way or waiting for the HAL has taken its own.
    /// 0 when a HAL can't tell the space: it finds out itself.
    pub fn lacks_room(&self, listed: &ListedVersion) -> u64 {
        let free = self.told.as_ref().and_then(|told| told.free_bytes);
        let promised: u64 = self.fetches.values().map(|fetch| fetch.takes).sum();
        let needed = LEAST_FREE + promised + listed.size + listed.unpacked;
        // Stopped for the room, no plugin is fetched before they start again.
        let needed = if self.full { needed.max(FREE_AGAIN) } else { needed };
        free.map_or(0, |free| needed.saturating_sub(free))
    }

    /// The HAL reported: what it says of the plugins now, and whether their disk is full.
    pub fn hears(&mut self, told: PluginStates) {
        self.full = match told.free_bytes {
            Some(free) if self.full => free < FREE_AGAIN,
            Some(free) => free < LEAST_FREE,
            None => false,
        };
        self.hardware.clone_from(&told.hardware);
        self.told = Some(told);
    }

    /// The HAL went away: what it said, and what it was handed, is of no use for the next.
    pub fn hal_gone(&mut self) {
        self.told = None;
        self.handed = None;
        self.wrenway_on_trial = None;
        self.filters_taken.clear();
        self.filters_later = None;
        self.answers.clear();
        for update in self.updates.values_mut() {
            // The next one has no more time to run it.
            *update = Update { here: update.here, ..Update::to(update.version.clone()) };
        }
    }

    /// Has the update of plugin `id` go to the newest version there is now, which is what the owner asked
    /// for: another index may have come since. It ends when none is newer, or that one doesn't fit in the
    /// memory, of which each plugin has its `shares`. Whether that changed it.
    pub fn update_to_newest(&mut self, id: &PluginId, kept: Option<&KeptPlugin>, shares: &Shares) -> bool {
        let Some(update) = self.updates.get(id) else { return false };
        let newest = self.preferred(id, kept).and_then(|here| self.newer(id, &here, kept));
        let newest = newest.filter(|listed| shares.fits(id, listed.needs.memory().usual_mib).is_ok());
        let newest = newest.map(|listed| listed.version.clone());
        if newest.as_ref() == Some(&update.version) {
            return false;
        }
        tracing::info!(
            "plugin {id} is updated to {}, not {}: the index changed",
            newest.as_ref().map_or("nothing", |v| v.as_str()),
            update.version
        );
        match newest {
            Some(version) => drop(self.updates.insert(id.clone(), Update::to(version))),
            None => drop(self.updates.remove(id)),
        }
        true
    }

    /// The update of plugin `id` ends for `why`, if one is under way: its version never ran, so it stays on
    /// offer, and the one before runs on. Whether there was one.
    pub fn undo_update(&mut self, id: &PluginId, why: PluginUndoneWhy) -> bool {
        let Some(Update { version, .. }) = self.updates.remove(id) else { return false };
        self.undone.insert(id.clone(), Undone { version, why });
        true
    }

    /// Whether `listed`, of plugin `id`, may be installed or updated to now: Wrenway isn't on trial, and there
    /// is memory for it, of which each plugin has its `shares`, and room on the disk.
    pub fn may_take(&self, id: &PluginId, listed: &ListedVersion, shares: &Shares) -> Result<(), Refusal> {
        self.wrenway_settled()?;
        shares.fits(id, listed.needs.memory().usual_mib)?;
        match self.lacks_room(listed).div_ceil(1024 * 1024) {
            0 => Ok(()),
            mib => Err(Refusal::conflict("no_room", format!("Needs {mib} MB more disk."))),
        }
    }

    /// Whether plugin `id` may be installed at `version`, whose files are here.
    pub fn may_run(&self, id: &PluginId, version: &PluginVersion, shares: &Shares) -> Result<(), Refusal> {
        self.wrenway_settled()?;
        shares.fits(id, self.usual_of(id, version).unwrap_or(0))
    }

    /// Refuses whatever changes a plugin's files while Wrenway itself is on trial.
    pub fn wrenway_settled(&self) -> Result<(), Refusal> {
        match self.wrenway_on_trial {
            Some(true) => Err(Refusal::conflict(
                "on_trial",
                "The router just started a new version of Wrenway. Try again in a few minutes.",
            )),
            _ => Ok(()),
        }
    }

    /// Whatever was going on with plugin `id` is over: it is removed, or no longer in the configuration.
    pub fn drop_plugin(&mut self, id: &PluginId) {
        self.updates.remove(id);
        self.fetches.remove(id);
        self.refused.remove(id);
        self.undone.remove(id);
        self.later.remove(id);
        self.answers.remove(id);
    }
}

/// What a version on the disk needs, as the HAL told it. The HAL took it from a signed manifest, so one that
/// doesn't read is a later HAL's.
fn needs_of(on_disk: &PluginOnDisk) -> Option<Needs> {
    match &on_disk.needs {
        serde_json::Value::Null => Some(Needs::default()),
        needs => serde_json::from_value(needs.clone()).ok(),
    }
}

/// What a change to the plugins is worked out on, besides the state.
#[derive(Debug, Clone, Default)]
pub struct Known {
    pub kept: BTreeMap<PluginId, KeptPlugin>,
    pub live: Live,
    /// Why the router takes no plugins at all, if it doesn't.
    pub none: Option<NoPlugins>,
}

/// Why a router takes no plugins at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoPlugins {
    /// It runs live, from the install stick.
    Live,
    /// Its box runs none (`Handshake::plugins`): it is too small for them.
    SmallBox,
}

impl NoPlugins {
    pub fn refusal(self) -> Refusal {
        match self {
            NoPlugins::Live => Refusal::conflict("live", "Install Wrenway on the router's own disk first."),
            NoPlugins::SmallBox => Refusal::conflict("no_plugins", "This router takes no plugins."),
        }
    }
}

impl Known {
    /// Whether plugin `id`, which isn't installed, may be: the router is activated and takes plugins,
    /// Wrenway isn't on trial, and the plugin is on offer in a version for this router, with memory and room
    /// for it.
    pub fn may_install(&self, state: &State, id: &PluginId) -> Result<(), Refusal> {
        if !state.activated {
            return Err(Refusal::conflict("not_activated", "Finish setting up the router first."));
        }
        if let Some(why) = self.none {
            return Err(why.refusal());
        }
        self.live.wrenway_settled()?;
        match self.live.offer(id, self.kept.get(id)) {
            Offer::Unknown => Err(Refusal::conflict("no_list", "The list of plugins couldn't be fetched yet.")),
            Offer::Withdrawn | Offer::OtherHardware => Err(crate::state::no_plugin(id.as_str())),
            Offer::TooNew => Err(Refusal::conflict("needs_newer_wrenway", "Upgrade Wrenway first.")),
            Offer::Version(listed) => match self.live.preferred(id, self.kept.get(id)) {
                Some(version) => self.live.may_run(id, &version, &self.shares(state)),
                None => self.live.may_take(id, listed, &self.shares(state)),
            },
        }
    }

    /// The version the owner may update plugin `id` to, one that is installed; `None` when an update is
    /// under way already.
    pub fn may_update(&self, state: &State, id: &PluginId) -> Result<Option<PluginVersion>, Refusal> {
        if !state.plugins.contains_key(id) {
            return Err(match self.live.offer(id, self.kept.get(id)) {
                Offer::Unknown | Offer::Withdrawn | Offer::OtherHardware => crate::state::no_plugin(id.as_str()),
                _ => Refusal::conflict("not_installed", "The plugin isn't installed."),
            });
        }
        if self.live.updates.contains_key(id) {
            return Ok(None);
        }
        self.live.wrenway_settled()?;
        let kept = self.kept.get(id);
        let here = self.live.preferred(id, kept);
        let newer = here.and_then(|here| self.live.newer(id, &here, kept));
        let newer = newer.ok_or_else(|| Refusal::conflict("no_update", "There is no newer version."))?;
        self.live.may_take(id, newer, &self.shares(state))?;
        Ok(Some(newer.version.clone()))
    }

    /// What each plugin installed in `state` has of the memory.
    fn shares(&self, state: &State) -> Shares {
        self.live.shares(state.plugins.keys(), &self.kept)
    }
}

/// `current`, the plugin `named` so in `state`, with the settings `patch` changes, and the label of each one
/// changed. Only the settings its version here has `declared` can be set, each to a value of its kind; what
/// another version declared stays as it is.
pub fn with_settings(
    state: &State,
    current: &Plugin,
    named: &str,
    declared: &[Setting],
    patch: &PluginSpecPatch,
) -> Result<(Plugin, Vec<String>), Refusal> {
    let mut plugin = current.clone();
    let mut changed = Vec::new();
    for (name, value) in &patch.settings {
        let setting = declared
            .iter()
            .find(|setting| setting.name == *name)
            .ok_or_else(|| Refusal::invalid("no_such_setting", format!("\"{named}\" has no setting {name}.")))?;
        let Some(value) = value else {
            if plugin.settings.remove(name).is_some() {
                changed.push(setting.label.clone());
            }
            continue;
        };
        setting.check(value).map_err(|why| Refusal::invalid("invalid_setting", format!("{why}.")))?;
        if setting.kind == Kind::Groups {
            let groups = state.group_ids();
            let ids = value.as_array().into_iter().flatten().filter_map(serde_json::Value::as_str);
            if let Some(id) = ids.into_iter().find(|id| !groups.iter().any(|group| group.0 == *id)) {
                return Err(Refusal::invalid("no_such_group", format!("There is no access group {id}.")));
            }
        }
        // One left at its default stays unset, so that it follows the default of the next version.
        if plugin.settings.get(name).unwrap_or(&setting.default) != value {
            plugin.settings.insert(name.clone(), value.clone());
            changed.push(setting.label.clone());
        }
    }
    Ok((plugin, changed))
}

#[cfg(test)]
pub(crate) mod tests {
    use wrenway_plugin_file::Listed;

    use super::*;

    pub(crate) fn id(text: &str) -> PluginId {
        text.parse().unwrap()
    }

    pub(crate) fn version(text: &str) -> PluginVersion {
        text.parse().unwrap()
    }

    /// The example plugin at `text`, speaking `interface`, for the platform here.
    pub(crate) fn listed(text: &str, interface: u32) -> ListedVersion {
        let platform = Platform::here();
        ListedVersion {
            version: version(text),
            platform,
            interface,
            needs: Needs::default(),
            file: file_name(&id("example"), &version(text), platform),
            size: 1000,
            unpacked: 3000,
            sha256: "ab".repeat(32),
        }
    }

    /// An index of the example plugin in `versions`.
    pub(crate) fn index(versions: Vec<ListedVersion>) -> Option<Arc<Index>> {
        let (name, summary) = ("Example".into(), "Says hello.".into());
        let plugins = vec![Listed { id: id("example"), name, summary, versions, withdrawn: vec![], replaced_by: None }];
        Some(Arc::new(Index { format: 1, serial: 7, plugins }))
    }

    pub(crate) fn on_disk(text: &str) -> PluginOnDisk {
        PluginOnDisk {
            version: text.into(),
            interface: 1,
            name: "Example".into(),
            summary: "Says hello.".into(),
            needs: serde_json::Value::Null,
            settings: vec![],
        }
    }

    /// The HAL's word on the example plugin: these versions on its disk, and what it does.
    pub(crate) fn told(versions: &[&str], running: Option<&str>, state: PluginActivity) -> PluginStates {
        let example = PluginState {
            id: "example".into(),
            on_disk: versions.iter().map(|v| on_disk(v)).collect(),
            running: running.map(Into::into),
            state,
            reason: None,
            endpoint: running.map(|_| "tcp:127.0.0.1:9".into()),
            restarts: 0,
        };
        PluginStates { serial: Some(1), plugins: vec![example], free_bytes: Some(1 << 30), ..Default::default() }
    }

    fn kept(version: Option<&str>, failed: Option<&str>) -> KeptPlugin {
        let read = |v: Option<&str>| v.map(|v| v.parse().unwrap());
        KeptPlugin { version: read(version), failed: read(failed), ..KeptPlugin::default() }
    }

    #[test]
    fn the_version_to_run_is_the_one_that_worked_here_or_the_newest_there() {
        for (there, version, failed, runs) in [
            (&[][..], Some("1.0.0"), None, None),
            (&["1.0.0", "1.1.0"], Some("1.0.0"), None, Some("1.0.0")),
            (&["1.0.0", "1.10.0", "1.9.0"], None, None, Some("1.10.0")),
            // Only a preference: one that isn't there is passed over.
            (&["1.0.0"], Some("1.1.0"), None, Some("1.0.0")),
            (&["1.0.0", "1.2.0"], None, Some("1.2.0"), Some("1.0.0")),
            (&["1.2.0"], None, Some("1.2.0"), Some("1.2.0")),
        ] {
            let mut live = Live::default();
            live.hears(told(there, None, PluginActivity::Stopped));
            let runs = runs.map(|v| v.parse().unwrap());
            assert_eq!(live.preferred(&id("example"), Some(&kept(version, failed))), runs, "{there:?}");
        }
    }

    #[test]
    fn a_version_of_an_interface_this_core_doesnt_know_is_as_if_it_werent_there() {
        let mut live = Live::default();
        let mut states = told(&["1.0.0"], None, PluginActivity::Stopped);
        states.plugins[0].on_disk[0].interface = 99;
        live.hears(states);

        assert_eq!(live.preferred(&id("example"), None), None);
    }

    #[test]
    fn an_update_is_offered_when_it_is_newer_and_no_newer_one_failed() {
        let live = Live { index: index(vec![listed("1.1.0", 1), listed("1.2.0", 1)]), ..Live::default() };
        for (running, failed, offered) in [
            ("1.1.0", None, Some("1.2.0")),
            ("1.2.0", None, None),
            ("1.3.0", None, None),
            ("1.1.0", Some("1.2.0"), None),
            ("1.1.0", Some("1.3.0"), None),
            ("1.0.0", Some("1.1.0"), Some("1.2.0")),
        ] {
            let kept = kept(Some(running), failed);
            let newer = live.newer(&id("example"), &version(running), Some(&kept)).map(|v| v.version.to_string());
            assert_eq!(newer.as_deref(), offered, "{running} runs, {failed:?} failed");
        }
    }

    #[test]
    fn an_update_goes_to_the_newest_version_or_ends_when_there_is_none() {
        let mut live = Live::default();
        live.hears(told(&["1.0.0"], Some("1.0.0"), PluginActivity::Running));
        live.updates.insert(id("example"), Update::to(version("1.1.0")));
        let mut with = |versions| {
            live.index = index(versions);
            let changed = live.update_to_newest(&id("example"), Some(&kept(Some("1.0.0"), None)), &Shares::default());
            (changed, live.updates.get(&id("example")).map(|update| update.version.to_string()))
        };
        assert_eq!(with(vec![listed("1.1.0", 1)]), (false, Some("1.1.0".into())));
        assert_eq!(with(vec![listed("1.1.0", 1), listed("1.2.0", 1)]), (true, Some("1.2.0".into())));
        assert_eq!(with(vec![]), (true, None));
        assert_eq!(with(vec![]), (false, None));
    }

    #[test]
    fn what_the_index_says_of_a_plugin() {
        let offer = |versions| {
            let live = Live { index: index(versions), ..Live::default() };
            match live.offer(&id("example"), None) {
                Offer::Version(listed) => listed.version.to_string(),
                other => format!("{other:?}"),
            }
        };
        assert_eq!(offer(vec![listed("1.0.0", 1), listed("2.0.0", 99)]), "1.0.0");
        assert_eq!(offer(vec![listed("2.0.0", 99)]), "TooNew");
        assert_eq!(offer(vec![]), "Withdrawn");
        assert_eq!(offer(vec![ListedVersion { platform: Platform::Other, ..listed("1.0.0", 1) }]), "OtherHardware");
        let known = Live { index: index(vec![]), ..Live::default() };
        assert_eq!(known.offer(&id("another"), None), Offer::Withdrawn);
        assert_eq!(Live::default().offer(&id("example"), None), Offer::Unknown, "and never withdrawn");
    }

    #[test]
    fn what_is_on_its_way_or_waits_to_be_unpacked_has_its_room_already() {
        let large = ListedVersion { size: 100 << 20, unpacked: 500 << 20, ..listed("1.0.0", 1) };
        let mut live = Live::default();
        let mut room = |fetch: Option<Fetch>, free: u64| {
            live.fetches = fetch.map(|fetch| (id("another"), fetch)).into_iter().collect();
            live.hears(PluginStates { free_bytes: Some(free << 20), ..PluginStates::default() });
            live.lacks_room(&large) == 0
        };
        assert!(room(None, 664));
        assert!(!room(None, 663));
        assert!(!room(Some(Fetch::of(&large)), 1263));
        assert!(room(Some(Fetch::of(&large)), 1264));
        // Its file is in what is free already.
        assert!(!room(Some(Fetch::here(&large, "/cache/another".into())), 1163));
        assert!(room(Some(Fetch::here(&large, "/cache/another".into())), 1164));
    }

    #[test]
    fn what_there_is_no_room_for_is_refused_with_how_much_it_lacks() {
        let large = ListedVersion { size: 100 << 20, unpacked: 500 << 20, ..listed("1.0.0", 1) };
        let mut live = Live::default();
        let mut refused = |free: u64, listed: &ListedVersion| {
            live.hears(PluginStates { free_bytes: Some(free), ..PluginStates::default() });
            let may = live.may_take(&id("example"), listed, &Shares::default());
            may.err().map(|refusal| refusal.message().to_owned())
        };
        assert_eq!(refused(664 << 20, &large), None);
        assert_eq!(refused(600 << 20, &large).as_deref(), Some("Needs 64 MB more disk."));
        assert_eq!(refused((664 << 20) - 1, &large).as_deref(), Some("Needs 1 MB more disk."), "rounded up");
        // Once full, it needs as much as the plugins do to start again.
        assert_eq!(refused(60 << 20, &listed("1.0.0", 1)).as_deref(), Some("Needs 20 MB more disk."));
    }

    #[test]
    fn a_version_on_the_disk_that_needs_what_isnt_here_is_as_if_it_werent_there() {
        let mut live = Live::default();
        let mut runs = |needs: serde_json::Value, hardware: &[&str]| {
            let mut states = told(&["1.0.0"], None, PluginActivity::Stopped);
            states.plugins[0].on_disk[0].needs = needs;
            states.hardware = hardware.iter().map(|kind| kind.to_string()).collect();
            live.hears(states);
            live.preferred(&id("example"), None).is_some()
        };
        let pi = serde_json::json!({ "hardware": ["raspberry-pi"] });
        assert!(runs(pi.clone(), &["raspberry-pi"]));
        assert!(!runs(pi, &[]));
        assert!(!runs(serde_json::json!({ "graphics": true }), &[]));
        assert!(!runs(serde_json::json!({ "memory": "much" }), &[]));
    }

    #[test]
    fn a_full_disk_stays_full_until_there_is_a_little_more() {
        let mut live = Live::default();
        let mut hears = |mib: u64| {
            live.hears(PluginStates { free_bytes: Some(mib << 20), ..PluginStates::default() });
            live.full
        };
        assert!(!hears(64));
        assert!(hears(63));
        assert!(hears(70), "not at the edge");
        assert!(!hears(80));
        live.hears(PluginStates::default());
        assert!(!live.full, "a HAL that can't tell");
    }

    #[test]
    fn a_failure_is_tried_again_after_twice_as_long_each_time_up_to_an_hour() {
        let again = Timing::REAL.again;
        let now = Instant::now();
        let mut later = None;
        let waits: Vec<u64> = (0..8)
            .map(|_| {
                later = Some(Later::after(later.as_ref(), Trouble::Internet, now, again));
                later.unwrap().waited.as_secs() / 60
            })
            .collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60]);
    }
}
