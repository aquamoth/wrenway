//! OpenWrt's ubus as a driver reaches it (#209): JSON-RPC 2.0 over HTTP at `/ubus`, which rpcd
//! serves through uhttpd. It is documented and stable across releases
//! (<https://openwrt.org/docs/techref/ubus>), as no vendor's web pages are.
//!
//! A session is signed in once (`session login`), and every later call carries its token: the token
//! stays valid at any address the device moves to, so a call made after its management moved goes
//! on where the last left off. What `uci` stages is staged per session.

use std::{net::Ipv4Addr, path::Path, time::Duration};

use serde_json::{Value, json};
use wrenway_adoption::{
    Failure,
    http::{OTHER_PIN, Web},
};

/// The session token of a caller that hasn't signed in.
pub const NO_SESSION: &str = "00000000000000000000000000000000";

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It gave no answer in time, or none that reads as JSON-RPC.
    NoAnswer(String),
    /// The session may not make the call: JSON-RPC error -32002.
    AccessDenied,
    /// It answered the call with another JSON-RPC error: its code and message.
    Refused(i64, String),
    /// The call was made and answered with a status other than 0 ([`status_words`]).
    Status(u64),
    /// It showed a different identity key than the one pinned for it, so nothing was sent.
    OtherPin,
}

impl Error {
    /// The failure in words, for a step that made `what`.
    pub fn failure(&self, what: &str) -> Failure {
        match self {
            Error::NoAnswer(why) => Failure::new(format!("{what}: {why}")),
            Error::AccessDenied => Failure::new(format!("{what}: its ubus refused it, access denied")),
            Error::Refused(code, message) => Failure::new(format!("{what}: its ubus answered {message} ({code})")),
            Error::Status(status) => Failure::new(format!("{what}: its ubus answered {}", status_words(*status))),
            Error::OtherPin => Failure::new(format!("{what}: {OTHER_PIN}")),
        }
    }
}

/// A ubus status code by name.
pub fn status_words(status: u64) -> String {
    let name = match status {
        1 => "invalid command",
        2 => "invalid argument",
        3 => "method not found",
        4 => "not found",
        5 => "no data",
        6 => "permission denied",
        7 => "timeout",
        8 => "not supported",
        9 => "unknown error",
        10 => "connection failed",
        _ => return format!("status {status}"),
    };
    format!("{name} ({status})")
}

/// A client of one device's ubus, for one adoption: its web client, and the session once signed in.
pub struct Ubus {
    pub web: Web,
    session: String,
}

impl Ubus {
    pub fn new(web: Web) -> Ubus {
        Ubus { web, session: NO_SESSION.into() }
    }

    /// Whether a session is signed in.
    pub fn signed_in(&self) -> bool {
        self.session != NO_SESSION
    }

    /// Signs in as `user` with `password` at `at`: its ACLs as it granted them when it took it,
    /// `None` when it refused the password. The session is the new one from then on.
    pub async fn login(&mut self, at: Ipv4Addr, user: &str, password: &str) -> Result<Option<Value>, Error> {
        let answer =
            call(&mut self.web, at, NO_SESSION, "session", "login", json!({ "username": user, "password": password }))
                .await;
        match answer {
            Ok(data) => {
                let Some(session) = data.get("ubus_rpc_session").and_then(Value::as_str) else {
                    return Err(Error::NoAnswer("its login gave no session".into()));
                };
                self.session = session.to_string();
                Ok(Some(data.get("acls").cloned().unwrap_or(Value::Null)))
            }
            // A wrong password, or an unknown user, is permission denied (6).
            Err(Error::AccessDenied | Error::Status(6)) => Ok(None),
            Err(other) => Err(other),
        }
    }

    /// `object`'s `method` with `args`, in the session at `at`: what it answered, `{}` for nothing.
    pub async fn call(&mut self, at: Ipv4Addr, object: &str, method: &str, args: Value) -> Result<Value, Error> {
        call(&mut self.web, at, &self.session, object, method, args).await
    }

    /// Puts the file at `file` on the device as `path`, as LuCI's upload does (`cgi-io`), within
    /// `wait`: what it answered, its `size` as it got it, or its `failure`.
    pub async fn upload(&mut self, at: Ipv4Addr, path: &str, file: &Path, wait: Duration) -> Result<Value, Failure> {
        let fields = [("sessionid", self.session.as_str()), ("filename", path)];
        let answer =
            self.web.upload(at, "/cgi-bin/cgi-upload", &fields, ("filedata", "firmware.bin"), file, wait).await?;
        let answer = answer.ok_or_else(|| Failure::new("it took too long to take the file"))?;
        serde_json::from_str(answer.trim()).map_err(|_| Failure::new("it didn't say whether it took the file"))
    }
}

async fn call(
    web: &mut Web,
    at: Ipv4Addr,
    session: &str,
    object: &str,
    method: &str,
    args: Value,
) -> Result<Value, Error> {
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "call", "params": [session, object, method, args] });
    let answer = web
        .request(at, "POST", "/ubus", Some(&request.to_string()))
        .await
        .map_err(|failure| match failure.0.as_str() {
            OTHER_PIN => Error::OtherPin,
            _ => Error::NoAnswer(failure.0),
        })?
        .ok_or_else(|| Error::NoAnswer(format!("its ubus at {at} gave no answer")))?;
    answered(&answer)
}

/// What a JSON-RPC answer, `answer`, says: the data a call returned, or why it failed.
pub fn answered(answer: &str) -> Result<Value, Error> {
    let answer: Value =
        serde_json::from_str(answer.trim()).map_err(|_| Error::NoAnswer("its ubus's answer isn't JSON-RPC".into()))?;
    if let Some(error) = answer.get("error") {
        return match error.get("code").and_then(Value::as_i64) {
            Some(-32002) => Err(Error::AccessDenied),
            code => Err(Error::Refused(
                code.unwrap_or_default(),
                error.get("message").and_then(Value::as_str).unwrap_or("an error without a message").to_string(),
            )),
        };
    }
    match answer.get("result").and_then(Value::as_array).map(Vec::as_slice) {
        Some([status, rest @ ..]) => match status.as_u64() {
            Some(0) => Ok(rest.first().cloned().unwrap_or_else(|| json!({}))),
            Some(status) => Err(Error::Status(status)),
            None => Err(Error::NoAnswer("its ubus answered no status".into())),
        },
        _ => Err(Error::NoAnswer("its ubus answered no result".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_its_data_its_status_or_its_error() {
        let ok = r#"{"jsonrpc":"2.0","id":1,"result":[0,{"changes":{}}]}"#;
        assert_eq!(answered(ok), Ok(json!({ "changes": {} })));
        assert_eq!(answered(r#"{"jsonrpc":"2.0","id":1,"result":[0]}"#), Ok(json!({})), "nothing returned");
        assert_eq!(answered(r#"{"jsonrpc":"2.0","id":1,"result":[6]}"#), Err(Error::Status(6)));
        let denied = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"Access denied"}}"#;
        assert_eq!(answered(denied), Err(Error::AccessDenied));
        assert!(matches!(answered("<html>"), Err(Error::NoAnswer(_))));
        let refused = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32000,"message":"Object not found"}}"#;
        assert_eq!(answered(refused), Err(Error::Refused(-32000, "Object not found".into())), "an answer, not none");
    }

    #[test]
    fn a_status_is_told_by_name() {
        assert_eq!(status_words(5), "no data (5)");
        assert_eq!(status_words(42), "status 42");
        assert_eq!(Error::Status(4).failure("VLAN 10").0, "VLAN 10: its ubus answered not found (4)");
    }
}
