//! `lab password [--reset]`: the lab router's admin password, for an owner who forgot it (ADR 0008).
//!
//! Only the debug image keeps it readable. The lab runs `wrenway-core debug-admin-password` as
//! root on the box's serial console, a root shell on that image, which asks the running core. The
//! console is logged (`target/lab/box-serial.log`), so the password is asked for sealed to a key this
//! run makes and keeps in memory ([`sealed`]): the log holds only the key's public half and the seal.
//! On the shipped image, which has no shell, it fails at once.

use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::Path,
    time::{Duration, Instant},
};

use super::{Lab, sealed};

/// The core on the box, and its store, as its unit starts it.
const CORE: &str = "/usr/libexec/wrenway/wrenway-core";
const STORE: &str = "/var/lib/wrenway/store.sqlite";

/// How long the box's console has to answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(30);

pub fn password(lab: &Lab, reset: bool) -> Result<(), String> {
    if lab.running().is_none() {
        return Err("the lab isn't up; `cargo xtask lab up` starts it".into());
    }
    let profile = fs::read_to_string(lab.run.join("profile")).unwrap_or_default();
    if profile.trim() != "debug" {
        return Err("the lab's box runs the shipped image, which keeps no admin password; only the debug image does (`cargo xtask lab down`, then `cargo xtask lab up`)".into());
    }
    let opener = sealed::Opener::new();
    let tag = std::process::id();
    let transcript = on_console(&lab.socket("box.console"), &command(tag, reset, opener.public()), tag)?;
    let answer = answer(&transcript, tag).ok_or("the box's console answered what this can't read")?;
    match answer.code {
        0 => {
            let sealed = answer.lines.iter().find_map(|line| line.strip_prefix("sealed:"));
            let password = opener.open(sealed.ok_or("the box answered no password")?)?;
            if reset {
                eprintln!("xtask: lab: the admin password is new: sign in with it again");
            }
            println!("{password}");
            Ok(())
        }
        3 => Err(format!("{}; `cargo xtask lab password --reset` sets a new one", answer.said())),
        2 => {
            Err("the box's debug image is older than `lab password`: `cargo xtask image --debug` builds it again"
                .into())
        }
        _ => Err(answer.said()),
    }
}

/// The line typed on the box's console. Its output is framed by two markers the shell works out, so
/// the console's echo of the line itself never matches them: `WRENWAY-<tag + 1>-BEGIN`, and
/// `WRENWAY-<tag + 1>-END-<exit code>`.
fn command(tag: u32, reset: bool, key: &str) -> String {
    let reset = if reset { " --reset" } else { "" };
    format!(
        "echo WRENWAY-$(({tag}+1))-BEGIN; {CORE} --db {STORE} debug-admin-password{reset} --sealed-to {key} 2>&1; echo WRENWAY-$(({tag}+1))-END-$?"
    )
}

/// What the command answered: the lines it printed, and its exit code.
#[derive(Debug, PartialEq, Eq)]
struct Answer {
    lines: Vec<String>,
    code: i32,
}

impl Answer {
    /// What it said, on one line.
    fn said(&self) -> String {
        let said = self.lines.join(" ");
        if said.is_empty() { format!("the box answered with exit code {}", self.code) } else { said }
    }
}

/// The answer in what the console printed, once it is all there: the lines between the markers.
fn answer(transcript: &str, tag: u32) -> Option<Answer> {
    let marker = format!("WRENWAY-{}-", u64::from(tag) + 1);
    let mut lines = transcript.split('\n').map(|line| line.trim_end_matches('\r'));
    // Bash turns off bracketed paste and returns the cursor to column zero
    // before printing the first marker on the serial console.
    lines.find(|line| line.rsplit('\r').next().unwrap_or_default().trim() == format!("{marker}BEGIN"))?;
    let mut said = Vec::new();
    for line in lines {
        if let Some(code) = line.trim().strip_prefix(&format!("{marker}END-")) {
            return Some(Answer { lines: said, code: code.parse().ok()? });
        }
        if !line.trim().is_empty() {
            said.push(line.trim().to_owned());
        }
    }
    None
}

/// Types `line` on the box's console and gives what it printed until the answer is all there, or
/// fails after [`ANSWER_WITHIN`].
fn on_console(console: &Path, line: &str, tag: u32) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", console.display());
    let mut stream = UnixStream::connect(console).map_err(failed)?;
    stream.set_read_timeout(Some(Duration::from_millis(200))).map_err(failed)?;
    stream.set_write_timeout(Some(Duration::from_secs(5))).map_err(failed)?;
    // Ctrl-U and Enter first, on a line of their own: whatever was half typed at the prompt is dropped.
    stream.write_all(format!("\x15\n{line}\n").as_bytes()).map_err(failed)?;
    let started = Instant::now();
    let mut transcript = Vec::new();
    let mut buffer = [0u8; 4096];
    while started.elapsed() < ANSWER_WITHIN {
        match stream.read(&mut buffer) {
            Ok(0) => return Err(format!("{}: the console closed", console.display())),
            Ok(n) => transcript.extend_from_slice(&buffer[..n]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(failed(e)),
        }
        let text = String::from_utf8_lossy(&transcript);
        if answer(&text, tag).is_some() {
            return Ok(text.into_owned());
        }
    }
    Err(format!(
        "the box's console didn't answer within {} s: the box may still be starting, or another terminal has its console open",
        ANSWER_WITHIN.as_secs()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_asks_the_core_for_the_password_sealed_and_its_echo_never_matches_a_marker() {
        let line = command(41, false, "ab12");
        assert_eq!(
            line,
            "echo WRENWAY-$((41+1))-BEGIN; /usr/libexec/wrenway/wrenway-core --db /var/lib/wrenway/store.sqlite debug-admin-password --sealed-to ab12 2>&1; echo WRENWAY-$((41+1))-END-$?"
        );
        assert!(command(41, true, "ab12").contains(" debug-admin-password --reset --sealed-to ab12 "));
        assert_eq!(answer(&line, 41), None, "the console's echo of the line");
    }

    #[test]
    fn the_answer_is_what_the_markers_frame_with_the_exit_code() {
        let line = command(41, false, "ab12");
        let transcript = format!(
            "[  OK  ] Started something.\r\nroot@router:~# {line}\r\n\x1b[?2004l\rWRENWAY-42-BEGIN\r\nsealed:cd34:ef56\r\nWRENWAY-42-END-0\r\nroot@router:~# "
        );
        assert_eq!(answer(&transcript, 41), Some(Answer { lines: vec!["sealed:cd34:ef56".into()], code: 0 }));

        let refused = "WRENWAY-42-BEGIN\r\nThe admin password isn't kept: reset it.\r\nWRENWAY-42-END-3\r\n";
        let answered = answer(refused, 41).unwrap();
        assert_eq!(answered.code, 3);
        assert_eq!(answered.said(), "The admin password isn't kept: reset it.");

        assert_eq!(answer("WRENWAY-42-BEGIN\r\nsealed:cd34", 41), None, "not all there yet");
        assert_eq!(answer("WRENWAY-43-BEGIN\r\nWRENWAY-43-END-0\r\n", 41), None, "another run's");
    }

    /// A shell behind a Unix socket, as the debug box's console is: the line runs, and its answer is
    /// read back. There is no core here, so the shell says so, with its exit code.
    #[test]
    fn a_shell_on_the_console_runs_the_line_and_its_answer_is_read_back() {
        let dir = std::env::temp_dir().join(format!("wrenway-lab-console-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("box.console");
        let _ = fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let shell = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let input = std::os::fd::OwnedFd::from(stream.try_clone().unwrap());
            let output = std::os::fd::OwnedFd::from(stream);
            std::process::Command::new("sh").stdin(input).stdout(output).status().unwrap()
        });
        let line = command(41, false, "ab12").replace("WRENWAY-$((41+1))-END-$?", "WRENWAY-$((41+1))-END-$?; exit");

        let transcript = on_console(&socket, &line, 41).unwrap();

        let answered = answer(&transcript, 41).unwrap();
        assert_eq!(answered.code, 127, "{transcript:?}");
        assert!(answered.said().contains("wrenway-core"), "{transcript:?}");
        shell.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_seal_from_the_core_opens_here() {
        let opener = sealed::Opener::new();
        let seal = sealed::seal("harbor-violet-quartz-meadow-208", opener.public()).unwrap();
        assert_eq!(opener.open(&seal).unwrap(), "harbor-violet-quartz-meadow-208");
    }
}
