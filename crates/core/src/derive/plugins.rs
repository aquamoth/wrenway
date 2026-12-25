//! The plugins as clients see them, and what each is sent of its settings (`docs/design/plugins.md`).

use std::collections::BTreeMap;

use serde_json::{Value, json};
use wrenway_hal::{PluginActivity, PluginOnDisk, PluginRefusal};
use wrenway_plugin::{Configuration, Filter, Health, Link, Status};
use wrenway_plugin_file::{
    Listed,
    settings::{self, Setting, effective},
};

use crate::{
    name_lists::{KeptFilter, ListId, Made},
    plugins::{Known, Live, Offer, Trouble, memory},
    resources::{
        Plugin, PluginFilter, PluginFilterStage, PluginHealth, PluginLink, PluginSays, PluginSetting, PluginSpec,
        PluginStage, PluginStatus, PluginStep, PluginSuccessor, PluginUndone, PluginWait,
    },
    state::{self, GroupId, PluginId, PluginVersion, State},
    store::KeptPlugin,
};

/// Every plugin, as clients see them: those installed, by name, then those on offer, by name. One that is
/// neither installed nor made any more isn't listed.
pub fn plugins(state: &State, kept: &BTreeMap<PluginId, KeptPlugin>, live: &Live) -> Vec<Plugin> {
    let on_offer = live.index.iter().flat_map(|index| &index.plugins).map(|listed| &listed.id);
    let on_offer = on_offer.filter(|id| !state.plugins.contains_key(id));
    let mut all: Vec<Plugin> =
        state.plugins.keys().chain(on_offer).filter_map(|id| plugin(state, kept, live, id)).collect();
    all.sort_by_cached_key(|p| (!p.spec.installed, p.status.name.to_lowercase(), p.id.clone()));
    all
}

/// Plugin `id` as clients see it; `None` when it is neither installed nor on offer.
pub fn plugin(state: &State, kept: &BTreeMap<PluginId, KeptPlugin>, live: &Live, id: &PluginId) -> Option<Plugin> {
    let set = state.plugins.get(id);
    let shares = live.shares(state.plugins.keys(), kept);
    let kept = kept.get(id);
    let listed = live.index.as_ref().and_then(|index| index.plugin(id));
    let offer = live.offer(id, kept);
    if set.is_none() && matches!(offer, Offer::Unknown | Offer::Withdrawn | Offer::OtherHardware) {
        return None;
    }

    let update = live.updates.get(id).filter(|_| set.is_some());
    let version = live.preferred(id, kept);
    let running = live.running(id);
    let here = version.as_ref().or(running.as_ref());
    let manifest = manifest(kept, live, id);

    // While the version that runs is stopped for the one to run, neither its answer nor its stops are its successor's.
    let replaced = running.is_some() && running.as_ref() != here;
    let answer = live.answers.get(id).filter(|answer| !replaced && running.as_ref() == Some(&answer.version));
    let (stage, waits_for) = match set.is_some() {
        false if matches!(offer, Offer::TooNew) => (PluginStage::NeedsNewerWrenway, None),
        false => (PluginStage::OnOffer, None),
        true => stage(&Facts {
            connected: live.told.is_some(),
            full: live.full,
            fits: shares.lacks(id).is_none(),
            wrenway_on_trial: live.wrenway_on_trial == Some(true),
            on_disk: version.is_some(),
            updating: update.is_some(),
            fetching: live.fetches.contains_key(id),
            unpacking: live.told_of(id).is_some_and(|told| told.state == PluginActivity::Unpacking),
            restarting: !replaced && live.told_of(id).is_some_and(|told| told.state == PluginActivity::Restarting),
            refusal: live.refusal(id),
            unusable: live.refused.contains_key(id),
            later: live.later.get(id).map(|later| later.why),
            offer,
            answered: answer.map(|answer| answer.said.is_some()),
        }),
    };
    let underway = matches!(stage, PluginStage::Installing | PluginStage::Updating);
    let to = match (update, offer) {
        (Some(update), _) => Some(update.version.clone()),
        (None, Offer::Version(listed)) if stage == PluginStage::Installing => Some(listed.version.clone()),
        // What Install brings: the version here, if it left one.
        (None, Offer::Version(listed)) if stage == PluginStage::OnOffer => {
            Some(here.cloned().unwrap_or_else(|| listed.version.clone()))
        }
        _ => None,
    };
    let percent = underway.then(|| {
        // Once the box has it, its fetch is over.
        let has = |to: &PluginVersion| live.on_disk(id).iter().any(|(version, _)| version == to);
        let over = if to.as_ref().is_some_and(has) { 100 } else { 0 };
        let fetched = live.fetches.get(id).map_or(over, |fetch| fetch.percent);
        match update {
            // A trial is as much of an update as its download is.
            Some(update) => match update.since.is_some() {
                true => 50 + update.tried / 2,
                false => fetched / 2,
            },
            None => fetched,
        }
    });
    let newer = here.filter(|_| set.is_some() && update.is_none()).and_then(|here| live.newer(id, here, kept));
    let undone = newer.and_then(|listed| live.undone.get(id).filter(|undone| undone.version == listed.version));
    let refused = match (stage, offer, newer, &version) {
        (PluginStage::NeedsMemory, ..) => shares.lacks(id).map(memory::no_memory).map_or(Ok(()), Err),
        // One whose files are here still needs no room.
        (PluginStage::OnOffer, Offer::Version(_), _, Some(version)) => live.may_run(id, version, &shares),
        (PluginStage::OnOffer, Offer::Version(listed), ..) | (_, _, Some(listed), _) => {
            live.may_take(id, listed, &shares)
        }
        _ => Ok(()),
    };
    // One that runs on, though nothing newer is for this router, isn't updated any more either.
    let withdrawn = match offer {
        Offer::Withdrawn => set.is_some(),
        Offer::OtherHardware => set.is_some() && version.is_some(),
        _ => false,
    };
    let successor = listed.filter(|_| withdrawn).and_then(|listed| listed.replaced_by.as_ref()).and_then(|id| {
        let listed = live.index.as_ref()?.plugin(id)?;
        Some(PluginSuccessor { id: id.clone(), name: listed.name.clone() })
    });
    let words = |from_disk: fn(&PluginOnDisk) -> &String, from_index: fn(&Listed) -> &String| {
        manifest.map(from_disk).or(listed.map(from_index)).cloned()
    };

    let declared = manifest.map(|m| declared(&m.settings)).unwrap_or_default();
    let set_now = set.cloned().unwrap_or_default().settings;
    Some(Plugin {
        id: id.clone(),
        spec: PluginSpec { installed: set.is_some(), settings: set_now.clone() },
        status: PluginStatus {
            name: words(|m| &m.name, |l| &l.name).unwrap_or_else(|| id.to_string()),
            summary: words(|m| &m.summary, |l| &l.summary).unwrap_or_default(),
            stage,
            waits_for,
            version: here.filter(|_| set.is_some()).map(PluginVersion::to_string),
            to: to.map(|v| v.to_string()),
            percent,
            update: newer.map(|listed| listed.version.to_string()),
            failed: kept
                .and_then(|k| k.failed.as_ref())
                .filter(|_| set.is_some() && !underway)
                .map(PluginVersion::to_string),
            undone: undone.map(|undone| PluginUndone { version: undone.version.to_string(), why: undone.why }),
            ruled_out: refused.err().map(|refusal| refusal.message().to_owned()),
            says: answer.filter(|_| stage == PluginStage::Running).and_then(|answer| answer.said.as_ref()).map(says),
            filter: kept.and_then(|k| k.filter.as_ref()).filter(|_| set.is_some()).map(|filter| {
                filter_now(filtered_groups(state, id, &filter.said), filter, live.filters_taken.get(id), live)
            }),
            withdrawn,
            version_withdrawn: set.is_some() && here.is_some_and(|here| live.is_withdrawn(id, here)),
            successor,
            settings: if set.is_some() { values(state, &declared, &set_now) } else { vec![] },
        },
    })
}

/// The manifest of the version of plugin `id` here: the one that runs, or, while another is on trial, the
/// one it is to take the place of.
fn manifest<'a>(kept: Option<&KeptPlugin>, live: &'a Live, id: &PluginId) -> Option<&'a PluginOnDisk> {
    let here = live.preferred(id, kept).or(live.running(id))?;
    live.on_disk(id).into_iter().find(|(version, _)| *version == here).map(|(_, manifest)| manifest)
}

/// The settings that the version of plugin `id` here declares; none while there is none here.
pub fn declared_of(known: &Known, id: &PluginId) -> Vec<Setting> {
    manifest(known.kept.get(id), &known.live, id).map(|m| declared(&m.settings)).unwrap_or_default()
}

/// What decides the stage of an installed plugin ([`stage`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Facts<'a> {
    /// A HAL is connected, and said what it has.
    pub connected: bool,
    /// The plugins' disk is full, so none runs.
    pub full: bool,
    /// There is memory for it beside the others.
    pub fits: bool,
    pub wrenway_on_trial: bool,
    /// A version is on the disk that this core can run.
    pub on_disk: bool,
    /// The owner asked for an update, and it isn't done.
    pub updating: bool,
    /// Its file is being fetched, or is here and waits for the HAL.
    pub fetching: bool,
    pub unpacking: bool,
    /// It stopped by itself, and is started again after a while.
    pub restarting: bool,
    /// Why the HAL refused what it was last handed.
    pub refusal: Option<PluginRefusal>,
    /// The file on offer couldn't be used.
    pub unusable: bool,
    /// What went wrong, and is tried again later.
    pub later: Option<Trouble>,
    pub offer: Offer<'a>,
    /// Whether it answered when it was last asked how it is; `None` until it was asked.
    pub answered: Option<bool>,
}

/// The stage of an installed plugin, and what it waits for: the table of `docs/design/plugins.md`.
pub(crate) fn stage(facts: &Facts) -> (PluginStage, Option<PluginWait>) {
    use PluginStage::*;
    let wait = facts.later.and_then(|later| match later {
        // Tried again right now, it waits for nothing.
        Trouble::Internet => (!facts.fetching).then_some(PluginWait::Internet),
        Trouble::Room => Some(PluginWait::Room),
        Trouble::Failed => None,
    });
    if !facts.connected {
        return (Starting, Some(PluginWait::Hardware));
    }
    if facts.full {
        return (DiskFull, None);
    }
    if !facts.fits {
        return (NeedsMemory, None);
    }
    if facts.updating {
        return (Updating, wait);
    }
    if facts.on_disk {
        return match (facts.refusal, facts.answered) {
            (Some(PluginRefusal::NoSpace), _) => (DiskFull, None),
            (Some(_), _) => (NotWorking, None),
            _ if facts.restarting => (NotWorking, None),
            (None, Some(true)) => (Running, None),
            (None, Some(false)) => (NotWorking, None),
            (None, None) => (Starting, None),
        };
    }
    // Its files aren't here.
    if facts.wrenway_on_trial {
        return (Waiting, Some(PluginWait::WrenwayTrial));
    }
    match facts.later {
        Some(Trouble::Room) => return (DiskFull, None),
        Some(Trouble::Failed) => return (NotWorking, None),
        _ => {}
    }
    if facts.unpacking || facts.fetching {
        return (Installing, None);
    }
    match facts.offer {
        Offer::Unknown => (Waiting, Some(PluginWait::Internet)),
        Offer::Withdrawn => (Withdrawn, None),
        Offer::OtherHardware => (OtherHardware, None),
        Offer::TooNew => (NeedsNewerWrenway, None),
        Offer::Version(_) if facts.unusable => (Refused, None),
        Offer::Version(_) if wait.is_some() => (Waiting, wait),
        Offer::Version(_) => (Installing, None),
    }
}

fn says(status: &Status) -> PluginSays {
    PluginSays {
        health: match status.health {
            Health::Well => PluginHealth::Well,
            Health::Attention => PluginHealth::Attention,
            Health::Problem => PluginHealth::Problem,
        },
        text: status.text.clone(),
        link: status.link.as_ref().and_then(link),
        steps: status.steps.iter().map(step).collect(),
    }
}

fn step(step: &wrenway_plugin::Step) -> PluginStep {
    let link = step.link.as_ref().and_then(link);
    PluginStep { text: step.text.clone(), done: step.done, how: step.how.clone(), link }
}

fn link(link: &Link) -> Option<PluginLink> {
    Some(PluginLink { label: link.label.clone(), url: link.url.clone(), host: link.host()?.to_string() })
}

/// The settings a version on the disk declares, as the HAL told them. It took them from a signed
/// manifest that keeps the rules, so one that doesn't read is a later HAL's, and is shown none.
pub fn declared(told: &[Value]) -> Vec<Setting> {
    settings::from_json(told).unwrap_or_else(|e| {
        tracing::warn!("the settings of a plugin don't read: {e}");
        vec![]
    })
}

/// Each of `declared` with its value now, what an owner `set` or its default.
fn values(state: &State, declared: &[Setting], set: &BTreeMap<String, Value>) -> Vec<PluginSetting> {
    let now = effective(declared, set);
    let value = |setting: &Setting| match now.groups.get(&setting.name) {
        Some(ids) => json!(ids.iter().filter(|id| there_is(state, id)).collect::<Vec<_>>()),
        None => now.settings.get(&setting.name).cloned().unwrap_or_default(),
    };
    declared.iter().map(|setting| PluginSetting::at(setting, value(setting))).collect()
}

/// How a filter that is `kept` is, for the access groups `groups`, of which the HAL last took `taken`.
fn filter_now(groups: Vec<String>, kept: &KeptFilter, taken: Option<&Made>, live: &Live) -> PluginFilter {
    let wanted = (!groups.is_empty()).then(|| Made::of(kept, groups.clone(), &live.lists));
    let holds = match (&wanted, taken) {
        (Some(wanted), Some(taken)) => wanted.is_as(taken),
        (wanted, taken) => wanted.is_none() && taken.is_none(),
    };
    let lists = kept.said.lists.iter().map(ListId::of).filter(|_| wanted.is_some());
    let missing: Vec<ListId> = lists.filter(|id| !live.lists.contains_key(id)).collect();
    let stage = if wanted.is_none() && holds {
        PluginFilterStage::Off
    } else if live.filters_later.is_some() {
        PluginFilterStage::NotTaken
    } else if missing.iter().any(|id| live.lists_later.contains_key(id)) {
        PluginFilterStage::NotFetched
    } else if !missing.is_empty() {
        PluginFilterStage::Fetching
    } else if !holds {
        PluginFilterStage::TakingEffect
    } else {
        PluginFilterStage::On
    };
    let lists = || taken.into_iter().flat_map(|taken| &taken.lists).map(|(_, kept)| kept);
    let (names, fetched) = (lists().map(|kept| kept.names).sum(), lists().map(|kept| kept.fetched).min());
    PluginFilter { stage, groups, names, fetched }
}

/// The access groups that `filter`, plugin `id`'s, is for in `state`: those chosen for the setting it names,
/// as an owner set it, whether the plugin runs or not.
pub fn filtered_groups(state: &State, id: &PluginId, filter: &Filter) -> Vec<String> {
    let chosen = state.plugins.get(id).and_then(|plugin| plugin.settings.get(&filter.groups));
    let ids = chosen.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
    ids.filter(|id| there_is(state, id)).map(str::to_owned).collect()
}

fn there_is(state: &State, group: &str) -> bool {
    super::group(state, &GroupId(group.into()), None).is_some()
}

/// What a plugin whose version declares `declared` is to run with: each of its settings, and each access
/// group chosen for it by name and subnet, as they are now. It is told of no other group.
pub fn plugin_configuration(state: &State, declared: &[Setting], set: &state::Plugin) -> Configuration {
    let now = effective(declared, &set.settings);
    let group = |id: &String| {
        let id = GroupId(id.clone());
        let group = super::group(state, &id, None)?;
        let subnets = super::group_subnet(state, &id).map(|subnet| subnet.to_string());
        Some(wrenway_plugin::Group { id: id.0, name: group.spec.name, subnets: subnets.into_iter().collect() })
    };
    let groups = now.groups.into_iter().map(|(name, ids)| (name, ids.iter().filter_map(group).collect()));
    Configuration { settings: now.settings, groups: groups.collect() }
}

#[cfg(test)]
mod tests {
    use wrenway_plugin::Step;

    use super::*;
    use crate::{
        plugins::{
            Answer, Fetch, Update,
            tests::{id, index, listed, on_disk, told, version},
        },
        resources::PluginUndoneWhy,
        state::Plugin as Installed,
    };

    /// A plugin that is installed, on the disk and on offer, and was just started.
    fn facts(offer: Offer<'_>) -> Facts<'_> {
        Facts {
            connected: true,
            full: false,
            fits: true,
            wrenway_on_trial: false,
            on_disk: true,
            updating: false,
            fetching: false,
            unpacking: false,
            restarting: false,
            refusal: None,
            unusable: false,
            later: None,
            offer,
            answered: None,
        }
    }

    #[test]
    fn the_stage_of_an_installed_plugin() {
        use PluginStage::*;
        use PluginWait::{Hardware, Internet, Room, WrenwayTrial};
        let newest = listed("1.0.0", 1);
        let there = facts(Offer::Version(&newest));
        let gone = Facts { on_disk: false, ..there };
        for (what, facts, expected) in [
            ("just started", there, (Starting, None)),
            ("it answers", Facts { answered: Some(true), ..there }, (Running, None)),
            ("it doesn't", Facts { answered: Some(false), ..there }, (NotWorking, None)),
            ("it stops", Facts { restarting: true, answered: Some(true), ..there }, (NotWorking, None)),
            ("no HAL", Facts { connected: false, answered: Some(true), ..there }, (Starting, Some(Hardware))),
            ("full disk", Facts { full: true, answered: Some(true), ..there }, (DiskFull, None)),
            ("full disk, no files", Facts { full: true, ..gone }, (DiskFull, None)),
            ("no memory", Facts { fits: false, answered: Some(true), ..there }, (NeedsMemory, None)),
            ("no memory, no files", Facts { fits: false, ..gone }, (NeedsMemory, None)),
            ("its files fail", Facts { refusal: Some(PluginRefusal::Failed), ..there }, (NotWorking, None)),
            ("no room to run", Facts { refusal: Some(PluginRefusal::NoSpace), ..there }, (DiskFull, None)),
            // It runs on while there is no list, no version that fits or none at all.
            ("no list", Facts { offer: Offer::Unknown, answered: Some(true), ..there }, (Running, None)),
            ("withdrawn", Facts { offer: Offer::Withdrawn, answered: Some(true), ..there }, (Running, None)),
            ("updating", Facts { updating: true, fetching: true, answered: Some(true), ..there }, (Updating, None)),
            (
                "an update without room",
                Facts { updating: true, fetching: true, later: Some(Trouble::Room), ..there },
                (Updating, Some(Room)),
            ),
            ("about to be fetched", gone, (Installing, None)),
            ("being fetched", Facts { fetching: true, ..gone }, (Installing, None)),
            (
                "being fetched again",
                Facts { fetching: true, later: Some(Trouble::Internet), ..gone },
                (Installing, None),
            ),
            ("being unpacked", Facts { unpacking: true, offer: Offer::Withdrawn, ..gone }, (Installing, None)),
            ("no list yet", Facts { offer: Offer::Unknown, ..gone }, (Waiting, Some(Internet))),
            ("not fetched", Facts { later: Some(Trouble::Internet), ..gone }, (Waiting, Some(Internet))),
            ("Wrenway on trial", Facts { wrenway_on_trial: true, ..gone }, (Waiting, Some(WrenwayTrial))),
            ("Wrenway on trial, files here", Facts { wrenway_on_trial: true, ..there }, (Starting, None)),
            ("no room to fetch", Facts { later: Some(Trouble::Room), ..gone }, (DiskFull, None)),
            ("the box failed", Facts { later: Some(Trouble::Failed), ..gone }, (NotWorking, None)),
            ("no files, withdrawn", Facts { offer: Offer::Withdrawn, ..gone }, (Withdrawn, None)),
            ("none for this router", Facts { offer: Offer::OtherHardware, ..gone }, (OtherHardware, None)),
            ("none fits", Facts { offer: Offer::TooNew, ..gone }, (NeedsNewerWrenway, None)),
            ("its file is damaged", Facts { unusable: true, ..gone }, (Refused, None)),
        ] {
            assert_eq!(stage(&facts), expected, "{what}");
        }
    }

    fn state(settings: Value) -> State {
        let mut state = State { activated: true, ..State::default() };
        let settings = serde_json::from_value(settings).unwrap();
        state.plugins.insert(id("example"), Installed { settings });
        state
    }

    fn running(text: &str) -> Live {
        let mut live = Live { index: index(vec![listed("1.0.0", 1), listed("1.1.0", 1)]), ..Live::default() };
        live.hears(told(&[text], Some(text), PluginActivity::Running));
        live
    }

    #[test]
    fn a_plugin_that_runs_says_so_and_the_update_is_on_offer() {
        let mut live = running("1.0.0");
        let steps = vec![
            Step::done("Home can be reached").with_link("Try it", "https://192.0.2.1"),
            Step::to_do("Sign in", ["Use your own account."]),
        ];
        let said = Status::attention("Waiting for you to sign in").with_link("Sign in", "https://example.com/in");
        let said = said.with_steps(steps);
        live.answers.insert(id("example"), Answer { version: version("1.0.0"), said: Some(said) });

        let shown = plugin(&state(json!({})), &BTreeMap::new(), &live, &id("example")).unwrap().status;

        assert_eq!((shown.stage, shown.version.as_deref()), (PluginStage::Running, Some("1.0.0")));
        assert_eq!((shown.update.as_deref(), shown.to, shown.percent), (Some("1.1.0"), None, None));
        let says = shown.says.unwrap();
        assert_eq!(says.health, PluginHealth::Attention);
        assert_eq!(says.link.unwrap().host, "example.com");
        let [reached, sign_in] = &says.steps[..] else { panic!("{:?}", says.steps) };
        assert_eq!((reached.done, reached.link.as_ref().unwrap().host.as_str()), (true, "192.0.2.1"));
        assert_eq!((sign_in.done, &sign_in.how[..]), (false, &["Use your own account.".to_string()][..]));
    }

    #[test]
    fn what_another_version_said_is_not_shown() {
        let mut live = running("1.1.0");
        let answer = Answer { version: version("1.0.0"), said: Some(Status::well("Hello.")) };
        live.answers.insert(id("example"), answer);

        let shown = plugin(&state(json!({})), &BTreeMap::new(), &live, &id("example")).unwrap().status;

        assert_eq!((shown.stage, shown.says), (PluginStage::Starting, None));
    }

    #[test]
    fn going_back_from_a_version_that_failed_its_trial_is_starting_the_one_before() {
        let example = id("example");
        let failed =
            KeptPlugin { version: Some(version("1.0.0")), failed: Some(version("1.1.0")), ..Default::default() };
        let kept = BTreeMap::from([(example.clone(), failed)]);
        let mut live = running("1.0.0");
        live.answers.insert(example.clone(), Answer { version: version("1.1.0"), said: None });
        for state_told in [PluginActivity::Running, PluginActivity::Restarting] {
            live.hears(told(&["1.0.0", "1.1.0"], Some("1.1.0"), state_told));

            let shown = plugin(&state(json!({})), &kept, &live, &example).unwrap().status;

            assert_eq!(
                (shown.stage, shown.version.as_deref()),
                (PluginStage::Starting, Some("1.0.0")),
                "{state_told:?}"
            );
        }
    }

    #[test]
    fn an_update_is_half_its_download_and_half_its_trial() {
        let mut live = running("1.0.0");
        let example = id("example");
        let kept =
            BTreeMap::from([(example.clone(), KeptPlugin { version: Some(version("1.0.0")), ..Default::default() })]);
        let shown = |live: &Live| {
            let status = plugin(&state(json!({})), &kept, live, &example).unwrap().status;
            assert_eq!((status.stage, status.version.as_deref()), (PluginStage::Updating, Some("1.0.0")));
            assert_eq!((status.to.as_deref(), status.update), (Some("1.1.0"), None));
            status.percent
        };
        live.updates.insert(example.clone(), Update::to(version("1.1.0")));
        assert_eq!(shown(&live), Some(0));
        live.fetches.insert(example.clone(), Fetch { percent: 40, ..Fetch::of(&listed("1.1.0", 1)) });
        assert_eq!(shown(&live), Some(20));
        live.fetches.clear();
        live.hears(told(&["1.0.0", "1.1.0"], Some("1.1.0"), PluginActivity::Running));
        assert_eq!(shown(&live), Some(50), "the box has it, and it is about to run");
        let since = Some(tokio::time::Instant::now());
        live.updates.insert(example.clone(), Update { since, tried: 30, ..Update::to(version("1.1.0")) });
        assert_eq!(shown(&live), Some(65));
    }

    #[test]
    fn an_update_that_never_ran_is_told_of_while_it_is_on_offer() {
        let mut live = running("1.0.0");
        let example = id("example");
        live.updates.insert(example.clone(), Update::to(version("1.1.0")));
        assert!(live.undo_update(&example, PluginUndoneWhy::NotFetched));
        let shown = |live: &Live| plugin(&state(json!({})), &BTreeMap::new(), live, &example).unwrap().status;
        let undone = PluginUndone { version: "1.1.0".into(), why: PluginUndoneWhy::NotFetched };
        assert_eq!((shown(&live).update.as_deref(), shown(&live).undone), (Some("1.1.0"), Some(undone)));

        live.index = index(vec![listed("1.2.0", 1)]);
        assert_eq!((shown(&live).update.as_deref(), shown(&live).undone), (Some("1.2.0"), None));
    }

    #[test]
    fn what_would_be_refused_is_ruled_out() {
        let mut live = running("1.0.0");
        let ruled_out = |live: &Live, state: &State| {
            plugin(state, &BTreeMap::new(), live, &id("example")).unwrap().status.ruled_out
        };
        let (new, there) = (State::default(), state(json!({})));
        assert_eq!((ruled_out(&live, &new), ruled_out(&live, &there)), (None, None));

        let room = "Needs 1 MB more disk.";
        live.told.as_mut().unwrap().free_bytes = Some(64 << 20);
        assert_eq!(ruled_out(&live, &there).as_deref(), Some(room));
        assert_eq!(ruled_out(&live, &new), None, "its files are here");
        live.told.as_mut().unwrap().plugins.clear();
        assert_eq!(ruled_out(&live, &new).as_deref(), Some(room));

        let memory = "Needs 56 MB more memory.";
        live.told.as_mut().unwrap().memory_mib = Some(200);
        assert_eq!(ruled_out(&live, &new).as_deref(), Some(memory), "a plugin that doesn't say needs 256");
        assert_eq!(ruled_out(&live, &there).as_deref(), Some(memory), "it is installed, and doesn't run");

        live.wrenway_on_trial = Some(true);
        assert!(ruled_out(&live, &new).unwrap().starts_with("The router just started a new version"));
        live.index = index(vec![]);
        live.told.as_mut().unwrap().memory_mib = None;
        assert_eq!(ruled_out(&live, &there), None, "there is nothing to update to");
    }

    #[test]
    fn one_no_longer_made_names_its_successor_and_isnt_offered() {
        let mut live = running("1.0.0");
        let mut all = (*live.index.take().unwrap()).clone();
        all.plugins[0].versions.clear();
        all.plugins[0].replaced_by = Some(id("example-two"));
        let two = Listed { id: id("example-two"), name: "Example Two".into(), ..all.plugins[0].clone() };
        all.plugins.push(Listed { versions: vec![listed("1.0.0", 1)], replaced_by: None, ..two });
        live.index = Some(std::sync::Arc::new(all));

        let shown = plugin(&state(json!({})), &BTreeMap::new(), &live, &id("example")).unwrap().status;
        assert!(shown.withdrawn);
        assert_eq!(shown.successor.unwrap().name, "Example Two");

        let uninstalled = plugins(&State::default(), &BTreeMap::new(), &live);
        let ids: Vec<&str> = uninstalled.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["example-two"]);
    }

    #[test]
    fn a_version_that_was_withdrawn_says_so_while_an_older_one_is_on_offer() {
        let mut live = running("1.1.0");
        let shown = |live: &Live| plugin(&state(json!({})), &BTreeMap::new(), live, &id("example")).unwrap().status;
        assert!(!shown(&live).version_withdrawn);

        let mut all = (*live.index.take().unwrap()).clone();
        let gone = all.plugins[0].versions.pop().unwrap();
        all.plugins[0].withdrawn.push(gone.file);
        live.index = Some(std::sync::Arc::new(all));
        assert_eq!((shown(&live).version_withdrawn, shown(&live).withdrawn, shown(&live).update), (true, false, None));
    }

    #[test]
    fn settings_are_shown_and_sent_as_this_version_knows_them() {
        let mut live = running("1.0.0");
        let mut states = live.told.take().unwrap();
        states.plugins[0].on_disk = vec![wrenway_hal::PluginOnDisk {
            settings: vec![
                json!({ "name": "greeting", "label": "Greeting", "kind": "text", "default": "Hello" }),
                json!({ "name": "groups", "label": "Greets", "kind": "groups", "default": [] }),
            ],
            ..on_disk("1.0.0")
        }];
        live.hears(states);
        // One from a version that is gone, and a group that is.
        let state = state(json!({ "groups": ["visitors", "gone"], "older": true }));

        let shown = plugin(&state, &BTreeMap::new(), &live, &id("example")).unwrap();
        let now: Vec<(&str, &Value)> = shown.status.settings.iter().map(|s| (s.name.as_str(), &s.value)).collect();
        assert_eq!(now, [("greeting", &json!("Hello")), ("groups", &json!(["visitors"]))]);
        assert!(shown.spec.settings.contains_key("older"), "it stays, for the version that knows it");

        let declared = declared_of(&Known { live, ..Known::default() }, &id("example"));
        let sent = plugin_configuration(&state, &declared, &state.plugins[&id("example")]);
        assert_eq!(sent.text("greeting"), "Hello");
        assert_eq!(sent.settings.len(), 1);
        assert_eq!(sent.groups("groups").len(), 1);
        assert_eq!(sent.groups("groups")[0].id, "visitors");
    }
}
