//! QEMU's guest agent in a client, on its Unix socket (`client.agent`): enough to write a file into
//! the client and run a command there, as `lab deploy` does.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    thread,
    time::{Duration, Instant, SystemTime},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

/// How much of a file goes in one message.
const CHUNK: usize = 4 << 20;

/// How long an answer may take.
const ANSWER: Duration = Duration::from_secs(30);

/// A connection to a client's guest agent.
pub struct Agent {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

/// A command that ran in the client: its exit code (none when a signal ended it), and what it
/// printed.
#[derive(Debug, PartialEq, Eq)]
pub struct Exited {
    pub code: Option<i32>,
    pub out: String,
    pub err: String,
}

impl Agent {
    /// Connects, and reads past whatever an earlier connection left unanswered. The agent takes one
    /// connection at a time: while another holds it, this fails once [`ANSWER`] runs out.
    pub fn connect(socket: &Path) -> Result<Agent, String> {
        let failed = |e: std::io::Error| format!("{}: {e}", socket.display());
        let stream = UnixStream::connect(socket).map_err(failed)?;
        stream.set_read_timeout(Some(ANSWER)).map_err(failed)?;
        stream.set_write_timeout(Some(ANSWER)).map_err(failed)?;
        let reader = BufReader::new(stream.try_clone().map_err(failed)?);
        let mut agent = Agent { stream, reader };
        let id = u64::from(std::process::id()) << 32
            | u64::from(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().subsec_nanos());
        agent.send(&json!({ "execute": "guest-sync", "arguments": { "id": id } }))?;
        loop {
            let answer = agent.answer()?;
            if answer.get("return") == Some(&json!(id)) {
                return Ok(agent);
            }
        }
    }

    /// Writes `bytes` into a file in the client, which it makes or empties first.
    pub fn write_file(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        let handle = self.call("guest-file-open", json!({ "path": path, "mode": "w" }))?;
        for chunk in bytes.chunks(CHUNK) {
            let written =
                self.call("guest-file-write", json!({ "handle": handle, "buf-b64": STANDARD.encode(chunk) }))?;
            if written["count"] != json!(chunk.len()) {
                let _ = self.call("guest-file-close", json!({ "handle": handle }));
                return Err(format!("the client wrote {} bytes of {} into {path}", written["count"], chunk.len()));
            }
        }
        self.call("guest-file-close", json!({ "handle": handle })).map(drop)
    }

    /// Runs a shell script in the client, as root, and waits up to `within` for it to end.
    pub fn exec(&mut self, script: &str, within: Duration) -> Result<Exited, String> {
        let started =
            self.call("guest-exec", json!({ "path": "/bin/sh", "arg": ["-c", script], "capture-output": true }))?;
        let pid = started["pid"].clone();
        let since = Instant::now();
        loop {
            if let Some(exited) = exited(&self.call("guest-exec-status", json!({ "pid": pid }))?)? {
                return Ok(exited);
            }
            if since.elapsed() > within {
                return Err(format!("it didn't end within {} seconds", within.as_secs()));
            }
            thread::sleep(Duration::from_millis(250));
        }
    }

    fn call(&mut self, command: &str, arguments: Value) -> Result<Value, String> {
        self.send(&json!({ "execute": command, "arguments": arguments }))?;
        let answer = self.answer()?;
        match answer.get("error") {
            Some(error) => Err(format!("{command}: {}", error.get("desc").unwrap_or(error))),
            None => Ok(answer["return"].clone()),
        }
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.stream, "{message}").map_err(|e| format!("the guest agent: {e}"))
    }

    /// The next answer that is JSON: after a sync, the agent may first send what an earlier
    /// connection didn't read.
    fn answer(&mut self) -> Result<Value, String> {
        loop {
            let mut line = String::new();
            match self.reader.read_line(&mut line) {
                Ok(0) => return Err("the guest agent closed the connection".into()),
                Ok(_) => {}
                Err(e) => return Err(format!("the guest agent didn't answer ({e})")),
            }
            if let Ok(answer) = serde_json::from_str(line.trim_matches(|c: char| c.is_whitespace() || c == '\u{ff}')) {
                return Ok(answer);
            }
        }
    }
}

/// What `guest-exec-status` says: none while the command runs.
fn exited(status: &Value) -> Result<Option<Exited>, String> {
    if status["exited"] != json!(true) {
        return Ok(None);
    }
    let text = |field: &str| -> Result<String, String> {
        match status[field].as_str() {
            None => Ok(String::new()),
            Some(data) => STANDARD
                .decode(data)
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                .map_err(|e| format!("guest-exec-status: {field}: {e}")),
        }
    };
    let code = status["exitcode"].as_i64().and_then(|code| i32::try_from(code).ok());
    Ok(Some(Exited { code, out: text("out-data")?, err: text("err-data")? }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_that_still_runs_has_not_exited() {
        assert_eq!(exited(&json!({ "exited": false })), Ok(None));
    }

    #[test]
    fn a_command_that_ended_gives_its_code_and_what_it_printed() {
        let status = json!({
            "exited": true,
            "exitcode": 1,
            "out-data": STANDARD.encode("the box runs what it ran\n"),
            "err-data": STANDARD.encode("ssh: refused\n"),
        });

        assert_eq!(
            exited(&status),
            Ok(Some(Exited { code: Some(1), out: "the box runs what it ran\n".into(), err: "ssh: refused\n".into() }))
        );
    }

    #[test]
    fn a_command_a_signal_ended_has_no_code_and_may_have_printed_nothing() {
        let status = json!({ "exited": true, "signal": 9 });

        assert_eq!(exited(&status), Ok(Some(Exited { code: None, out: String::new(), err: String::new() })));
    }
}
