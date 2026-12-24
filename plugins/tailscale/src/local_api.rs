//! tailscaled's local API, on its Unix socket: HTTP with JSON, as Tailscale's own command speaks it
//! (`ipn/localapi` in its source, at the version `downloads.json` names). Only what this plugin asks.
//!
//! tailscaled takes changes from its own user alone, which is this plugin's.

use std::{fmt, io, path::PathBuf, time::Duration};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wrenway_plugin::Endpoint;

/// How long a call may take. tailscaled holds the first ones until it has started, and what it takes
/// longer for goes on beside the call.
const CALL_TIME_LIMIT: Duration = Duration::from_secs(5);

/// The longest answer read. A status is a few KiB, and one or two more for each machine it lists.
const MOST_ANSWER: u64 = 4 << 20;

/// tailscaled, at its socket.
pub struct LocalApi {
    socket: Endpoint,
}

/// Why a call came to nothing.
#[derive(Debug)]
pub enum ApiError {
    /// tailscaled doesn't answer, or not in HTTP.
    NoAnswer(io::Error),
    /// It refused, saying why.
    Refused(String),
    /// It answered, but not as the version this plugin is written for does.
    Strange(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::NoAnswer(e) => write!(f, "tailscaled doesn't answer: {e}"),
            ApiError::Refused(why) => write!(f, "tailscaled refused: {why}"),
            ApiError::Strange(what) => write!(f, "tailscaled isn't as expected: {what}"),
        }
    }
}

impl LocalApi {
    pub fn new(socket: PathBuf) -> Self {
        LocalApi { socket: Endpoint::Unix(socket) }
    }

    /// Asks for `what`: `status?peers=false`.
    pub async fn get(&self, what: &str) -> Result<Value, ApiError> {
        self.call("GET", what, None).await
    }

    /// Tells it to do `what`, with `body` where it takes one. Its answer is null when it has nothing to
    /// say.
    pub async fn tell(&self, method: &str, what: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        self.call(method, what, body).await
    }

    async fn call(&self, method: &str, what: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        let body = body.map(Value::to_string).unwrap_or_default();
        // In HTTP/1.0 the answer is over when the connection is, and never comes in chunks.
        let request = format!("{method} /localapi/v0/{what} HTTP/1.0\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let answered = async {
            let mut stream = self.socket.connect_stream().await?;
            stream.write_all(request.as_bytes()).await?;
            let mut answer = Vec::new();
            stream.take(MOST_ANSWER).read_to_end(&mut answer).await?;
            Ok(answer)
        };
        let answer = tokio::time::timeout(CALL_TIME_LIMIT, answered)
            .await
            .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
            .map_err(ApiError::NoAnswer)?;
        read(&answer)
    }
}

/// The body of the HTTP answer `answer`, null when it is empty.
fn read(answer: &[u8]) -> Result<Value, ApiError> {
    let garbage = |what: &str| ApiError::NoAnswer(io::Error::new(io::ErrorKind::InvalidData, what));
    let end = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| garbage("no end of the headers"))?;
    let (head, body) = (String::from_utf8_lossy(&answer[..end]), &answer[end + 4..]);
    let status = head.split(' ').nth(1).ok_or_else(|| garbage("no status"))?;
    if !status.starts_with('2') {
        return Err(ApiError::Refused(format!("{status}: {}", String::from_utf8_lossy(body).trim())));
    }
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(body).map_err(|e| garbage(&e.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_answer_is_its_body_and_a_refusal_says_why() {
        let ok = read(b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"BackendState\":\"Running\"}\n");
        assert_eq!(ok.unwrap(), json!({ "BackendState": "Running" }));
        assert_eq!(read(b"HTTP/1.0 204 No Content\r\n\r\n").unwrap(), Value::Null);
        let refused = read(b"HTTP/1.0 403 Forbidden\r\n\r\nlogin access denied\n").unwrap_err();
        assert_eq!(refused.to_string(), "tailscaled refused: 403: login access denied");
        for broken in [&b""[..], b"HTTP/1.0 200 OK\r\n", b"HTTP/1.0 200 OK\r\n\r\n{\"Backend"] {
            assert!(matches!(read(broken), Err(ApiError::NoAnswer(_))), "{broken:?}");
        }
    }
}
