//! Keeps tailscaled as the owner wants it: it looks at tailscaled every few seconds, and at once when
//! the settings change, changes the preferences that aren't as wanted, asks for a link to sign in with
//! when one is needed, and keeps how it is for the core to ask. It starts from what tailscaled says each
//! time, so it doesn't matter which of the two was started again.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use tokio::sync::Notify;
use wrenway_plugin::{Configuration, Info, Plugin, Status, async_trait};

use crate::{
    local_api::{ApiError, LocalApi},
    tailnet::{Seen, Wanted, Watch},
};

const EVERY: Duration = Duration::from_secs(3);

/// How long tailscaled may leave every call unanswered before it is given up, and started again.
const DEAF_FOR: Duration = Duration::from_secs(60);

pub struct Keeper {
    tailscaled: LocalApi,
    /// What the owner chose, once the core has said it.
    wanted: Mutex<Option<Wanted>>,
    changed: Notify,
    shown: Mutex<Status>,
    /// Another control server than Tailscale's own, for tests ([`crate::CONTROL`]).
    control: Option<String>,
}

impl Keeper {
    pub fn new(tailscaled: LocalApi, control: Option<String>) -> Self {
        let shown = Mutex::new(Status::well("Starting"));
        Keeper { tailscaled, wanted: Mutex::default(), changed: Notify::new(), shown, control }
    }

    /// Goes on until tailscaled doesn't answer any more.
    pub async fn keep(&self) {
        let mut watch = Watch::default();
        let mut answered = Instant::now();
        loop {
            // Before the core has said what is wanted, tailscaled runs as it was last set.
            let wanted = lock(&self.wanted).clone();
            if let Some(wanted) = wanted {
                match self.look(&wanted, &mut watch).await {
                    Ok(status) => {
                        answered = Instant::now();
                        *lock(&self.shown) = status;
                    }
                    Err(e) => {
                        tracing::warn!("{e}");
                        match e {
                            ApiError::NoAnswer(_) if answered.elapsed() > DEAF_FOR => return,
                            ApiError::NoAnswer(_) => {}
                            ApiError::Refused(_) => {
                                answered = Instant::now();
                                *lock(&self.shown) = Status::problem("Tailscale can't be set up");
                            }
                        }
                    }
                }
            } else {
                answered = Instant::now();
            }
            tokio::select! {
                () = tokio::time::sleep(EVERY) => {}
                () = self.changed.notified() => {}
            }
        }
    }

    async fn look(&self, wanted: &Wanted, watch: &mut Watch) -> Result<Status, ApiError> {
        let prefs = self.tailscaled.get("prefs").await?;
        if let Some(control) = self.control.as_ref().filter(|control| prefs["ControlURL"] != **control) {
            self.use_control(control, prefs).await?;
            return Ok(Status::well("Connecting"));
        }
        if let Some(change) = wanted.change(&prefs) {
            self.tailscaled.tell("PATCH", "prefs", Some(&change)).await?;
        }
        let seen = self.tailscaled.get("status?peers=false").await?;
        let seen: Seen = serde_json::from_value(seen).unwrap_or_else(|e| {
            tracing::warn!("tailscaled's status can't be read: {e}");
            Seen::default()
        });
        let now = Instant::now();
        if watch.asks_for_a_link(&seen, now) {
            self.tailscaled.tell("POST", "login-interactive", None).await?;
        }
        Ok(watch.status(&seen, wanted, now))
    }

    /// Starts tailscaled's side of it again with the control server `control`, the one preference it
    /// takes only so.
    async fn use_control(&self, control: &str, mut prefs: Value) -> Result<(), ApiError> {
        prefs["ControlURL"] = json!(control);
        self.tailscaled.tell("POST", "start", Some(&json!({ "UpdatePrefs": prefs }))).await?;
        self.changed.notify_one();
        Ok(())
    }
}

/// The plugin, as the core calls it: what the keeper was told, and what it saw.
pub struct Tailscale(pub Arc<Keeper>);

#[async_trait]
impl Plugin for Tailscale {
    fn info(&self) -> Info {
        Info { id: crate::ID.into(), version: env!("CARGO_PKG_VERSION").into() }
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        *lock(&self.0.wanted) = Some(Wanted::of(&configuration));
        self.0.changed.notify_one();
        Ok(())
    }

    async fn status(&self) -> Status {
        lock(&self.0.shown).clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
