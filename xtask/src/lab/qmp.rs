//! QEMU's machine protocol (QMP), on a machine's Unix socket: enough to send one command.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::Duration,
};

use serde_json::{Value, json};

/// Sends `command`, with no arguments, and gives what it returned.
pub fn execute(socket: &Path, command: &str) -> Result<Value, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", socket.display());
    let mut stream = UnixStream::connect(socket).map_err(failed)?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(failed)?;
    let mut reader = BufReader::new(stream.try_clone().map_err(failed)?);
    // The greeting, then the handshake that leaves it.
    reply(&mut reader).map_err(failed)?;
    for execute in ["qmp_capabilities", command] {
        writeln!(stream, "{}", json!({ "execute": execute })).map_err(failed)?;
        let answer = reply(&mut reader).map_err(failed)?;
        if let Some(error) = answer.get("error") {
            return Err(format!("{}: {execute}: {error}", socket.display()));
        }
        if execute == command {
            return Ok(answer["return"].clone());
        }
    }
    unreachable!("the command is the last one sent")
}

/// The next message that isn't an event.
fn reply(reader: &mut impl BufRead) -> std::io::Result<Value> {
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let message: Value = serde_json::from_str(&line).map_err(std::io::Error::other)?;
        if message.get("event").is_none() {
            return Ok(message);
        }
    }
}
