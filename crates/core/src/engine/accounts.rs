//! Accounts and sessions: signing in, the recovery sign-in, the admin password and changing it.

use super::*;

/// The longest User-Agent the core keeps of a browser someone signed in from (#224), in characters.
const MAX_USER_AGENT: usize = 512;

impl Engine {
    /// The account signed in by the session with this token, if it is one.
    pub fn session_account(&self, token: &str) -> Result<Option<AccountId>, Error> {
        Ok(self.store().session_account(&credentials::token_hash(token))?)
    }

    pub fn account(&self, id: &AccountId) -> Result<Account, Error> {
        let state = self.store().state()?;
        let account = state.accounts.get(id).ok_or_else(|| no_account(id))?;
        Ok(derive::account(id, account))
    }

    pub fn accounts(&self) -> Result<Vec<Account>, Error> {
        Ok(self.store().state()?.accounts.iter().map(|(id, account)| derive::account(id, account)).collect())
    }

    /// Gives an account a new password, and ends every session of it but the one that changes it
    /// (`session`, its token), with the sign-ins handed over: a password is changed to shut out whoever
    /// has the old one. From Activate on it takes the `current` one too: else whoever finds a browser
    /// signed in could shut the owner out.
    pub async fn change_password(
        &self,
        id: &AccountId,
        password: &str,
        current: Option<&str>,
        by: Option<Author>,
        session: Option<&str>,
    ) -> Result<Account, Error> {
        state::check_password(password)?;
        if self.activated()? {
            let hash = self.store().state()?.accounts.get(id).ok_or_else(|| no_account(id))?.password_hash.clone();
            let Some(current) = current else {
                return Err(Refusal::invalid("current_password_needed", "Type the current admin password too.").into());
            };
            if !self.password_matches(current, &hash).await {
                return Err(Refusal::wrong_password().into());
            }
        }
        let account = self.set_password(id, password, format!("Changed the password of {id}"), by, session).await?;
        self.keep_readable(id, password);
        tracing::info!("the password of account {id} was changed: its other sessions ended");
        Ok(account)
    }

    /// Gives account `id` `password`, the one way a password is changed: a change people made, a
    /// revision from Activate on, with `summary` in History. Its sessions but `session` end with it, before
    /// anything waits on the HAL, and so do the sign-ins handed over.
    async fn set_password(
        &self,
        id: &AccountId,
        password: &str,
        summary: String,
        by: Option<Author>,
        session: Option<&str>,
    ) -> Result<Account, Error> {
        if !self.store().state()?.accounts.contains_key(id) {
            return Err(no_account(id).into());
        }
        let hash = self.hash_password(password).await;
        let mut conn = self.connection.lock().await;
        let before = self.store().state()?;
        let mut state = before.clone();
        let saved = state.accounts.get_mut(id).ok_or_else(|| no_account(id))?;
        saved.password_hash = hash;
        let account = derive::account(id, saved);
        let change = Change { before: &before, after: &state, summary, by, caller: None, rollback: false };
        self.commit_change(&mut conn, change, &[]).await?;
        match session {
            Some(token) => self.store().end_other_sessions_of(id, &credentials::token_hash(token))?,
            None => self.store().end_sessions_of(id)?,
        }
        self.handoffs().retain(|_, handoff| handoff.account != *id);
        self.finish(&mut conn, &before, &state, None).await?;
        Ok(account)
    }

    /// Development only (ADR 0008): keeps `password` readable when it is the admin password, the root
    /// account's, and the core was told to keep it ([`Engine::keeps_admin_password`]). The log never
    /// holds the password.
    fn keep_readable(&self, id: &AccountId, password: &str) {
        if let Some(kept) = self.kept.get()
            && *id == AccountId::root()
            && let Err(e) = kept.keep(password)
        {
            tracing::warn!("the admin password couldn't be kept readable in {}: {e}", kept.file().display());
        }
    }

    /// Development only (ADR 0008): what the channel on the box answers when asked for the admin
    /// password, from a core told to keep it readable ([`Engine::keeps_admin_password`]).
    ///
    /// - **Fetch** answers the copy kept, once it checks against the admin password's hash: a
    ///   password saved before the core kept it, or brought back by a rollback or a restore, is not
    ///   kept, and the answer says so.
    /// - **Reset** gives the root account a new random password, as the owner changing it would: a
    ///   revision from Activate on, by root on the command line, refused while no HAL is connected
    ///   then, as any change is. Every session of root ends, and so does every sign-in handed over: whoever forgot the password signs in again with the new one.
    ///   The copy is the new password.
    ///
    /// Either is refused before the admin password is saved.
    pub async fn kept_password(&self, request: kept_password::Request) -> Answer {
        let Some(kept) = self.kept.get() else {
            return Answer::Refused("This core keeps no admin password.".into());
        };
        let root = AccountId::root();
        let hash = match self.store().state() {
            Ok(state) => state.accounts.get(&root).map(|account| account.password_hash.clone()),
            Err(e) => return Answer::Refused(e.to_string()),
        };
        let Some(hash) = hash else {
            return Answer::Refused("No admin password is saved yet: save one on the router's first page.".into());
        };
        match request {
            kept_password::Request::Fetch => match kept.read() {
                Ok(Some(password)) if self.password_matches(&password, &hash).await => Answer::Password(password),
                Ok(_) => Answer::NotKept("The admin password isn't kept: reset it.".into()),
                Err(e) => Answer::Refused(format!("{}: {e}", kept.file().display())),
            },
            kept_password::Request::Reset => match self.reset_password(&root).await {
                Ok(password) => Answer::Password(password),
                Err(e) => Answer::Refused(e.to_string()),
            },
        }
    }

    /// Gives `id` a new random password, ends its sessions and its sign-ins handed over, and keeps
    /// the new one readable ([`Engine::kept_password`]).
    async fn reset_password(&self, id: &AccountId) -> Result<String, Error> {
        let password = adoption::admin_password(random::below);
        let by = Author { account: id.clone(), via: Via::Cli };
        let summary = format!("Reset the password of {id} on the box itself, for development");
        self.set_password(id, &password, summary, Some(by), None).await?;
        self.keep_readable(id, &password);
        tracing::warn!("the password of account {id} was reset on the box itself, for development: its sessions ended");
        Ok(password)
    }

    /// Someone signed in from `device` (the device the request came from, when the core can tell)
    /// with a browser that names itself `user_agent` (#224), which tells the system the device likely
    /// runs: it is kept with the device, without control characters and at most 512 of them, and
    /// clients hear of the device when that changed what they see.
    pub async fn signed_in_with(&self, device: Option<&DeviceId>, user_agent: Option<&str>) -> Result<(), Error> {
        let agent: String =
            user_agent.unwrap_or_default().chars().filter(|c| !c.is_control()).take(MAX_USER_AGENT).collect();
        let (Some(device), agent) = (device, agent.trim()) else {
            return Ok(());
        };
        if agent.is_empty() {
            return Ok(());
        }
        let _conn = self.connection.lock().await;
        let before = self.shown()?;
        if self.store().record_browser(device, agent)? {
            self.announce_all(before.changes(self.shown()?));
        }
        Ok(())
    }

    /// `device` is the device the request comes from, when the core can tell: the session is
    /// started on it, and ends should another device take setup over from it.
    ///
    /// A sign-in and a refused one are logged, by the account and the device, never with the
    /// password or the session's token.
    pub async fn sign_in(&self, id: &AccountId, password: &str, device: Option<&DeviceId>) -> Result<String, Error> {
        let hash = {
            let state = self.store().state()?;
            let Some(account) = state.accounts.get(id) else {
                // The id is whatever the request named, so it is quoted.
                tracing::info!("a sign-in to account {:?} {} was refused: there is no such account", id.0, on(device));
                return Err(no_account(id).into());
            };
            account.password_hash.clone()
        };
        if !self.password_matches(password, &hash).await {
            tracing::info!("a sign-in to account {id} {} was refused: wrong password", on(device));
            return Err(Refusal::wrong_password().into());
        }
        if let Some(device) = device
            && self.activated()?
            && self.recovery_open(Some(device)).await?
        {
            self.recover(device, id).await?;
        }
        let (token, token_hash) = credentials::new_session();
        {
            let mut store = self.store();
            // The password may have been changed while this one was checked, which ended every session.
            if store.state()?.accounts.get(id).is_none_or(|account| account.password_hash != hash) {
                return Err(Refusal::wrong_password().into());
            }
            store.add_session(&token_hash, id, device)?;
        }
        tracing::info!("account {id} signed in {}", on(device));
        Ok(token)
    }

    /// The recovery sign-in: `device`, alone with the box soon after it booted, signed in to
    /// `account`, so it moves into Home, resumed, as the owner's trusted device. Everything else is
    /// kept. It is a revision by that account, which History lists. A move the rules refuse (Home has
    /// no management access) is logged and left: the device still reaches the management while the
    /// recovery lasts.
    pub(super) async fn recover(&self, device: &DeviceId, account: &AccountId) -> Result<(), Error> {
        let mut conn = self.connection.lock().await;
        let (seen, before) = {
            let store = self.store();
            (store.seen_devices()?, store.state()?)
        };
        let patch = DeviceSpecPatch { group: Some(GroupId::home()), paused: Some(false), ..Default::default() };
        let operation = Operation::UpdateDevice { id: device.clone(), spec: patch };
        let context = changeset::Context { seen: &seen, ..Default::default() };
        let Some(Made { state, summary }) = operation.apply(&before, &context)? else {
            return Ok(());
        };
        let by = Author { account: account.clone(), via: Via::Web };
        let summary = format!("{summary}, signing in on it alone with the router");
        let change =
            Change { before: &before, after: &state, summary, by: Some(by), caller: Some(device), rollback: false };
        match self.make(&mut conn, change, &[], None).await {
            Err(Error::Refused(refusal)) => {
                tracing::warn!("the recovery sign-in couldn't move {device} into Home: {refusal}");
                Ok(())
            }
            made => {
                made?;
                tracing::warn!("{device} signed in alone with the box, and is in Home now");
                Ok(())
            }
        }
    }

    /// Saves the admin password, which creates the root account, and starts a session for the
    /// browser that saved it. It answers with the account and the new session's token. Refused
    /// when the root account exists already: from then on its password is changed, not saved.
    ///
    /// `caller` is the device the request comes from, when the core can tell: it claims setup
    /// ([`rules::claim`]), as a takeover would, and its session is started on it. From now on it
    /// drives setup, is placed in Home, and alone has the internet until Activate; clients hear of
    /// it. Saved from no device the core can tell, nobody drives setup.
    ///
    /// `time_zone` is the time zone of the browser that saves it, sent without asking: from now on
    /// the appliance tells the time of day in it (UTC until then), and clients hear of every
    /// schedule and access group that it changes. Refused when the time zone database doesn't know
    /// it, and then nothing is saved.
    pub async fn save_password(
        &self,
        password: &str,
        time_zone: Option<&str>,
        caller: Option<&DeviceId>,
    ) -> Result<(Account, String), Error> {
        state::check_password(password)?;
        time_zone.map(state::check_time_zone).transpose()?;
        let hash = self.hash_password(password).await;
        let mut conn = self.connection.lock().await;
        let (account, token, before, state, setup) = {
            let mut store = self.store();
            let before = store.state()?;
            let seen = store.seen_devices()?;
            let caller = seen.iter().find(|seen| Some(&seen.id) == caller);
            let mut state = rules::claim(&before, caller);
            let root = AccountId::root();
            if state.accounts.contains_key(&root) {
                return Err(Refusal::conflict(
                    "password_saved",
                    "The admin password is saved already. Change it on the root account instead.",
                )
                .into());
            }
            let saved = state::Account { role: Role::Owner, password_hash: hash };
            let account = derive::account(&root, &saved);
            state.accounts.insert(root.clone(), saved);
            if let Some(zone) = time_zone {
                state.time_zone = Some(zone.to_owned());
            }
            store.save_state(&state)?;
            let (token, token_hash) = credentials::new_session();
            store.add_session(&token_hash, &root, caller.map(|device| &device.id))?;
            tracing::info!(
                "the admin password is saved: account {root} signed in {}",
                on(caller.map(|device| &device.id))
            );
            let setup = derive::setup(&state, &store.wizard_place()?, self.lan_ports());
            (account, token, before, state, setup)
        };
        self.keep_readable(&AccountId::root(), password);
        // Clients hear of the device that claimed setup, now in Home, and of what the time zone changed,
        // then of setup.
        self.finish(&mut conn, &before, &state, None).await?;
        self.announce(Changed::Setup(setup));
        Ok((account, token))
    }

    /// A password's hash, worked out on a thread for blocking work: it takes tens of milliseconds of
    /// CPU, which would hold up other requests on the threads that serve them. At most
    /// [`HASHES_AT_ONCE`] at a time.
    pub(super) async fn hash_password(&self, password: &str) -> String {
        let _turn = self.hashing.acquire().await.expect("the semaphore is never closed");
        let password = password.to_owned();
        tokio::task::spawn_blocking(move || credentials::hash_password(&password)).await.expect("hashing never panics")
    }

    /// Whether `password` is the one `hash` was made from, worked out as [`Engine::hash_password`] is.
    pub(super) async fn password_matches(&self, password: &str, hash: &str) -> bool {
        let _turn = self.hashing.acquire().await.expect("the semaphore is never closed");
        let (password, hash) = (password.to_owned(), hash.to_owned());
        tokio::task::spawn_blocking(move || credentials::password_matches(&password, &hash))
            .await
            .expect("checking never panics")
    }
}

/// How many password hashes the engine works out at once. Each takes 19 MiB of memory and tens of
/// milliseconds of CPU, and signing in needs no session, so without a limit anyone on the network
/// could start enough sign-ins at once to run a small router out of memory. Past the limit, a
/// sign-in waits its turn.
pub(super) const HASHES_AT_ONCE: usize = 2;

/// Where a request came from, as a sign-in's log line says it: `on device 3`.
pub(super) fn on(device: Option<&DeviceId>) -> String {
    match device {
        Some(device) => format!("on device {device}"),
        None => "on a device the router can't tell".into(),
    }
}

pub(super) fn no_account(id: &AccountId) -> Refusal {
    Refusal::not_found("no_such_account", format!("There is no account {id}."))
}

/// How long a handed-over sign-in lasts ([`Engine::hand_off`]): long enough for a device to take its
/// address in its new subnet after a move (within 5 minutes, see [`crate::moves`]), which the page
/// that asked for it renews before then while it waits.
pub const HANDOFF_LASTS: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// A sign-in a page hands to itself at another of the router's addresses (#195): the hash of its
/// token, the account it signs in to, and until when, by the core's own monotonic clock.
#[derive(Debug)]
pub(super) struct Handoff {
    hash: String,
    account: AccountId,
    until: std::time::Instant,
}

impl Engine {
    fn handoffs(&self) -> MutexGuard<'_, BTreeMap<DeviceId, Handoff>> {
        // Every change to it is one whole call, so a poisoned lock is still safe to use.
        self.handoffs.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A sign-in to `account` for `device` to hand to a page of its own at the router's address in
    /// its new subnet, where the browser holds no session, since a session's cookie belongs to the
    /// address it was set at (#195): a one-time token, which [`Engine::sign_in_handed`] takes once,
    /// from the same device, within [`HANDOFF_LASTS`]. The core keeps only its hash, in memory, and
    /// one per device: a new one replaces the last. Refused (422 `unknown_device`) when the router
    /// can't tell the device, since then nothing binds it.
    pub fn hand_off(&self, account: &AccountId, device: Option<&DeviceId>) -> Result<String, Error> {
        let device = device.ok_or_else(|| {
            Refusal::invalid(
                "unknown_device",
                "The router can't tell which device this is, so it can't keep it signed in at another address.",
            )
        })?;
        let (token, hash) = credentials::new_session();
        let until = std::time::Instant::now() + HANDOFF_LASTS;
        self.handoffs().insert(device.clone(), Handoff { hash, account: account.clone(), until });
        tracing::info!("account {account} got a sign-in to hand over {}", on(Some(device)));
        Ok(token)
    }

    /// Signs in to account `id` with a sign-in handed over ([`Engine::hand_off`]): a new session for
    /// the device, as with the password, when `token` is one handed to this same `device` for `id`
    /// that hasn't run out. It is used up whatever the answer, so a token works once, and one that
    /// reached another device is no use there or after; refused (401 `handoff_refused`) otherwise.
    pub fn sign_in_handed(&self, id: &AccountId, token: &str, device: Option<&DeviceId>) -> Result<String, Error> {
        let hash = credentials::token_hash(token);
        let handed = {
            let mut handoffs = self.handoffs();
            let to = handoffs.iter().find(|(_, handoff)| handoff.hash == hash).map(|(to, _)| to.clone());
            to.and_then(|to| handoffs.remove(&to).map(|handoff| (to, handoff)))
        };
        let why = match &handed {
            None => Some("there is no such sign-in, or it was used"),
            Some((to, _)) if Some(to) != device => Some("it was handed to another device"),
            Some((_, handoff)) if handoff.account != *id => Some("it was handed for another account"),
            Some((_, handoff)) if std::time::Instant::now() >= handoff.until => Some("it ran out"),
            Some(_) => None,
        };
        if let Some(why) = why {
            tracing::info!("a sign-in to account {:?} handed over {} was refused: {why}", id.0, on(device));
            return Err(Refusal::wrong(
                "handoff_refused",
                "The router's address changed, and the sign-in can't be carried over. Sign in again.",
            )
            .into());
        }
        if !self.store().state()?.accounts.contains_key(id) {
            return Err(no_account(id).into());
        }
        let (token, token_hash) = credentials::new_session();
        self.store().add_session(&token_hash, id, device)?;
        tracing::info!("account {id} signed in {} with a sign-in handed over", on(device));
        Ok(token)
    }
}
