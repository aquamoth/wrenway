//! Keeps tailscaled as the owner wants it: it looks at tailscaled every few seconds, and at once when
//! the settings change, changes the preferences that aren't as wanted, asks for a link to sign in with
//! when one is needed, and keeps how it is for the core to ask. It starts from what tailscaled says each
//! time, so it doesn't matter which of the two was started again.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::{sync::Notify, time::Instant};
use wrenway_plugin::{Configuration, Info, Plugin, Status, async_trait};

use crate::{
    local_api::{ApiError, LocalApi},
    tailnet::{Seen, Wanted, Watch},
};

const EVERY: Duration = Duration::from_secs(3);

/// How long tailscaled may leave every call unanswered before the owner is told.
const TOLD_AFTER: Duration = Duration::from_secs(10);

/// How long before it is given up, and started again. This plugin ends then, and must well within the
/// minute an update of it is on trial, so that a tailscaled that hangs is undone.
const DEAF_FOR: Duration = Duration::from_secs(30);

pub struct Keeper {
    tailscaled: LocalApi,
    /// What the owner chose, once the core has said it.
    wanted: Mutex<Option<Wanted>>,
    changed: Notify,
    shown: Mutex<Status>,
    /// Another control server than Tailscale's own, for tests ([`crate::CONTROL`]).
    control: Option<String>,
}

/// Why a look failed.
enum Trouble {
    Api(ApiError),
    /// tailscaled goes on with what the owner no longer wants, and can't be told to stop.
    Unstoppable(ApiError),
}

impl From<ApiError> for Trouble {
    fn from(e: ApiError) -> Self {
        Trouble::Api(e)
    }
}

impl Keeper {
    pub fn new(tailscaled: LocalApi, control: Option<String>) -> Self {
        let shown = Mutex::new(Status::well("Starting"));
        Keeper { tailscaled, wanted: Mutex::default(), changed: Notify::new(), shown, control }
    }

    /// Waits until the core has said what is wanted.
    pub async fn told(&self) {
        while lock(&self.wanted).is_none() {
            self.changed.notified().await;
        }
    }

    /// Goes on until tailscaled doesn't answer any more, or does what it shouldn't.
    pub async fn keep(&self) {
        let mut watch = Watch::default();
        let mut answered = Instant::now();
        loop {
            let wanted = lock(&self.wanted).clone().unwrap_or_default();
            match self.look(&wanted, &mut watch).await {
                Ok(status) => {
                    answered = Instant::now();
                    *lock(&self.shown) = status;
                }
                Err(Trouble::Unstoppable(e)) => return tracing::error!("it can't be set as wanted, nor stopped: {e}"),
                Err(Trouble::Api(e)) => {
                    tracing::warn!("{e}");
                    match e {
                        ApiError::NoAnswer(_) if answered.elapsed() > DEAF_FOR => return,
                        ApiError::NoAnswer(_) if answered.elapsed() > TOLD_AFTER => {
                            *lock(&self.shown) = Status::problem("Tailscale doesn't answer");
                        }
                        ApiError::NoAnswer(_) => {}
                        ApiError::Refused(_) | ApiError::Strange(_) => {
                            answered = Instant::now();
                            *lock(&self.shown) = Status::problem("Tailscale can't be set up");
                        }
                    }
                }
            }
            tokio::select! {
                () = tokio::time::sleep(EVERY) => {}
                () = self.changed.notified() => {}
            }
        }
    }

    async fn look(&self, wanted: &Wanted, watch: &mut Watch) -> Result<Status, Trouble> {
        let prefs = self.tailscaled.get("prefs").await?;
        if let Some(control) = self.control.as_ref().filter(|control| prefs["ControlURL"] != **control) {
            self.use_control(control, prefs).await?;
            return Ok(Status::well("Connecting"));
        }
        let offered = watch.offered(wanted);
        if let Err(e) = self.set(&offered, prefs).await {
            // Else it went on with what was chosen before, such as a group that no longer is.
            return Err(match e {
                ApiError::NoAnswer(_) => Trouble::Api(e),
                _ if self.stops().await => Trouble::Api(e),
                _ => Trouble::Unstoppable(e),
            });
        }
        let mut seen: Seen = self.status("status?peers=false").await?;
        if wanted.waits_for_a_subnet(&seen) {
            // Another machine may serve it. The list of them can be long, so it is asked for only then, and
            // one that can't be read is as good as none.
            seen.others = self.status("status").await.unwrap_or_default();
        }
        let now = Instant::now().into_std();
        if watch.asks_for_a_link(&seen, now) {
            self.tailscaled.tell("POST", "login-interactive", None).await?;
        }
        Ok(watch.status(&seen, wanted, now, Timestamp::now()))
    }

    /// Makes `prefs`, tailscaled's preferences, what is wanted.
    async fn set(&self, wanted: &Wanted, mut prefs: Value) -> Result<(), ApiError> {
        while let Some(change) = wanted.change(&prefs) {
            prefs = self.tailscaled.tell("PATCH", "prefs", Some(&change)).await?;
            // It passes over a preference it doesn't know, and still says that all is well.
            let left = wanted.change(&prefs).unwrap_or_default();
            if left.as_object().is_some_and(|left| left.keys().any(|name| !change[name].is_null())) {
                return Err(ApiError::Strange(format!("it doesn't take {left}")));
            }
        }
        Ok(())
    }

    /// Whether tailscaled stops: it stays signed in, and serves nobody.
    async fn stops(&self) -> bool {
        let stop = json!({ "WantRunning": false, "WantRunningSet": true });
        self.tailscaled.tell("PATCH", "prefs", Some(&stop)).await.is_ok_and(|prefs| prefs["WantRunning"] == false)
    }

    async fn status<T: DeserializeOwned>(&self, what: &str) -> Result<T, ApiError> {
        let status = self.tailscaled.get(what).await?;
        serde_json::from_value(status).map_err(|e| ApiError::Strange(format!("its status: {e}")))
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

#[cfg(test)]
mod tests {
    use tokio::{net::UnixListener, time::sleep_until};

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_tailscaled_that_never_answers_is_shown_and_given_up_within_a_trial() {
        let dir = tempfile::tempdir().unwrap();
        let _deaf = UnixListener::bind(dir.path().join("deaf")).unwrap();
        for socket in ["deaf", "never made"] {
            let tailscaled = LocalApi::new(dir.path().join(socket));
            let plugin = Tailscale(Arc::new(Keeper::new(tailscaled, None)));
            plugin.configure(Configuration::default()).await.unwrap();
            let start = Instant::now();
            let given_up = async {
                plugin.0.keep().await;
                start.elapsed()
            };
            let shown = async {
                sleep_until(start + Duration::from_secs(9)).await;
                assert_eq!(plugin.status().await, Status::well("Starting"), "{socket}: it may be slow");
                sleep_until(start + Duration::from_secs(20)).await;
                assert_eq!(plugin.status().await, Status::problem("Tailscale doesn't answer"), "{socket}");
            };
            let (after, ()) = tokio::join!(given_up, shown);
            assert!((30..45).contains(&after.as_secs()), "{socket}: {after:?}");
        }
    }
}
