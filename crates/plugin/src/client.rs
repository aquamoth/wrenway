//! The core's end of the socket. A plugin is trusted with nothing: it may hang, flood, talk nonsense
//! or go away at any moment, and all that comes of it is a [`CallError`].

use std::{
    sync::{Mutex, MutexGuard},
    time::Duration,
};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};
use wrenway_varlink::{Endpoint, Stream};

use crate::{Configuration, Info, NAME, Status, shown::line};

/// How long a plugin has to answer a call, connecting and configuring it included. systemd holds the
/// socket of one that is starting, so its first call waits for it.
pub const CALL_TIME_LIMIT: Duration = Duration::from_secs(10);

/// The longest answer read from a plugin, in bytes. zlink's client takes 100 MB, and file descriptors
/// besides, so this one reads the bytes itself.
pub const MOST_ANSWER: usize = 64 * 1024;

/// Why a call to a plugin didn't work. Whatever of it the plugin said is one line, cleaned.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    /// Nothing answers there, or it went away.
    #[error("it can't be reached: {0}")]
    Unreachable(String),
    /// It didn't answer in time.
    #[error("it didn't answer within {0:?}")]
    Late(Duration),
    /// It answered more than [`MOST_ANSWER`].
    #[error("it answered more than {MOST_ANSWER} bytes")]
    TooLong,
    /// Another plugin or another version answers there, as it says itself: its update, or its roll back,
    /// that the caller hasn't heard of yet.
    #[error("another answers there: {0}")]
    Another(String),
    /// It answered something that isn't the interface.
    #[error("its answer isn't the interface's: {0}")]
    Garbage(String),
    /// It answered that it failed.
    #[error("it failed: {0}")]
    Failed(String),
}

/// One version of a plugin on the far end of its socket. Another version gets another client, for each
/// is sent only the settings it knows.
///
/// Its calls share one connection, opened at the first, and again once it broke or the settings
/// changed. A new connection starts the same way each time: the plugin says which it is, then it is
/// configured. So a plugin that was started again behind the same socket is never asked anything before
/// it has its settings, and another version that was started there never gets these.
///
/// The settings wait for that first answer for one reason more. systemd holds a socket while its plugin
/// starts or hangs, and with it all that was written on connections given up since. The plugin takes
/// them in any order, so settings left there could win over newer ones; now nothing but a question is
/// left there.
pub struct Client {
    endpoint: Endpoint,
    expected: Info,
    time_limit: Duration,
    /// What the plugin is to run with, and how many times that has changed.
    wanted: Mutex<(u64, Configuration)>,
    /// The connection between two calls. A call takes it out and puts it back once answered, so one
    /// that runs out of time, or is dropped, takes it along: its answer could still come, and the next
    /// call would read it as its own.
    kept: tokio::sync::Mutex<Option<Open>>,
}

/// An open connection to the version expected, configured.
struct Open {
    stream: Stream,
    /// Which configuration the plugin took over it, by the count in [`Client::wanted`].
    configured: u64,
}

impl Client {
    /// The plugin at `endpoint`, which is to be `expected` and run with `configuration`. Nothing is
    /// sent before the first call.
    pub fn new(endpoint: Endpoint, expected: Info, configuration: Configuration) -> Self {
        Client {
            endpoint,
            expected,
            time_limit: CALL_TIME_LIMIT,
            wanted: Mutex::new((0, configuration)),
            kept: tokio::sync::Mutex::new(None),
        }
    }

    /// The same plugin, with another time limit on each call than [`CALL_TIME_LIMIT`]: for tests.
    pub fn with_time_limit(self, time_limit: Duration) -> Self {
        Client { time_limit, ..self }
    }

    /// Has the plugin run with `configuration` from now on. When the call fails, it still gets it
    /// before the next.
    pub async fn configure(&self, configuration: Configuration) -> Result<(), CallError> {
        {
            let mut wanted = self.wanted();
            *wanted = (wanted.0 + 1, configuration);
        }
        self.timed(None).await.map(|_| ())
    }

    /// How the plugin is now, as the owner may see it ([`Status::shown`]).
    pub async fn status(&self) -> Result<Status, CallError> {
        parse(self.timed(Some("Status")).await?).map(Status::shown)
    }

    fn wanted(&self) -> MutexGuard<'_, (u64, Configuration)> {
        self.wanted.lock().expect("the configuration's lock")
    }

    /// Calls `method`, or none, on a configured connection, within the time limit.
    async fn timed(&self, method: Option<&str>) -> Result<Value, CallError> {
        timeout(self.time_limit, self.call(method)).await.unwrap_or(Err(CallError::Late(self.time_limit)))
    }

    async fn call(&self, method: Option<&str>) -> Result<Value, CallError> {
        let mut kept = self.kept.lock().await;
        let (count, configuration) = self.wanted().clone();
        if let Some(mut open) = kept.take().filter(|open| open.configured == count) {
            let answer = ask(&mut open, method).await;
            // A connection found broken belongs to a plugin that has stopped since: the one started in
            // its place answers on a new one.
            if !matches!(answer, Err(CallError::Unreachable(_))) {
                return keep(&mut kept, open, answer);
            }
        }
        let mut open = Open { stream: self.open(configuration).await?, configured: count };
        let answer = ask(&mut open, method).await;
        keep(&mut kept, open, answer)
    }

    /// A new connection to the version expected, which took `configuration` over it.
    async fn open(&self, configuration: Configuration) -> Result<Stream, CallError> {
        let stream = self.endpoint.connect_stream().await;
        let mut stream = stream.map_err(|e| CallError::Unreachable(format!("{}: {e}", self.endpoint)))?;
        let info: Info = parse(exchange(&mut stream, "GetInfo", json!({})).await?)?;
        if info != self.expected {
            return Err(CallError::Another(line(&format!("{} {}", info.id, info.version))));
        }
        exchange(&mut stream, "Configure", json!({ "configuration": configuration })).await?;
        Ok(stream)
    }
}

/// Calls `method` on `open`, or nothing.
async fn ask(open: &mut Open, method: Option<&str>) -> Result<Value, CallError> {
    match method {
        Some(method) => exchange(&mut open.stream, method, json!({})).await,
        None => Ok(json!({})),
    }
}

/// Puts `open` back for the next call, unless `answer` says it broke.
fn keep(kept: &mut Option<Open>, open: Open, answer: Result<Value, CallError>) -> Result<Value, CallError> {
    if matches!(answer, Ok(_) | Err(CallError::Failed(_))) {
        *kept = Some(open);
    }
    answer
}

/// One call and its answer: each a JSON object and a NUL byte, as Varlink has them.
async fn exchange(stream: &mut Stream, method: &str, parameters: Value) -> Result<Value, CallError> {
    let went = |e: std::io::Error| CallError::Unreachable(e.to_string());
    let mut call = serde_json::to_vec(&json!({ "method": format!("{NAME}.{method}"), "parameters": parameters }))
        .expect("a call always serializes");
    call.push(0);
    stream.write_all(&call).await.map_err(went)?;
    stream.flush().await.map_err(went)?;

    let mut answer = Vec::new();
    let mut chunk = [0; 4096];
    let end = loop {
        let read = stream.read(&mut chunk).await.map_err(went)?;
        if read == 0 {
            return Err(CallError::Unreachable("it closed the connection".into()));
        }
        let end = chunk[..read].iter().position(|b| *b == 0);
        answer.extend_from_slice(&chunk[..end.unwrap_or(read)]);
        if answer.len() > MOST_ANSWER {
            return Err(CallError::TooLong);
        }
        if let Some(end) = end {
            break end + 1 == read;
        }
    };
    if !end {
        return Err(CallError::Garbage("it went on after its answer".into()));
    }

    #[derive(Deserialize)]
    struct Answer {
        error: Option<String>,
        parameters: Option<Value>,
    }
    let Answer { error, parameters } =
        serde_json::from_slice(&answer).map_err(|e| CallError::Garbage(line(&e.to_string())))?;
    let parameters = parameters.unwrap_or_else(|| json!({}));
    match error {
        None => Ok(parameters),
        Some(error) => {
            let message = parameters["message"].as_str().map(|m| format!(": {m}")).unwrap_or_default();
            Err(CallError::Failed(line(&format!("{error}{message}"))))
        }
    }
}

fn parse<R: DeserializeOwned>(answer: Value) -> Result<R, CallError> {
    serde_json::from_value(answer).map_err(|e| CallError::Garbage(line(&e.to_string())))
}
