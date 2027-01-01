//! Rollback and the confirm window: a risky change pends until it is confirmed, and reverts
//! otherwise; the revert notice says so afterwards.

use super::*;

impl Engine {
    // ---- rollback and the confirm window ----

    /// Rolls the appliance back to revision `to`: it returns to that revision's state, exactly as it
    /// was then, as a new revision of its own, so that it can be undone the same way. It is a risky
    /// change: it opens the confirm window (or joins the one open), which it answers with, and
    /// reverts unless that window is confirmed in time.
    ///
    /// Exactly as it was then means the whole state anyone set: names, groups, pauses, schedules,
    /// the WAN, and the accounts, their passwords included, which the summary says when they change. What isn't in a revision stays as it is:
    /// who is signed in (so a rollback signs nobody out, and the client can confirm), the wizard's
    /// place, and everything the appliance only observes. Every revision holds the appliance
    /// activated, so no rollback goes back to first boot.
    ///
    /// `caller` is the device the request comes from, when the core can tell: unlike any other
    /// change, a rollback is never refused for pausing or moving it, or pausing its group, since it
    /// returns the appliance to a revision that worked ([`rules::check`]). It may cut the caller off
    /// all the same, which is why it reverts unless confirmed.
    pub async fn roll_back(
        &self,
        to: RevisionId,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<ConfirmWindow, Error> {
        let mut conn = self.connection.lock().await;
        let (before, state) = {
            let store = self.store();
            (store.state()?, store.revision_state(to)?.ok_or_else(|| no_revision(to))?)
        };
        // A revision that names no internet port of this appliance keeps the one there is (#488).
        let state = wan_pick::kept_from(state, &before, self.ports().as_ref());
        let state = kept_from(state, &before);
        if state == before {
            // The page rules it out, by the revision's `same_as_now`; this is the backstop.
            let message = format!("Nothing would change: the router is already set up as at revision {}.", to.0);
            return Err(Refusal::invalid("already_there", message).into());
        }
        // The admin password goes back too, which nobody who rolls back another change may expect.
        let password = if state.accounts == before.accounts { "" } else { " and its admin password" };
        let summary = format!("Rolled back to revision {}{password}", to.0);
        let change = Change { before: &before, after: &state, summary, by, caller, rollback: true };
        self.make(&mut conn, change, &[], None).await?;
        self.confirm_window()?.ok_or_else(|| Error::Refused(not_pending(None)))
    }

    /// A window is announced as soon as it is saved. Wait for the handover before a client
    /// opens a new connection, otherwise even a successful handover can overtake its probe.
    pub async fn window_for_probe(&self) -> Result<Option<ConfirmWindow>, Error> {
        let conn = self.connection.lock().await;
        let window = self.confirm_window()?;
        if let Some(window) = &window {
            self.ready_for_probe(&conn, window.status.reverts_to)?;
        }
        Ok(window)
    }

    fn ready_for_probe(&self, conn: &HalConnection, reverts_to: RevisionId) -> Result<(), Error> {
        // hand_over takes the previous state before applying any area and only sets it
        // again after every area succeeded. The connection lock serialises that with writes.
        if conn.handed.is_none() {
            return Err(Refusal::conflict("applying", "Wait for the router to apply the changes.").into());
        }
        // A probe that slipped through the old Wi-Fi while a change was
        // being dispatched proves nothing. Wait for each managed AP's first
        // attempt, including a failed attempt for one that is unreachable.
        let wifi_changed = {
            let store = self.store();
            let current = store.state()?;
            reverts_to == RevisionId(0)
                || store.revision_state(reverts_to)?.is_some_and(|prior| prior.wifi != current.wifi)
        };
        // A Wi-Fi the box's own radio didn't take isn't kept: the change reverts to one it took.
        if wifi_changed && self.wifi_refused().is_some() {
            return Err(Refusal::conflict("applying", "Wait for the router to apply the changes.").into());
        }
        if wifi_changed && self.wifi_still_applying()? {
            return Err(Refusal::conflict("wifi_applying", "Wi-Fi is changing. Reconnect and try again.").into());
        }
        Ok(())
    }

    /// Confirms the confirm window `id`: every change in it stays, and it no longer reverts. The
    /// client that made a risky change confirms it once it reaches the appliance under the new
    /// state, which proves the change didn't cut it off.
    ///
    /// Refused when that window isn't open (it was confirmed or reverted already, or another one is
    /// open), from nobody signed in, and while no HAL is connected: then nobody can tell whether the
    /// change is in effect at all, so the window keeps running, and the client confirms once the HAL
    /// is back. A confirm that comes after the deadline by the HAL's clock is too late, even when the
    /// HAL's reading of the deadline hasn't arrived yet: the change reverts then and there.
    pub async fn confirm(&self, id: RevisionId, revision: RevisionId, by: Option<Author>) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        by.ok_or_else(Refusal::not_signed_in)?;
        let Some(window) = self.confirm_window()?.filter(|window| window.id == id) else {
            return Err(not_pending(Some(id)).into());
        };
        let Some(hal) = conn.hal.clone() else {
            return Err(no_hal("it can't be confirmed").into());
        };
        // The window may have run out before the HAL's reading of its deadline reached the core:
        // then the confirm is too late.
        let now = hal.now().await?.now.0;
        if self.revert_if_run_out(&mut conn, now).await? {
            return Err(not_pending(Some(id)).into());
        }
        if window.status.revisions.last().map(|r| r.id) != Some(revision) {
            return Err(Refusal::conflict("stale_revision", "Check the connection again.").into());
        }
        self.ready_for_probe(&conn, window.status.reverts_to)?;
        self.store().close_window()?;
        self.announce(Changed::ConfirmWindow(None));
        if self.files.get().is_some_and(snapshot::holds) {
            tracing::warn!("the restore is confirmed: the core starts again on all that it brought");
            self.restore.send_replace(true);
        }
        // The alarm no longer needs to wake the core for the deadline.
        hand_over_saved(&mut conn, self.handing()?).await;
        Ok(())
    }

    /// Whether the open confirm window has run out by `now`, a time just read from the HAL's clock,
    /// before the HAL's reading of its deadline reached the core. If so, its changes revert then and
    /// there, as that reading would have made them: the HAL is handed what follows, and clients hear
    /// of it. This is for a confirm or a change that comes in just then: either is too late.
    pub(super) async fn revert_if_run_out(
        &self,
        conn: &mut HalConnection,
        now: jiff::Timestamp,
    ) -> Result<bool, Error> {
        if self.store().window()?.is_none_or(|window| now < window.deadline) {
            return Ok(false);
        }
        let changed = self.revert(now, Unconfirmed::Deadline)?;
        hand_over_saved(conn, self.handing()?).await;
        self.announce_all(changed);
        Ok(true)
    }

    /// Checks the confirm window against a reading of the HAL's clock, `now`, and gives what clients
    /// must hear: once its deadline has come, the window reverts.
    ///
    /// The deadline is a time by the HAL's clock, so a clock that jumps forward past it (NTP setting a
    /// clock that was behind) reverts the change at once: the safe side, back to a confirmed state. A
    /// clock that jumps back would leave the window open for as long as it jumped, an hour or a year,
    /// with a change that may have cut the owner off. So by any reading at most the window's length
    /// ([`CONFIRM_WITHIN`], Activate's [`ACTIVATE_WITHIN`]) is left: the deadline moves back to that.
    /// (A short jump back, to after the change was made, can still lengthen the window, by less than
    /// its length.)
    pub(super) fn check_window(&self, now: jiff::Timestamp) -> Result<Vec<Changed>, Error> {
        let Some(window) = self.store().window()? else { return Ok(vec![]) };
        if now >= window.deadline {
            return self.revert(now, Unconfirmed::Deadline);
        }
        if window.deadline > now + window.within() {
            self.store().move_deadline(now + window.within())?;
            return Ok(vec![Changed::ConfirmWindow(self.confirm_window()?)]);
        }
        Ok(vec![])
    }

    /// Reverts the open confirm window: the state of the last confirmed revision becomes the current
    /// state again, as a new revision that the appliance makes by itself, with no author. Every
    /// change in the window is taken back at once, by this one revision. It is stamped `at`, a
    /// reading of the HAL's clock, and its summary says which revisions it reverted, and `why`.
    /// It leaves the revert notice ([`Engine::revert_notice`]). Gives what clients must hear: the
    /// revert, its notice, the window gone, and every item it changed. The caller hands the HAL what
    /// follows.
    pub(super) fn revert(&self, at: jiff::Timestamp, why: Unconfirmed) -> Result<Vec<Changed>, Error> {
        // First: what is held once no window is open was confirmed ([`snapshot::put_held_in_place`]).
        if self.store().window()?.is_some()
            && let Some(files) = self.files.get()
        {
            snapshot::let_go(files)
                .map_err(|e| StoreError::new(format!("what the restore brought couldn't be removed: {e}")))?;
        }
        if let Some(window) = self.confirm_window()?
            && window.status.reverts_to == RevisionId(0)
        {
            let (before, after) = {
                let mut store = self.store();
                (store.state()?, store.undo_activation()?)
            };
            let mut changed = self.transition(&before, &after, None)?;
            changed.push(Changed::Setup(self.setup()?));
            changed.push(Changed::ConfirmWindow(None));
            changed.push(self.note_revert(summaries(&window), at, window.status.confirm_seconds));
            return Ok(changed);
        }
        let (before, after, revision, what) = {
            let mut store = self.store();
            let Some(window) = confirm_window_in(&**store, None)? else { return Ok(vec![]) };
            let what = (summaries(&window), window.status.confirm_seconds);
            let reverts_to = window.status.reverts_to;
            let current = store.state()?;
            let after = store
                .revision_state(reverts_to)?
                .ok_or_else(|| StoreError::new(format!("revision {} to revert to is gone", reverts_to.0)))?;
            let after = kept_from(after, &current);
            let last = window.status.revisions.last().map_or(window.id, |revision| revision.id);
            let summary = revert_summary(window.id, last, why);
            let made = RevisionStatus { made_at: at, made_by: None, summary, same_as_now: true };
            (current, after.clone(), store.save_revision(&after, &made, WindowAfter::Closed)?, what)
        };
        let (what, within) = what;
        tracing::info!("{} ({what}); the revert is revision {}", revision.status.summary, revision.id.0);
        let notice = self.note_revert(what, at, within);
        let mut changed = vec![Changed::Revision(revision), notice, Changed::ConfirmWindow(None)];
        changed.extend(self.transition(&before, &after, None)?);
        Ok(changed)
    }

    /// The confirm window, while one is open.
    pub fn confirm_window(&self) -> Result<Option<ConfirmWindow>, Error> {
        confirm_window_in(&**self.store(), self.now().as_ref())
    }

    /// The revert notice: the latest confirm window that reverted because nobody confirmed it in
    /// time, until someone dismisses it ([`Engine::dismiss_revert_notice`]). It survives a restart
    /// of the core, since it is kept beside the store ([`crate::revert_notice`]).
    pub fn revert_notice(&self) -> Option<RevertNotice> {
        self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    /// Dismisses the revert notice, for every client: they hear it gone. Nothing to dismiss, nothing
    /// to do, so two clients that dismiss it at once both succeed.
    pub fn dismiss_revert_notice(&self) -> Result<(), Error> {
        let mut notice = self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if notice.is_none() {
            return Ok(());
        }
        if let Some(files) = self.files.get() {
            revert_notice::remove(files)
                .map_err(|e| StoreError::new(format!("the revert notice couldn't be removed: {e}")))?;
        }
        *notice = None;
        drop(notice);
        self.announce(Changed::RevertNotice(None));
        Ok(())
    }

    /// Keeps the notice of a revert made `at`, by the HAL's clock, of the changes `summary` names, in
    /// place of any before it: beside the store and on the disk before the core goes on, so it
    /// survives a restart that follows at once, with what the box's own radio refused while it doesn't
    /// take the household's Wi-Fi (#273). Gives what clients must hear. One that can't be written is
    /// logged, and kept in memory still.
    pub(super) fn note_revert(&self, summary: String, at: jiff::Timestamp, confirm_seconds: i64) -> Changed {
        let notice = RevertNotice {
            status: RevertNoticeStatus { confirm_seconds, summary, reverted_at: at, wifi_refused: self.wifi_refused() },
        };
        // Held while the file is written, so a dismiss never comes in between.
        let mut kept = self.revert_notice.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(files) = self.files.get()
            && let Err(e) = revert_notice::write(files, &notice)
        {
            tracing::error!("the revert notice couldn't be kept: {e}");
        }
        *kept = Some(notice.clone());
        Changed::RevertNotice(Some(notice))
    }
}

/// The confirm window as clients see it, while one is open in `store`: its deadline in the time
/// zone of `now`, the last reading of the HAL's clock (UTC while there is none).
pub(super) fn confirm_window_in(store: &dyn Store, now: Option<&Zoned>) -> Result<Option<ConfirmWindow>, Error> {
    let Some(window) = store.window()? else { return Ok(None) };
    let revisions = store.revisions_after(window.reverts_to)?;
    Ok(Some(derive::confirm_window(&window, revisions, now)))
}

/// What a confirm window holds, as its revert notice says it: the History summary of each change in
/// it, oldest first, joined with commas, as the confirm window's banner names them.
pub(super) fn summaries(window: &ConfirmWindow) -> String {
    let summaries: Vec<&str> =
        window.status.revisions.iter().map(|revision| revision.status.summary.as_str()).collect();
    summaries.join(", ")
}

/// Why a confirm window reverted, as the revert's summary tells it.
#[derive(Debug, Clone, Copy)]
pub(super) enum Unconfirmed {
    /// Its deadline came, by the HAL's clock, and nobody had confirmed it.
    Deadline,
    /// It was still open when the core started, so its client can't have confirmed it.
    Restart,
}

/// The summary of the revert of a window that held the revisions from `first` to `last`, as the
/// owner reads it in the history: "Reverted revision 4: nobody confirmed it", and for several,
/// "Reverted revisions 4 and 5: nobody confirmed them", or "Reverted revisions 4 to 6: …".
pub(super) fn revert_summary(first: RevisionId, last: RevisionId, why: Unconfirmed) -> String {
    let (what, several) = match last.0.saturating_sub(first.0) {
        0 => (format!("revision {}", first.0), false),
        1 => (format!("revisions {} and {}", first.0, last.0), true),
        _ => (format!("revisions {} to {}", first.0, last.0), true),
    };
    let why = match (why, several) {
        (Unconfirmed::Deadline, false) => "nobody confirmed it",
        (Unconfirmed::Deadline, true) => "nobody confirmed them",
        (Unconfirmed::Restart, false) => "the appliance restarted before it was confirmed",
        (Unconfirmed::Restart, true) => "the appliance restarted before they were confirmed",
    };
    format!("Reverted {what}: {why}")
}

pub(super) fn no_revision(id: RevisionId) -> Refusal {
    Refusal::not_found("no_such_revision", format!("There is no revision {}.", id.0))
}

/// Refuses a confirm of window `id` (any, with `None`) when it isn't open.
pub(crate) fn not_pending(id: Option<RevisionId>) -> Refusal {
    let message = match id {
        Some(id) => format!("No change is pending in window {}: it was confirmed or reverted.", id.0),
        None => "No change is pending.".into(),
    };
    Refusal::not_found("not_pending", message)
}
