//! Accounts and sessions: signing in, the recovery sign-in, the admin password and changing it.

use super::*;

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

    /// Gives an account a new password. Every session stays signed in.
    pub async fn change_password(&self, id: &AccountId, password: &str, by: Option<Author>) -> Result<Account, Error> {
        state::check_password(password)?;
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
        let summary = format!("Changed the password of {id}");
        let change = Change { before: &before, after: &state, summary, by, caller: None, rollback: false };
        self.make(&mut conn, change, &[], None).await?;
        Ok(account)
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
        self.store().add_session(&token_hash, id, device)?;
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
            let setup = derive::setup(&state, &store.wizard_place()?);
            (account, token, before, state, setup)
        };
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
