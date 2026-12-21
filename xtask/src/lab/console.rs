//! A shell on a guest's serial console. Its prompt and echo can arrive in the same read as a reply.

use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

pub struct Console(UnixStream);

impl Console {
    pub fn connect(path: &Path) -> Result<Self, String> {
        let stream = UnixStream::connect(path).map_err(|e| format!("{}: {e}", path.display()))?;
        stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        Ok(Self(stream))
    }

    pub fn exchange(&mut self, input: &str, within: Duration, done: impl Fn(&str) -> bool) -> Result<String, String> {
        let failed = |e: std::io::Error| format!("guest console: {e}");
        self.0.write_all(input.as_bytes()).map_err(failed)?;
        let started = Instant::now();
        let mut transcript = Vec::new();
        let mut buffer = [0u8; 4096];
        while started.elapsed() < within {
            self.0
                .set_read_timeout(Some(within.saturating_sub(started.elapsed()).max(Duration::from_millis(1))))
                .map_err(failed)?;
            match self.0.read(&mut buffer) {
                Ok(0) => return Err("the console closed".into()),
                Ok(n) => transcript.extend_from_slice(&buffer[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => break,
                Err(e) => return Err(failed(e)),
            }
            let text = String::from_utf8_lossy(&transcript);
            if done(&text) {
                return Ok(text.into_owned());
            }
        }
        Err(format!(
            "the guest didn't answer within {} s: it may still be starting, or another terminal has its console open",
            within.as_secs()
        ))
    }
}
