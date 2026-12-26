//! What the HAL should have of plugins, worked out whole each time from what the owner wants, what is
//! kept, what is on the disk and what is going on: so nothing that stops the router in between leaves a
//! state it can't get out of. Pure.

use std::collections::{BTreeMap, BTreeSet};

use tokio::time::Instant;
use wrenway_hal::{PluginActivity, PluginRefusal, PluginRun};

use super::{Live, Timing};
use crate::{
    state::{PluginId, PluginVersion},
    store::KeptPlugin,
};

/// What follows from how things are ([`plan`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The plugins that run, and the version of each.
    pub run: Vec<PluginRun>,
    /// Those to erase now.
    pub erase: Vec<String>,
    /// What is to be kept of these, other than it is.
    pub keep: BTreeMap<PluginId, KeptPlugin>,
    /// Those of which nothing is kept any more: they are erased.
    pub forget: Vec<PluginId>,
    /// Those whose file must be fetched first: none of what is on the disk will do, or the owner asked
    /// for an update.
    pub fetch: Vec<PluginId>,
}

/// What the HAL should have, and what is left to do, when the owner wants `installed`.
///
/// - **`settled`**: no confirm window is open and Wrenway isn't on trial. Only then is anything erased,
///   so a Remove that reverts loses nothing; and only then is the mark taken off a plugin that was brought
///   back, so a rollback that reverts doesn't undo its Remove.
/// - **A plugin that isn't installed** is in neither list, so it is stopped and nothing of it is erased.
/// - **One that doesn't fit in the memory** beside the others ([`Live::shares`]) neither runs nor is fetched.
/// - **With the disk full** none runs, but what was removed is still erased, which makes room.
pub fn plan(installed: &BTreeSet<PluginId>, kept: &BTreeMap<PluginId, KeptPlugin>, live: &Live, settled: bool) -> Plan {
    let mut plan = Plan::default();
    for (id, was) in kept.iter().filter(|(_, was)| was.erase) {
        if installed.contains(id) {
            // It was brought back before it was erased.
            if settled {
                plan.keep.insert(id.clone(), KeptPlugin { erase: false, ..was.clone() });
            }
        } else if live.told_of_this_area()
            && live.handed.as_ref().is_some_and(|area| area.erase.iter().any(|e| e == id.as_str()))
            && live.told_of(id).is_some_and(|told| told.state == PluginActivity::Erased)
        {
            plan.forget.push(id.clone());
        } else if settled {
            plan.erase.push(id.to_string());
        }
    }
    if live.full {
        return plan;
    }
    let shares = live.shares(installed, kept);
    for id in installed.iter().filter(|id| shares.lacks(id).is_none()) {
        let was = kept.get(id);
        let on_disk: Vec<PluginVersion> = live.on_disk(id).into_iter().map(|(version, _)| version).collect();
        let fetched = live.fetches.get(id).and_then(|f| Some((&f.version, f.file.as_ref()?)));
        let update = live.updates.get(id).map(|update| &update.version);
        let preferred = live.preferred(id, was);
        // The version on trial, once it can run, or else the one before it.
        let (version, file) = match (update, fetched) {
            (Some(version), _) if on_disk.contains(version) => (version.clone(), None),
            (Some(version), Some((here, file))) if here == version => (version.clone(), Some(file)),
            (None, Some((here, file))) if preferred.is_none() => (here.clone(), Some(file)),
            (update, _) => {
                if update.is_some() || preferred.is_none() {
                    plan.fetch.push(id.clone());
                }
                let Some(preferred) = preferred else { continue };
                (preferred, None)
            }
        };
        // What is there tells which one works here, but for one on trial.
        if update.is_none() && file.is_none() && was.and_then(|k| k.version.as_ref()) != Some(&version) {
            let kept = plan.keep.entry(id.clone()).or_insert_with(|| was.cloned().unwrap_or_default());
            // One that failed says nothing more once it, or a newer one, is the one that is kept.
            kept.failed = kept.failed.take().filter(|failed| *failed > version);
            kept.version = Some(version.clone());
        }
        let file = file.map(|file| file.display().to_string());
        plan.run.push(PluginRun { id: id.to_string(), version: version.to_string(), file });
    }
    plan
}

/// How the trial of an update is going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trial {
    /// It hasn't started, or isn't over.
    On,
    /// The new version stays.
    Passed,
    /// The version before is to run again, and this one isn't offered any more.
    Failed(&'static str),
    /// The version before is to run again, and this one stays on offer: it never ran, so nothing says that
    /// it doesn't work.
    Undone(&'static str),
}

/// How the trial of the update of plugin `id` is going at `now`: the new version must run on for as long as
/// a trial takes without stopping, and answer how it is, as itself, at the end. One that the box can't run,
/// or hasn't in time, is undone; for want of room it may yet, in that time.
pub fn trial(id: &PluginId, live: &Live, now: Instant, timing: &Timing) -> Trial {
    let Some(update) = live.updates.get(id) else { return Trial::On };
    if live.handed_version(id).as_ref() == Some(&update.version) {
        match live.refusal(id) {
            None | Some(PluginRefusal::NoSpace) => {}
            Some(PluginRefusal::Failed) => return Trial::Undone("the box failed at it"),
            Some(_) => return Trial::Undone("its file couldn't be used"),
        }
    }
    let Some(since) = update.since else {
        return match update.here.is_some_and(|here| now >= here + timing.starts_within) {
            true => Trial::Undone("it didn't run in time"),
            false => Trial::On,
        };
    };
    let told = live.told_of(id);
    let runs = live.running(id).as_ref() == Some(&update.version);
    if !runs || told.is_some_and(|told| told.restarts > 0 || told.state == PluginActivity::Restarting) {
        return Trial::Failed("it stopped");
    }
    if now < since + timing.trial {
        return Trial::On;
    }
    match live.answers.get(id) {
        Some(answer) if answer.version == update.version && answer.said.is_some() => Trial::Passed,
        _ => Trial::Failed("it didn't answer"),
    }
}

impl Live {
    /// The version of plugin `id` in the area the HAL was last handed.
    pub fn handed_version(&self, id: &PluginId) -> Option<PluginVersion> {
        let run = self.handed.as_ref()?.run.iter().find(|run| run.id == id.as_str())?;
        run.version.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use wrenway_hal::Plugins;
    use wrenway_plugin::Status;

    use super::*;
    use crate::plugins::{
        Answer, Fetch, Update,
        tests::{id, listed, told, version},
    };

    fn installed() -> BTreeSet<PluginId> {
        BTreeSet::from([id("example")])
    }

    fn kept(version_: Option<&str>, failed: Option<&str>, erase: bool) -> BTreeMap<PluginId, KeptPlugin> {
        let kept = KeptPlugin { version: version_.map(version), failed: failed.map(version), erase, filter: None };
        BTreeMap::from([(id("example"), kept)])
    }

    fn there(versions: &[&str]) -> Live {
        let mut live = Live::default();
        live.hears(told(versions, None, PluginActivity::Stopped));
        live
    }

    fn fetched(text: &str) -> Fetch {
        Fetch::here(&listed(text, 1), "/cache/example".into())
    }

    fn run(version: &str, file: Option<&str>) -> Vec<PluginRun> {
        vec![PluginRun { id: "example".into(), version: version.into(), file: file.map(Into::into) }]
    }

    #[test]
    fn what_is_on_the_disk_runs_and_what_isnt_is_fetched() {
        let nothing = BTreeMap::new();
        let plan_ = plan(&installed(), &nothing, &there(&["1.0.0"]), true);
        assert_eq!(plan_.run, run("1.0.0", None));
        assert_eq!(plan_.keep, kept(Some("1.0.0"), None, false), "it is known to work here");
        assert!(plan_.fetch.is_empty());

        let mut live = there(&[]);
        assert_eq!(plan(&installed(), &nothing, &live, true).fetch, [id("example")]);
        live.fetches.insert(id("example"), fetched("1.0.0"));
        let handed = plan(&installed(), &nothing, &live, true);
        assert_eq!((handed.run, handed.keep.len()), (run("1.0.0", Some("/cache/example")), 0));
    }

    #[test]
    fn a_version_that_failed_is_told_of_until_it_or_a_newer_one_is_kept() {
        for (there_, failed) in [("1.0.0", Some("1.1.0")), ("1.1.0", None), ("1.2.0", None)] {
            let plan = plan(&installed(), &kept(None, Some("1.1.0"), false), &there(&[there_]), true);
            assert_eq!(plan.keep, kept(Some(there_), failed, false), "{there_}");
        }
    }

    #[test]
    fn one_that_isnt_installed_is_stopped_and_nothing_of_it_is_erased() {
        let live = there(&["1.0.0"]);
        assert_eq!(plan(&BTreeSet::new(), &kept(Some("1.0.0"), None, false), &live, true), Plan::default());
    }

    #[test]
    fn a_removed_one_is_erased_once_all_is_settled_and_forgotten_once_it_is() {
        let mut live = there(&["1.0.0"]);
        let removed = kept(Some("1.0.0"), None, true);
        assert_eq!(plan(&BTreeSet::new(), &removed, &live, false), Plan::default(), "it may yet come back");
        let erase = Plan { erase: vec!["example".into()], ..Plan::default() };
        assert_eq!(plan(&BTreeSet::new(), &removed, &live, true), erase);

        // Erased as another area asked: that isn't this one's answer.
        live.handed = Some(Plugins { serial: 2, run: vec![], erase: erase.erase.clone() });
        live.hears(told(&[], None, PluginActivity::Erased));
        assert_eq!(plan(&BTreeSet::new(), &removed, &live, true), erase);
        live.handed = Some(Plugins { serial: 1, run: vec![], erase: erase.erase.clone() });
        let forget = Plan { forget: vec![id("example")], ..Plan::default() };
        assert_eq!(plan(&BTreeSet::new(), &removed, &live, true), forget);

        let live = there(&["1.0.0"]);
        let back = plan(&installed(), &removed, &live, true);
        assert_eq!((back.run, back.erase.len()), (run("1.0.0", None), 0));
        assert_eq!(back.keep, kept(Some("1.0.0"), None, false), "it came back first");
        // In a window that may yet revert, it is still to be erased should it do so.
        let may_go_again = plan(&installed(), &removed, &live, false);
        assert_eq!(may_go_again, Plan { run: run("1.0.0", None), ..Plan::default() });
    }

    #[test]
    fn an_update_runs_once_it_is_here_and_the_one_before_until_then() {
        let kept = kept(Some("1.0.0"), None, false);
        let mut live = there(&["1.0.0"]);
        live.updates.insert(id("example"), Update::to(version("1.1.0")));
        let fetching = plan(&installed(), &kept, &live, true);
        assert_eq!((fetching.run, fetching.fetch), (run("1.0.0", None), vec![id("example")]));

        live.fetches.insert(id("example"), fetched("1.1.0"));
        assert_eq!(plan(&installed(), &kept, &live, true).run, run("1.1.0", Some("/cache/example")));

        live.hears(told(&["1.0.0", "1.1.0"], Some("1.0.0"), PluginActivity::Running));
        let on_trial = plan(&installed(), &kept, &live, true);
        assert_eq!(on_trial.run, run("1.1.0", None));
        assert!(on_trial.keep.is_empty(), "it is on trial: nothing is kept of that");

        // Whatever ends the trial, a restart too, the one before runs again.
        live.updates.clear();
        assert_eq!(plan(&installed(), &kept, &live, true).run, run("1.0.0", None));
    }

    #[test]
    fn one_that_doesnt_fit_in_the_memory_neither_runs_nor_is_fetched() {
        // It says nothing of what it needs, so it counts for 256 MiB.
        for on_disk in [&["1.0.0"][..], &[]] {
            let mut live = there(on_disk);
            live.index = crate::plugins::tests::index(vec![listed("1.0.0", 1)]);
            live.told.as_mut().unwrap().memory_mib = Some(200);
            assert_eq!(plan(&installed(), &BTreeMap::new(), &live, true), Plan::default());
            live.told.as_mut().unwrap().memory_mib = Some(256);
            assert_ne!(plan(&installed(), &BTreeMap::new(), &live, true), Plan::default());
        }
    }

    #[test]
    fn with_the_disk_full_none_runs_nor_is_fetched_and_what_was_removed_is_erased() {
        let mut live = there(&["1.0.0"]);
        live.full = true;
        assert_eq!(plan(&installed(), &kept(Some("1.0.0"), None, false), &live, true), Plan::default());
        assert_eq!(plan(&BTreeSet::new(), &kept(None, None, true), &live, true).erase, ["example"]);
    }

    const MINUTE: Duration = Duration::from_secs(60);

    /// 1.1.0 on trial since `now`, and running.
    fn on_trial(now: Instant) -> Live {
        let mut live = there(&["1.0.0", "1.1.0"]);
        live.hears(told(&["1.0.0", "1.1.0"], Some("1.1.0"), PluginActivity::Running));
        live.updates.insert(id("example"), Update { since: Some(now), ..Update::to(version("1.1.0")) });
        live
    }

    #[test]
    fn a_trial_passes_after_a_minute_in_which_it_ran_on_and_answered() {
        let now = Instant::now();
        let mut live = on_trial(now);
        let over = |live: &Live, after: Duration| trial(&id("example"), live, now + after, &Timing::REAL);
        assert_eq!(over(&live, MINUTE / 2), Trial::On);
        assert_eq!(over(&live, MINUTE), Trial::Failed("it didn't answer"));

        let answer = |v: &str| Answer { version: version(v), said: Some(Status::well("Hello.")) };
        live.answers.insert(id("example"), answer("1.0.0"));
        assert_eq!(over(&live, MINUTE), Trial::Failed("it didn't answer"), "the one before did");
        live.answers.insert(id("example"), answer("1.1.0"));
        assert_eq!(over(&live, MINUTE), Trial::Passed);
    }

    #[test]
    fn a_trial_fails_as_soon_as_it_stops() {
        let now = Instant::now();
        let mut live = on_trial(now);
        let mut states = live.told.clone().unwrap();
        states.plugins[0].restarts = 1;
        live.hears(states);
        assert_eq!(trial(&id("example"), &live, now, &Timing::REAL), Trial::Failed("it stopped"));
    }

    #[test]
    fn an_update_the_box_cant_run_is_undone_and_one_without_room_waits_a_while() {
        let now = Instant::now();
        for (why, expected) in [
            (PluginRefusal::NotSigned, Trial::Undone("its file couldn't be used")),
            (PluginRefusal::Damaged, Trial::Undone("its file couldn't be used")),
            (PluginRefusal::NoSpace, Trial::On),
            (PluginRefusal::Failed, Trial::Undone("the box failed at it")),
        ] {
            let mut live = there(&["1.0.0"]);
            live.updates.insert(id("example"), Update::to(version("1.1.0")));
            live.handed = Some(Plugins { serial: 1, run: run("1.1.0", Some("/cache/example")), erase: vec![] });
            let mut states = told(&["1.0.0"], Some("1.0.0"), PluginActivity::Refused);
            states.plugins[0].reason = Some(why);
            live.hears(states);
            assert_eq!(trial(&id("example"), &live, now, &Timing::REAL), expected, "{why:?}");
        }
    }

    #[test]
    fn an_update_that_never_runs_is_undone_in_time_whatever_the_box_says() {
        let now = Instant::now();
        let within = Timing::REAL.starts_within;
        let mut live = there(&["1.0.0", "1.1.0"]);
        let after = |live: &Live, after: Duration| trial(&id("example"), live, now + after, &Timing::REAL);
        live.updates.insert(id("example"), Update::to(version("1.1.0")));
        assert_eq!(after(&live, within * 100), Trial::On, "its file isn't here yet: it may wait for the internet");

        live.updates.insert(id("example"), Update { here: Some(now), ..Update::to(version("1.1.0")) });
        assert_eq!(after(&live, within - MINUTE), Trial::On);
        assert_eq!(after(&live, within), Trial::Undone("it didn't run in time"));
        live.hal_gone();
        assert_eq!(after(&live, within), Trial::Undone("it didn't run in time"), "nor with another HAL");
    }
}
