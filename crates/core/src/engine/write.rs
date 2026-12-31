//! The one way a change people make is written: worked out ([`Engine::write`]), saved
//! ([`Engine::commit_change`]), and followed through ([`Engine::finish`]).

use super::*;

impl Engine {
    // ---- the one way a change people make is written ----

    /// Makes one operation, the way every single write (such as `PATCH /devices/{id}`) is made: as a
    /// changeset of one. It is worked out by [`Operation::apply`] on the current state and everything
    /// the appliance observes, as a changeset's operations are, so a single write and a changeset
    /// that makes the same change never differ. When it changes something it is made the one way
    /// every change is ([`Engine::make`]); one that can't be made, or changes nothing, asks the HAL
    /// nothing, unless it is worked out at the time it is made ([`Operation::worked_out_now`]).
    ///
    /// `answer` gives what the write answers, from the state before and the state now (the same state
    /// twice when the operation changed nothing), while the connection lock is still held, so it never
    /// shows a change made after this one.
    pub(super) async fn write<T>(
        &self,
        operation: Operation,
        by: Option<Author>,
        caller: Option<&DeviceId>,
        answer: impl FnOnce(&Self, &state::State, &state::State) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut conn = self.connection.lock().await;
        let fresh = match operation.worked_out_now() {
            true => self.read_clock(&conn).await,
            false => None,
        };
        let now = fresh.as_ref().map(|r| r.now.clone()).or_else(|| self.now());
        let current = self.current()?;
        let before = &current.state;
        let Some(Made { state, summary }) = operation.apply(before, &current.context(now.as_ref()))? else {
            return answer(self, before, before);
        };
        let operations = std::slice::from_ref(&operation);
        self.make(&mut conn, Change { before, after: &state, summary, by, caller, rollback: false }, operations, fresh)
            .await?;
        answer(self, before, &state)
    }

    /// A fresh reading of the HAL's clock for a changeset (previewed or applied) when what any of its
    /// `operations` does depends on the time ([`Operation::reads_the_time`]), so its preview's diff and
    /// which overrides last are worked out at the time now; `None` when none does, or the HAL can't
    /// tell (then the last reading stands).
    pub(super) async fn read_clock_for(&self, conn: &HalConnection, operations: &[Operation]) -> Option<Reading> {
        match operations.iter().any(Operation::reads_the_time) {
            true => self.read_clock(conn).await,
            false => None,
        }
    }

    /// Makes a change people asked for: every single write, changeset, rollback, restore and new
    /// password comes here once it is worked out. It is saved ([`Engine::commit_change`]), and then
    /// everything follows from it as from any change of the state ([`Engine::finish`]).
    ///
    /// `fresh` is a reading of the HAL's clock the change was worked out at. Without one, a change made
    /// of `operations` whose effect depends on the time ([`Operation::reads_the_time`]) reads the clock
    /// once it is saved, so what follows (which blocks run, the HAL's alarm) is worked out at the time
    /// now. Either reading becomes the time from now on.
    ///
    /// Called under the connection lock, once the change is checked and known to change something.
    pub(super) async fn make(
        &self,
        conn: &mut HalConnection,
        change: Change<'_>,
        operations: &[Operation],
        fresh: Option<Reading>,
    ) -> Result<(), Error> {
        let (before, after) = (change.before, change.after);
        Self::only_the_root(operations, change.by.as_ref())?;
        // Each plugin removed is marked with the change that removes it, so no restart in between leaves
        // its data for good.
        let removed: Vec<state::PluginId> = operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::RemovePlugin { id } if !after.plugins.contains_key(id) => Some(id.clone()),
                _ => None,
            })
            .collect();
        self.commit_change(conn, change, &removed).await?;
        let fresh = match fresh {
            None if operations.iter().any(Operation::reads_the_time) => self.read_clock(conn).await,
            fresh => fresh,
        };
        self.finish(conn, before, after, fresh).await
    }

    /// Saves a change people made, the one way every change is saved, from a rename to a new
    /// password, so every kind of change becomes a revision the same way.
    ///
    /// Nothing else changes the state while the connection lock is held, so the state read for the
    /// check is still the current one here.
    ///
    /// - Before Activate, the state is saved as it is, and is no revision: history starts at
    ///   Activate.
    /// - From Activate on, it is saved as a revision too, stamped with the time by the HAL's clock
    ///   and who made it (`by`), and every live subscriber hears of the new revision. A change from
    ///   nobody signed in is refused then, and so is one while no HAL is connected, since there is no
    ///   clock to stamp it with.
    /// - The rules ([`rules::check`]) decide whether it may be made, and whether it is risky, from the
    ///   device the request comes from (`caller`) when the core can tell, and whether it is a
    ///   rollback. A risky change is saved the same way, at once, and opens the confirm window in the
    ///   same transaction: it reverts [`CONFIRM_WITHIN`] after it was made, by the HAL's clock, unless
    ///   it is confirmed ([`Engine::confirm`]). Every live subscriber hears of the window too.
    /// - While a window is open, every change joins it, whoever makes it and whether or not it is
    ///   risky by itself: it is saved at once, in the window, and the deadline moves to
    ///   [`CONFIRM_WITHIN`] after it. The changes in the window are confirmed or reverted together.
    ///   A change made once the deadline has passed by the HAL's clock comes too late to join: the
    ///   window reverts then and there, and the change is refused, since it was made on top of
    ///   what was just reverted.
    ///
    /// The data of each of the plugins `removed` is to be erased, which is saved with it.
    ///
    /// It takes the HAL connection to change (`&mut`), not only to read, because a change that comes
    /// too late hands the HAL the reverted state itself, before it is refused.
    pub(super) async fn commit_change(
        &self,
        conn: &mut HalConnection,
        change: Change<'_>,
        removed: &[state::PluginId],
    ) -> Result<(), Error> {
        let Change { after: state, summary, by, caller, rollback, .. } = change;
        // The time is asked of the HAL while the store is not locked: the store's lock is never held
        // while the engine waits on the HAL. (The state and the window are read in a statement of
        // their own, so the lock taken to read them is let go before the wait.)
        let (before, window, caller) = {
            let store = self.store();
            let caller = caller.map(|id| store.seen_device(id)).transpose()?.flatten();
            (store.state()?, store.window()?, caller)
        };
        let heard = self.ports().as_ref().map(Ports::heard).unwrap_or_default();
        let verdict = rules::check(&rules::Change {
            before: &before,
            after: state,
            rollback,
            caller: caller.as_ref(),
            heard: &heard,
        })?;
        let stamp = match before.activated {
            true => Some(stamp_revision(conn, by, "nothing can be changed").await?),
            false => None,
        };
        // The window may have run out before the HAL's reading of its deadline reached the core.
        // Then its changes revert, and this change, worked out on top of them, isn't made: it would
        // bring them back.
        if let Some(Stamp { made_at, .. }) = &stamp
            && self.revert_if_run_out(conn, *made_at).await?
        {
            return Err(Refusal::conflict(
                "reverted",
                "The changes waiting to be confirmed were reverted just now, since nobody confirmed them in \
                 time, and this change was made on top of them. Look again, and make it again if it is still \
                 wanted.",
            )
            .into());
        }
        let mut store = self.store();
        match stamp {
            None => store.save_state(state)?,
            Some(Stamp { made_at, made_by }) => {
                let made = RevisionStatus { made_at, made_by: Some(made_by), summary, same_as_now: true };
                // A risky change opens the window. While one is open, every change joins it, risky
                // or not: a revert returns to the last confirmed revision, so it takes back every
                // change made since, and each one gets the full 90 seconds to be confirmed.
                let pending = verdict == Verdict::Risky || window.is_some();
                let window_after = match pending {
                    // Activate's longer window is never cut short by a change that joins it.
                    true => WindowAfter::Pending {
                        deadline: window
                            .as_ref()
                            .filter(|w| w.activates())
                            .map_or(made_at + CONFIRM_WITHIN, |w| w.deadline.max(made_at + CONFIRM_WITHIN)),
                    },
                    false => WindowAfter::Unchanged,
                };
                let revision = store.save_revision_removing(state, &made, window_after, removed)?;
                self.announce(Changed::Revision(revision));
                if pending {
                    // Its deadline told in the time zone of the state saved, which a restore may bring.
                    let now = self.now().map(|now| now.timestamp().to_zoned(state.time_zone()));
                    self.announce(Changed::ConfirmWindow(confirm_window_in(&**store, now.as_ref())?));
                }
            }
        }
        Ok(())
    }

    /// What follows every change of the whole state from `before` to `after`, once it is saved, be it
    /// a change people made, a takeover, the admin password or a revert: the time from now on is
    /// `fresh` when the change read the HAL's clock, told in `after`'s time zone (see
    /// [`Engine::transition`]), the HAL is handed the areas that changed, and clients hear every
    /// resource that isn't as it was. When what people set for a switch or an access point
    /// changed, the reported ones are read again at once.
    pub(super) async fn finish(
        &self,
        conn: &mut HalConnection,
        before: &state::State,
        after: &state::State,
        fresh: Option<Reading>,
    ) -> Result<(), Error> {
        let changed = self.transition(before, after, fresh);
        // A device, switch or access point forgotten while the HAL sees it on the network is heard
        // again at once: a new one.
        let online = self.online().clone();
        // The change is made all the same: one that isn't heard again now is at its next lease.
        let renewed = self.come_back_as_new(conn, |address| online.contains(address)).await.unwrap_or_else(|e| {
            tracing::warn!("a forgotten device the HAL sees now wasn't recorded anew: {e}");
            vec![]
        });
        hand_over_saved(conn, self.handing()?).await;
        // A switch or an access point trusted, or moved in or out of the Black hole: the reported ones
        // are read again.
        if before.infrastructure != after.infrastructure {
            self.read_soon();
        }
        if before.firmware != after.firmware
            || before.time_zone != after.time_zone
            || before.activated != after.activated
        {
            self.updates_changed();
        }
        self.announce_all(changed?);
        self.announce_all(renewed);
        Ok(())
    }

    /// The time from now on, once the state changed from `before` to `after`, and what clients must
    /// hear of it: `fresh`, or else the last reading of the HAL's clock, told in `after`'s time zone,
    /// since a change may bring another (a restore, or a rollback past one). Every resource is
    /// compared as it was, by the reading before, with how it is now ([`Engine::state_changed`]).
    pub(super) fn transition(
        &self,
        before: &state::State,
        after: &state::State,
        fresh: Option<Reading>,
    ) -> Result<Vec<Changed>, Error> {
        let earlier = {
            let mut clock = self.clock();
            let earlier = clock.as_ref().map(|r| r.now.clone());
            let reading = fresh.or_else(|| clock.clone());
            *clock = reading.map(|r| Reading { now: r.now.timestamp().to_zoned(after.time_zone()), ..r });
            earlier
        };
        // The WAN may be another port now, so the line is settled before what clients hear is worked out.
        let mut changed = self.settle_line()?;
        changed.extend(self.state_changed((before, earlier.as_ref()), (after, self.now().as_ref()))?);
        Ok(changed)
    }

    /// What clients must hear when the state changed from `before` to `after`, each with the time it
    /// is worked out at: every device, access group, WAN, schedule, item of infrastructure and link
    /// that isn't as it was, the Wi-Fi when it isn't, and `setup` when the wizard's steps aren't.
    pub(super) fn state_changed(
        &self,
        (before, earlier): (&state::State, Option<&Zoned>),
        (after, now): (&state::State, Option<&Zoned>),
    ) -> Result<Vec<Changed>, Error> {
        let infrastructure = self.store().seen_infrastructure()?;
        let ports = self.ports().clone();
        let wans_before = derive::wans(before, ports.as_ref());
        let mut changed: Vec<Changed> = derive::wans(after, ports.as_ref())
            .into_iter()
            .filter(|wan| !wans_before.contains(wan))
            .map(Changed::Wan)
            .collect();
        changed.extend(self.shown_in(before)?.changes(self.shown_in(after)?));
        self.refresh_groups(before, after, &infrastructure)?;
        if before.wifi != after.wifi
            || before.activated != after.activated
            || before.groups != after.groups
            || before.reserved_addresses != after.reserved_addresses
            || before.infrastructure != after.infrastructure
        {
            self.wifi_changed.notify_one();
        }
        // Whatever changed may change the plan for an adopted switch, which follows it (#259).
        self.ports_changed();
        self.plugins_changed();
        // The door closes with the group it is open to.
        changed.extend(self.close_door_if(|door| !door.stands_in(after)));
        let wifi = self.wifi_in(after, &infrastructure);
        if self.wifi_in(before, &infrastructure) != wifi {
            changed.push(Changed::Wifi(wifi));
        }
        // The Wi-Fi brings in the wizard's step for it (or a rollback takes both away).
        if state::steps(before, self.lan_ports()) != state::steps(after, self.lan_ports()) {
            changed.push(Changed::Setup(derive::setup(after, &self.store().wizard_place()?, self.lan_ports())));
        }
        changed.extend(differences((before, earlier), (after, now)));
        Ok(changed)
    }
}

/// A change people asked for, worked out: the whole state before it and after it, what it did as a
/// revision's summary says it, who made it, and the device the request came from, when the core can
/// tell. A rollback (or a restore, which is one) is never refused for what it does to that device.
/// [`Engine::make`] makes it.
pub(super) struct Change<'a> {
    pub(super) before: &'a state::State,
    pub(super) after: &'a state::State,
    pub(super) summary: String,
    pub(super) by: Option<Author>,
    pub(super) caller: Option<&'a DeviceId>,
    pub(super) rollback: bool,
}

/// When a change is made, by the HAL's clock, and who makes it: what its revision records.
pub(super) struct Stamp {
    pub(super) made_at: jiff::Timestamp,
    pub(super) made_by: Author,
}

/// Stamps a change that becomes a revision: now, by the HAL's clock, and `by`. Refused when nobody
/// is signed in (`by` is `None`), and while no HAL is connected, since then there is no clock. `what`
/// ends that refusal's message, after "so": "it can't be activated".
pub(super) async fn stamp_revision(conn: &HalConnection, by: Option<Author>, what: &str) -> Result<Stamp, Error> {
    let made_by = by.ok_or_else(Refusal::not_signed_in)?;
    let hal = conn.hal.clone().ok_or_else(|| no_hal(what))?;
    Ok(Stamp { made_at: hal.now().await?.now.0, made_by })
}

/// What clients must hear when the state, or the time it is worked out at, changed from `before`
/// to `after`: every access group and schedule that isn't as it was. When a schedule is gone, they
/// hear every schedule as it is now instead, so that they drop it; and when an access group came or
/// went, every group, so that they list it in its place, or drop it.
pub(super) fn differences(
    before: (&state::State, Option<&Zoned>),
    after: (&state::State, Option<&Zoned>),
) -> Vec<Changed> {
    let (groups_before, groups) = (derive::groups(before.0, before.1), derive::groups(after.0, after.1));
    let ids = |groups: &[Group]| groups.iter().map(|g| g.id.clone()).collect::<Vec<_>>();
    let mut changed: Vec<Changed> = match ids(&groups_before) == ids(&groups) {
        true => groups.into_iter().filter(|group| !groups_before.contains(group)).map(Changed::Group).collect(),
        false => vec![Changed::Groups(groups)],
    };
    let (schedules_before, schedules) = (derive::schedules(before.0, before.1), derive::schedules(after.0, after.1));
    if schedules_before.iter().any(|old| !schedules.iter().any(|s| s.id == old.id)) {
        changed.push(Changed::Schedules(schedules));
    } else {
        changed.extend(schedules.into_iter().filter(|s| !schedules_before.contains(s)).map(Changed::Schedule));
    }
    changed
}
