//! What some access groups are refused, as their plugins say it (#383, [`crate::name_lists`]): what the
//! HAL is handed of it, and the lists fetched for it.
//!
//! **It holds whatever becomes of the plugin**: the store keeps what the plugin last said
//! ([`KeptPlugin::filter`]), and the lists are files beside the store. So a plugin that stops, hangs or is
//! updated changes nothing, nor does a start without the internet; removing the plugin, or taking a
//! group out of its setting, does at once.
//!
//! **It holds up nothing else**: filters the HAL can't take are logged, shown with the plugin and tried
//! again, and the other areas are handed all the same.

use std::{path::Path, sync::OnceLock, time::Duration};

use jiff::Timestamp;
use tokio::{sync::watch, time::Instant};
use wrenway_hal::NameFilters;
use wrenway_plugin::NameList;

use super::{plugins::until, *};
use crate::{
    fetching::{self, Place},
    name_lists::{self, AllMade, Folder, Kept, ListId, MOST_BYTES, MOST_NAMES, Made},
    plugins::{Later, Timing, Trouble},
    state::PluginId,
    store::KeptPlugin,
};

/// How long to wait when nothing is due.
const FAR: Duration = Duration::from_secs(3600);

/// The engine's side of the name filters: nothing until the core said where the lists are kept
/// ([`Engine::name_lists_in`]).
#[derive(Default)]
pub(super) struct NameFiltering {
    setup: OnceLock<Setup>,
    /// The filters made last: made again only when what they are of changed, for they may name a million
    /// names. Never held with another lock.
    made: Mutex<Arc<AllMade>>,
}

struct Setup {
    folder: Folder,
    /// The web, or a folder on this computer in its place.
    from: Place,
}

/// A list to fetch, how many names it may have, and the time.
struct Wanted {
    id: ListId,
    list: NameList,
    most: usize,
    at: Timestamp,
}

impl Engine {
    /// The lists of names are kept in the folder at `path`, and fetched from the web, or in development
    /// from the folder `from`, where the file of an address is at its host and path. Only the first naming
    /// counts; an engine told nothing refuses no names.
    pub fn name_lists_in(&self, path: &Path, from: Option<&Path>) -> Result<(), String> {
        let from = match from {
            Some(folder) => Place::named(&folder.to_string_lossy())?,
            None => Place::the_web()?,
        };
        let folder = Folder::at(path);
        // Before a HAL connects, so it is handed the filters whole from the start.
        self.live_plugins().lists = folder.all();
        let _ = self.name_filtering.setup.set(Setup { folder, from });
        Ok(())
    }

    /// What the HAL is handed in `state`, of what is `kept` of the plugins.
    pub(super) fn name_filters(&self, state: &state::State, kept: &BTreeMap<PluginId, KeptPlugin>) -> Arc<AllMade> {
        let Some(setup) = self.name_filtering.setup.get() else { return Arc::default() };
        let have = self.live_plugins().lists.clone();
        let of = |id: &PluginId| {
            let filter = kept.get(id)?.filter.as_ref()?;
            let groups = derive::filtered_groups(state, id, &filter.said);
            (!groups.is_empty()).then(|| (id.clone(), Made::of(filter, groups, &have)))
        };
        let of: BTreeMap<PluginId, Made> = self.installed_plugins(state).iter().filter_map(of).collect();
        let mut made = lock(&self.name_filtering.made);
        if made.of != of {
            let names = |(id, _): &(ListId, Kept)| {
                setup.folder.names(id).unwrap_or_else(|e| {
                    tracing::error!("a list of names can't be read: {e}");
                    String::new()
                })
            };
            let filter = |made: &Made| {
                let lists: Vec<String> = made.lists.iter().map(names).collect();
                name_lists::handed(&made.filter, made.groups.clone(), &lists)
            };
            let filters = NameFilters { filters: of.values().map(filter).collect() };
            for filter in &filters.filters {
                tracing::info!("names refused in {}: {}", filter.groups.join(", "), filter.refused.lines().count());
            }
            *made = Arc::new(AllMade { of, filters });
        }
        made.clone()
    }

    /// Notes how the HAL took the name filters `handed`, of which clients are told. What it couldn't take is
    /// tried again later, and is an error of nothing else: only a HAL that is gone is one here.
    pub(super) fn name_filters_taken(&self, handed: &AllMade, taken: Result<(), HalError>) -> Result<(), HalError> {
        let again = self.plugin_timing().again;
        let mut live = self.live_plugins();
        let later = match taken {
            Ok(()) => {
                live.filters_taken.clone_from(&handed.of);
                None
            }
            Err(e @ HalError::Unreachable(_)) => return Err(e),
            Err(HalError::Failed(why)) => {
                let later = Later::after(live.filters_later.as_ref(), Trouble::Failed, Instant::now(), again);
                tracing::error!("the HAL can't take the name filters: {why}. They are tried in {:?}", later.waited);
                Some(later)
            }
        };
        live.filters_later = later;
        drop(live);
        self.plugins_changed();
        Ok(())
    }

    /// Whether the HAL is to be handed the name filters again, which it couldn't take.
    pub(super) fn name_filters_due(&self) -> bool {
        self.live_plugins().filters_later.is_some_and(|later| later.at <= Instant::now())
    }

    /// Hands the HAL the name filters when what they are made of changed by no change of an owner's: a
    /// plugin said another filter, a list came, or the HAL couldn't take them before.
    pub(super) async fn keep_handing_name_filters(&self) {
        let mut changed = self.plugins.changed.subscribe();
        loop {
            changed.borrow_and_update();
            if let Err(e) = self.hand_over_name_filters().await {
                tracing::warn!("the name filters couldn't be brought up to date: {e}");
            }
            self.announce_plugins();
            let (now, next) = (Instant::now(), self.live_plugins().filters_later.map(|later| later.at));
            let next = match next {
                // Still due: the HAL is gone, or failed at another area, and is handed every one again.
                Some(at) if at <= now => now + self.plugin_timing().again.0,
                Some(at) => at,
                None => now + FAR,
            };
            until(&mut changed, next).await;
        }
    }

    async fn hand_over_name_filters(&self) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        let Some(handed) = conn.handed.as_ref().map(|handed| handed.name_filters.clone()) else { return Ok(()) };
        let (state, kept) = {
            let store = self.store();
            (store.state()?, store.kept_plugins()?)
        };
        let made = self.name_filters(&state, &kept);
        // The newer lists of a night are handed over together: each time the resolver starts again, and the
        // household waits a second.
        let more_come = self.live_plugins().lists_renewing && made.is_as(&handed);
        if self.name_filters_due() || (made != handed && !more_come) {
            hand_over_saved(&mut conn, self.handing()?).await;
        }
        Ok(())
    }

    /// Fetches each list a filter names, when it isn't here and when it is old, one at a time.
    pub(super) async fn keep_fetching_name_lists(&self, timing: &Timing) {
        let Some(setup) = self.name_filtering.setup.get() else { return std::future::pending().await };
        let mut changed = self.plugins.changed.subscribe();
        loop {
            changed.borrow_and_update();
            // Without the time nobody can tell how old a list is.
            let Some(home) = self.time_at_home().await else {
                until(&mut changed, Instant::now() + timing.again.0).await;
                continue;
            };
            match self.next_name_list(setup, &home) {
                Ok(Ok(wanted)) => {
                    let came = self.fetch_name_list(setup, &wanted, timing, &mut changed).await;
                    // One the router never had is waited for.
                    if self.note_name_list(&wanted.id, came, timing) {
                        self.plugins_changed();
                    }
                }
                Ok(Err(next)) => {
                    let renewed = std::mem::take(&mut self.live_plugins().lists_renewing);
                    match renewed {
                        true => self.plugins_changed(),
                        false => until(&mut changed, next).await,
                    }
                }
                Err(e) => {
                    tracing::warn!("which list of names to fetch can't be told: {e}");
                    until(&mut changed, Instant::now() + timing.again.0).await;
                }
            }
        }
    }

    /// The next list to fetch when it is `home` at home, or when to look again. The files of lists no filter
    /// names are deleted.
    fn next_name_list(&self, setup: &Setup, home: &Zoned) -> Result<Result<Wanted, Instant>, Error> {
        let (state, kept) = {
            let store = self.store();
            (store.state()?, store.kept_plugins()?)
        };
        let now = Instant::now();
        let mut next = now + FAR;
        let mut live = self.live_plugins();
        // One of a plugin that was removed is kept until the plugin is erased: the change may revert.
        let filters = kept.values().filter_map(|kept| kept.filter.as_ref());
        let used = filters.flat_map(|filter| filter.said.lists.iter().chain(filter.holding(&live.lists)));
        let used: Vec<ListId> = used.map(ListId::of).collect();
        setup.folder.sweep(&used);
        live.lists.retain(|id, _| used.contains(id));
        live.lists_later.retain(|id, _| used.contains(id));
        for plugin in self.installed_plugins(&state) {
            let Some(filter) = kept.get(&plugin).and_then(|kept| kept.filter.as_ref()) else { continue };
            let filter = &filter.said;
            // Nobody waits for it before a group is chosen.
            if derive::filtered_groups(&state, &plugin, filter).is_empty() {
                continue;
            }
            for list in &filter.lists {
                let id = ListId::of(list);
                let due = match (live.lists_later.get(&id), live.lists.get(&id)) {
                    (Some(later), _) => later.at,
                    (None, None) => now,
                    (None, Some(kept)) => now + kept.due_in(home).min(FAR),
                };
                if due > now {
                    next = next.min(due);
                    continue;
                }
                let others = filter.lists.iter().map(ListId::of).filter(|other| *other != id);
                let others: usize = others.filter_map(|other| live.lists.get(&other)).map(|kept| kept.names).sum();
                let most = MOST_NAMES.saturating_sub(others);
                return Ok(Ok(Wanted { id, list: list.clone(), most, at: home.timestamp() }));
            }
        }
        Ok(Err(next))
    }

    /// Fetches `wanted` from the first of its addresses that has it, checks it and keeps it. Given up,
    /// with `None`, once no filter names it any more.
    async fn fetch_name_list(
        &self,
        setup: &Setup,
        wanted: &Wanted,
        timing: &Timing,
        changed: &mut watch::Receiver<u64>,
    ) -> Option<Result<Kept, String>> {
        let fetch = async {
            let mut why = String::new();
            for url in &wanted.list.urls {
                match self.name_list_at(setup, url, wanted, timing).await {
                    Ok(kept) => return Ok(kept),
                    Err(e) => {
                        tracing::warn!("a list of names couldn't be fetched: {e}");
                        why = e;
                    }
                }
            }
            Err(why)
        };
        let no_longer_named = async {
            loop {
                until(changed, Instant::now() + FAR).await;
                let kept = self.store().kept_plugins().unwrap_or_default();
                let mut lists = kept.values().filter_map(|kept| kept.filter.as_ref()).flat_map(|f| &f.said.lists);
                if !lists.any(|list| ListId::of(list) == wanted.id) {
                    return;
                }
            }
        };
        tokio::select! {
            came = fetch => Some(came),
            () = no_longer_named => None,
        }
    }

    async fn name_list_at(&self, setup: &Setup, url: &str, wanted: &Wanted, timing: &Timing) -> Result<Kept, String> {
        let came = setup.from.bytes(&setup.from.name_of(url), MOST_BYTES, timing.stalled).await;
        let bytes = came.map_err(|e: fetching::Trouble| e.to_string())?;
        let (folder, id, url) = (setup.folder.clone(), wanted.id.clone(), url.to_owned());
        let (most, fetched) = (wanted.most, wanted.at);
        // It may take a second: beside the web server's work.
        let kept = tokio::task::spawn_blocking(move || {
            let (names, count) = name_lists::names_in(&bytes, most).map_err(|e| format!("{url}: {e}"))?;
            let kept = Kept { names: count, fetched };
            folder.keep(&id, &kept, &names).map_err(|e| format!("{url} can't be kept: {e}"))?;
            tracing::info!("{url}: {count} names");
            Ok(kept)
        });
        kept.await.unwrap_or_else(|e| Err(e.to_string()))
    }

    /// Notes how fetching the list `id` went: the one before stays while a new one can't be had. Whether
    /// the router had none before, so what came is handed over at once.
    fn note_name_list(&self, id: &ListId, came: Option<Result<Kept, String>>, timing: &Timing) -> bool {
        let mut live = self.live_plugins();
        let first = !live.lists.contains_key(id);
        live.lists_renewing |= !first;
        match came {
            Some(Ok(kept)) => {
                live.lists.insert(id.clone(), kept);
                live.lists_later.remove(id);
            }
            Some(Err(_)) => {
                let before = live.lists_later.get(id);
                let later = Later::after(before, Trouble::Internet, Instant::now(), timing.again);
                live.lists_later.insert(id.clone(), later);
            }
            None => {}
        }
        first
    }
}
