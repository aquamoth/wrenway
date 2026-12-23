//! Changesets: several operations previewed, or applied at once as one revision.

use super::*;

impl Engine {
    // ---- changesets: several operations at once ----

    /// Previews a changeset: works out what applying it would do now, and saves nothing, keeps
    /// nothing and tells the HAL nothing. It is refused as applying it would be, and otherwise
    /// answers what would change, and the revision it was previewed against (the newest, which
    /// the current state is) as the changeset's `base`, ready to apply.
    ///
    /// `caller` is the device the request comes from, when the core can tell.
    pub async fn preview(&self, changeset: &ChangesetSpec, caller: Option<&DeviceId>) -> Result<Preview, Error> {
        let conn = self.connection.lock().await;
        let fresh = self.read_clock_for(&conn, &changeset.operations).await;
        let now = fresh.map(|r| r.now).or_else(|| self.now());
        let current = self.current()?;
        self.check_base(changeset, &current)?;
        let context = current.context(now.as_ref());
        let status = match changeset::apply_all(&current.state, &changeset.operations, &context)? {
            Some(made) => {
                // The rules that commit asks when it is applied: whether it may be made, and why it
                // is risky.
                let heard = current.ports.as_ref().map(Ports::heard).unwrap_or_default();
                let change = rules::Change {
                    before: &current.state,
                    after: &made.state,
                    rollback: false,
                    caller: current.device(caller),
                    heard: &heard,
                };
                let risky = rules::check(&change)? == Verdict::Risky;
                PreviewStatus {
                    diff: changeset::diff(&current.state, &made.state, &context, &self.online()),
                    summary: Some(made.summary),
                    warnings: rules::warnings(&change),
                    risky,
                    // Every change made while a window is open joins it (see `commit_change`).
                    joins: self.confirm_window()?,
                }
            }
            None => PreviewStatus { summary: None, diff: vec![], warnings: vec![], risky: false, joins: None },
        };
        Ok(Preview { spec: ChangesetSpec { base: current.revision, ..changeset.clone() }, status })
    }

    /// Applies a changeset: every one of its operations, in order, all or none, saved as one
    /// revision through [`Engine::make`], like any single change, so the rules and the confirm
    /// window apply to it the same way. The HAL is handed what follows, and clients hear every
    /// device, access group, WAN and schedule that changed.
    ///
    /// `caller` is the device the request comes from, when the core can tell.
    pub async fn apply(
        &self,
        changeset: &ChangesetSpec,
        by: Option<Author>,
        caller: Option<&DeviceId>,
    ) -> Result<AppliedChangeset, Error> {
        let mut conn = self.connection.lock().await;
        let fresh = self.read_clock_for(&conn, &changeset.operations).await;
        let now = fresh.as_ref().map(|r| r.now.clone()).or_else(|| self.now());
        let current = self.current()?;
        self.check_base(changeset, &current)?;
        let before = &current.state;
        let applied = |revision, pending| AppliedChangeset {
            spec: changeset.clone(),
            status: AppliedStatus { revision, pending },
        };
        let made = changeset::apply_all(before, &changeset.operations, &current.context(now.as_ref()))?;
        let Some(Made { state, summary }) = made else {
            return Ok(applied(None, None));
        };
        let change = Change { before, after: &state, summary, by, caller, rollback: false };
        self.make(&mut conn, change, &changeset.operations, fresh).await?;
        // Under the connection lock nothing else saves a revision, so the newest is this one.
        let revision = match before.activated {
            true => self.store().latest_revisions(None, 1)?.pop(),
            false => None,
        };
        let pending = self
            .confirm_window()?
            .filter(|window| revision.as_ref().is_some_and(|r| window.status.revisions.contains(r)));
        Ok(applied(revision, pending))
    }

    /// What a changeset is worked out on: the current state, the revision it is (`None` before
    /// Activate), and what the appliance observes now.
    pub(super) fn current(&self) -> Result<Current, Error> {
        let checks = self.checks().clone();
        let readings = self.readings().clone();
        let handed_over = self.handed_over().clone();
        let plugins = self.known_plugins()?;
        let store = self.store();
        Ok(Current {
            state: store.state()?,
            revision: store.latest_revisions(None, 1)?.pop().map(|r| r.id),
            seen: store.seen_devices()?,
            ports: self.ports().clone(),
            infrastructure: store.seen_infrastructure()?,
            checks,
            readings,
            handed_over,
            last_own_group: store.last_own_group()?,
            icons: store.icons()?,
            catalog: self.catalog().clone(),
            plugins,
        })
    }

    /// Refuses a changeset previewed against a revision (its `base`) once anything it touches has
    /// changed since; one with no `base` applies to whatever is there now.
    pub(super) fn check_base(&self, changeset: &ChangesetSpec, current: &Current) -> Result<(), Error> {
        let Some(base) = changeset.base else { return Ok(()) };
        let previewed = self.store().revision_state(base)?.ok_or_else(|| no_revision(base))?;
        Ok(changeset::check_unchanged(&changeset.operations, base, &previewed, &current.state)?)
    }
}

/// What a changeset is worked out on (see [`Engine::current`]).
pub(super) struct Current {
    pub(super) state: state::State,
    /// The newest revision: the one the current state is. `None` before Activate.
    pub(super) revision: Option<RevisionId>,
    pub(super) seen: Vec<SeenDevice>,
    pub(super) ports: Option<Ports>,
    pub(super) infrastructure: Vec<SeenInfrastructure>,
    pub(super) checks: Checks,
    pub(super) readings: Readings,
    pub(super) handed_over: derive::HandedOver,
    /// The highest number an access group an owner created ever had ([`Store::last_own_group`]).
    pub(super) last_own_group: u32,
    /// The uploaded images the store keeps, by hash.
    pub(super) icons: std::collections::BTreeSet<String>,
    pub(super) catalog: adoption::Catalog,
    pub(super) plugins: crate::plugins::Known,
}

impl Current {
    /// The device `id` as the appliance has seen it; `None` for no device, or one it hasn't seen.
    pub(super) fn device(&self, id: Option<&DeviceId>) -> Option<&SeenDevice> {
        self.seen.iter().find(|seen| Some(&seen.id) == id)
    }

    /// What the operations read besides the state, with `now`, the time they are worked out at.
    pub(super) fn context<'a>(&'a self, now: Option<&'a Zoned>) -> changeset::Context<'a> {
        changeset::Context {
            seen: &self.seen,
            ports: self.ports.as_ref(),
            now,
            infrastructure: &self.infrastructure,
            checks: Some(&self.checks),
            readings: Some(&self.readings),
            handed_over: Some(&self.handed_over),
            last_own_group: self.last_own_group,
            icons: Some(&self.icons),
            catalog: Some(&self.catalog),
            plugins: Some(&self.plugins),
        }
    }
}
