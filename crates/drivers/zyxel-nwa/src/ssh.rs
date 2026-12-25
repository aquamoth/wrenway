//! The unit's CLI over SSH (`russh`): its host key pinned, signed in as `admin` with a password,
//! in a shell on a terminal, one command at a time, each answer read up to the next prompt.
//!
//! One password per connection, by one method: the unit locks sign-in after five refused passwords
//! (`users retry-count 5`, 30 minutes), and counts each method tried, so a refused password is
//! never tried again here. Locked, it says so two ways (`transcripts/v7.10-acge.4/lockout.txt`): a
//! new connection gets `Not allowed at this time` instead of its SSH banner, or sign-in by public
//! key alone is offered. That is [`Error::Locked`], never a refusal of the password.

use std::{
    net::Ipv4Addr,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use russh::{
    ChannelMsg, MethodKind,
    client::{self, AuthResult, KeyboardInteractiveAuthResponse},
    keys::{HashAlg, PublicKeyOrCertificate},
};
use wrenway_adoption::{
    Failure,
    http::{Connector, Stream},
};

use crate::cli::{self, Mode};

/// The only user a unit has at its factory settings.
pub const USER: &str = "admin";
/// What ends a line typed at its CLI.
const ENTER: &str = "\n";
/// How long entering or leaving a radio, SSID or security profile may take to come back to a
/// prompt: the unit reconfigures its radios on leaving, printing `Setup …` lines, and its prompt
/// took 10 to 20 seconds on the lab's units; entering took over 5 seconds right after it came back.
pub const RECONFIGURE: Duration = Duration::from_secs(60);
/// How many times the usual time to answer a command whose answer is long may take: 15 s on a real
/// unit. A lab unit busy with a radio change missed the usual 5 s for `show running-config` once
/// (#297). A unit that is gone takes no longer to tell: it fails to connect in the usual time.
pub const LONG_ANSWER: u32 = 3;

/// What a unit that locked sign-in comes to, in one line.
pub const LOCKED: &str = "it is refusing sign-ins for now after too many wrong passwords: wait a while, then try again";

/// The line a locked unit sends a new connection instead of its SSH banner.
pub const NOT_ALLOWED: &str = "Not allowed at this time";

/// A connection's stream, keeping the first bytes the unit sent, to tell what it said when the
/// handshake fails.
struct Recording {
    stream: Box<dyn Stream>,
    heard: Arc<Mutex<Vec<u8>>>,
}

impl AsyncRead for Recording {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = Pin::new(&mut self.stream).poll_read(cx, buf);
        let mut heard = self.heard.lock().unwrap_or_else(|p| p.into_inner());
        let room = 512usize.saturating_sub(heard.len());
        let read = &buf.filled()[before..];
        heard.extend_from_slice(&read[..read.len().min(room)]);
        polled
    }
}

impl AsyncWrite for Recording {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

/// Why a handshake failed, from what the unit sent before it (`heard`): its lockout, or the
/// first line it sent where its SSH banner should be.
fn handshake_failed(heard: &[u8], e: impl std::fmt::Display) -> Error {
    let heard = String::from_utf8_lossy(heard);
    let first = heard.lines().map(str::trim).find(|l| !l.is_empty());
    match first {
        Some(line) if line.starts_with(NOT_ALLOWED) => Error::Locked,
        Some(line) if !line.starts_with("SSH-") => {
            Error::NoAnswer(format!("it answered \"{line}\" instead of an SSH banner"))
        }
        _ => Error::NoAnswer(format!("its SSH handshake failed: {e}")),
    }
}

/// Why the CLI wasn't reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// It showed another host key than the one pinned for it: nothing was sent.
    OtherPin,
    /// It refused the password, while it still offered sign-in by password.
    Password,
    /// It locked sign-in after too many wrong passwords: it said nothing of the password, and gave
    /// no time it lifts.
    Locked,
    /// It didn't answer, or not as its CLI does: why.
    NoAnswer(String),
}

impl Error {
    pub fn failure(&self, doing: &str) -> Failure {
        match self {
            Error::OtherPin => Failure::new(format!("{doing}: it showed another host key than the one pinned for it")),
            Error::Password => Failure::new(format!("{doing}: it refused the password")),
            Error::Locked => Failure::new(LOCKED),
            Error::NoAnswer(why) => Failure::new(format!("{doing}: {why}")),
        }
    }
}

/// How the shell started after signing in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    /// At a prompt.
    Prompt(Mode),
    /// At the forced first password change, waiting for the new password.
    MustChange,
}

/// Checks the host key against the pin, and keeps the fingerprint it showed.
struct Pinning {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl client::Handler for Pinning {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(false) };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let matches = self.expected.as_ref().is_none_or(|expected| *expected == fingerprint);
        *self.seen.lock().unwrap_or_else(|p| p.into_inner()) = Some(fingerprint);
        Ok(matches)
    }
}

/// Every algorithm russh offers by default, then the older ones a unit's server may need.
fn config() -> client::Config {
    let mut preferred = russh::Preferred::DEFAULT.clone();
    let mut kex = preferred.kex.to_vec();
    // The extension markers stay last.
    let at = kex.iter().position(|k| k.as_ref().starts_with("ext-info") || k.as_ref().starts_with("kex-strict"));
    let older = [russh::kex::ECDH_SHA2_NISTP256, russh::kex::ECDH_SHA2_NISTP384, russh::kex::DH_G14_SHA1];
    let at = at.unwrap_or(kex.len());
    kex.splice(at..at, older);
    preferred.kex = kex.into();
    let mut mac = preferred.mac.to_vec();
    mac.push(russh::mac::HMAC_SHA1);
    preferred.mac = mac.into();
    client::Config { preferred, nodelay: true, ..client::Config::default() }
}

/// A signed-in shell on the unit's CLI.
pub struct Shell {
    handle: client::Handle<Pinning>,
    channel: russh::Channel<client::Msg>,
    /// What it printed that wasn't read yet, as plain text.
    unread: String,
    /// How long it may take to answer a command.
    answer: Duration,
    /// The fingerprint of its host key.
    pin: String,
    /// Where it is.
    pub at: Ipv4Addr,
    /// The mode its last prompt said.
    pub mode: Option<Mode>,
}

impl Shell {
    /// Signs in at `at` (port `port`, through `connector`) as `admin` with `password`, its host key
    /// pinned to `pin` when one is given, and starts its shell: at a prompt, or at the forced first
    /// password change.
    pub async fn open(
        connector: &Connector,
        at: Ipv4Addr,
        port: u16,
        pin: Option<&str>,
        password: &str,
        answer: Duration,
    ) -> Result<(Shell, Start), Error> {
        let stream = tokio::time::timeout(answer, connector.connect(at, port))
            .await
            .map_err(|_| Error::NoAnswer(format!("nothing answers SSH at {at}")))?
            .map_err(|e| Error::NoAnswer(format!("nothing answers SSH at {at}: {e}")))?;
        let seen = Arc::new(Mutex::new(None));
        let pinning = Pinning { expected: pin.map(str::to_string), seen: seen.clone() };
        let heard = Arc::new(Mutex::new(Vec::new()));
        let stream = Recording { stream, heard: heard.clone() };
        let handshake = client::connect_stream(Arc::new(config()), stream, pinning);
        let handle = tokio::time::timeout(answer, handshake)
            .await
            .map_err(|_| Error::NoAnswer(format!("{at} didn't finish its SSH handshake")))?;
        let shown = seen.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut handle = match handle {
            Ok(handle) => handle,
            Err(_) if pin.is_some() && shown.is_some() && shown.as_deref() != pin => return Err(Error::OtherPin),
            Err(e) => return Err(handshake_failed(&heard.lock().unwrap_or_else(|p| p.into_inner()), e)),
        };
        let pin = shown.ok_or_else(|| Error::NoAnswer("it showed no host key".into()))?;
        tokio::time::timeout(answer * 2, sign_in(&mut handle, password))
            .await
            .map_err(|_| Error::NoAnswer("it didn't answer the sign-in".into()))??;
        let channel = handle.channel_open_session().await.map_err(|e| Error::NoAnswer(format!("no session: {e}")))?;
        channel
            .request_pty(true, "vt100", 200, 0, 0, 0, &[])
            .await
            .map_err(|e| Error::NoAnswer(format!("no terminal: {e}")))?;
        channel.request_shell(true).await.map_err(|e| Error::NoAnswer(format!("no shell: {e}")))?;
        let mut shell = Shell { handle, channel, unread: String::new(), answer, pin, at, mode: None };
        let start = shell.start().await?;
        Ok((shell, start))
    }

    /// The fingerprint of the host key it showed: `SHA256:…`.
    pub fn pin(&self) -> &str {
        &self.pin
    }

    /// Reads until the shell is at a prompt or at the forced password change.
    async fn start(&mut self) -> Result<Start, Error> {
        let text = self
            .read_until(self.answer, |text| cli::prompt(text).is_some() || waits_for(text, cli::NEW_PASSWORD))
            .await?;
        if text.contains(cli::MUST_CHANGE) || waits_for(&text, cli::NEW_PASSWORD) {
            return Ok(Start::MustChange);
        }
        let mode = cli::prompt(&text).ok_or_else(|| Error::NoAnswer("its CLI showed no prompt".into()))?;
        self.mode = Some(mode.clone());
        Ok(Start::Prompt(mode))
    }

    /// Answers the forced first password change with `password`, twice, as it asks. Gives whether
    /// it said the change was taken; the shell may end then.
    pub async fn change_password(&mut self, password: &str) -> Result<(), Failure> {
        let failed = |e: Error| e.failure("the forced password change failed");
        self.send(password).await.map_err(failed)?;
        let text = self.read_until(self.answer, |t| waits_for(t, cli::CONFIRM_PASSWORD)).await.map_err(failed)?;
        if !waits_for(&text, cli::CONFIRM_PASSWORD) {
            return Err(Failure::new(format!("it didn't ask to confirm the new password: {}", text.trim())));
        }
        self.send(password).await.map_err(failed)?;
        // Taken: it says so, then shows a prompt or ends the session.
        let text = match self.read_until(self.answer, |t| t.contains(cli::CHANGED) && cli::prompt(t).is_some()).await {
            Ok(text) => text,
            Err(Error::NoAnswer(_)) if self.unread.contains(cli::CHANGED) => std::mem::take(&mut self.unread),
            Err(e) => return Err(failed(e)),
        };
        if !text.contains(cli::CHANGED) {
            return Err(Failure::new(format!("it didn't take the new password: {}", text.trim())));
        }
        self.mode = cli::prompt(&text);
        Ok(())
    }

    /// Runs `command` and gives what it printed, refused when the unit says the command wasn't
    /// taken.
    pub async fn run(&mut self, command: &str) -> Result<String, Failure> {
        let answer = self.ask(command).await?;
        match cli::refusal(&answer) {
            Some(why) => Err(Failure::new(format!("it refused `{}`: {why}", shown(command)))),
            None => Ok(answer),
        }
    }

    /// Runs `command` and gives what it printed, whatever it was. Entering or leaving a radio,
    /// SSID or security profile may take [`RECONFIGURE`]; one whose answer is long [`LONG_ANSWER`]
    /// times the usual time to answer; any other command the usual time. Notices it prints meanwhile
    /// ([`cli::notice`]) are no answer.
    pub async fn ask(&mut self, command: &str) -> Result<String, Failure> {
        let failed = |e: Error| e.failure(&format!("`{}` got no answer", shown(command)));
        let wait = if reconfigures(command, self.mode.as_ref()) {
            RECONFIGURE.max(self.answer)
        } else if answers_long(command) {
            self.answer * LONG_ANSWER
        } else {
            self.answer
        };
        self.send(command).await.map_err(failed)?;
        let text = self.read_until(wait, |t| cli::prompt(&cli::without_notices(t)).is_some()).await.map_err(failed)?;
        let text = cli::without_notices(&text);
        self.mode = cli::prompt(&text);
        Ok(cli::answer_of(command, &text))
    }

    /// Sends `command` and doesn't wait for its answer: for one after which the unit is no longer
    /// reached at this address, or restarts.
    pub async fn send_last(&mut self, command: &str) -> Result<String, Failure> {
        self.send(command).await.map_err(|e| e.failure(&format!("`{}` wasn't sent", shown(command))))?;
        // What it says in the moment before the connection goes, if anything.
        let wait = self.answer.min(Duration::from_secs(2));
        let mut text = String::new();
        let _ = tokio::time::timeout(wait, async {
            while let Some(message) = self.channel.wait().await {
                match message {
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => {
                        text.push_str(&cli::plain(&String::from_utf8_lossy(&data)));
                        if cli::prompt(&text).is_some() {
                            break;
                        }
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }
        })
        .await;
        Ok(cli::answer_of(command, &text))
    }

    /// Runs `command`, which gives no prompt back while it goes on, until it printed `mark` or came
    /// back to a prompt: what it printed.
    pub async fn start_running(&mut self, command: &str, mark: &str) -> Result<String, Failure> {
        let failed = |e: Error| e.failure(&format!("`{command}` got no answer"));
        self.send(command).await.map_err(failed)?;
        self.goes_on_until(mark, self.answer).await.map_err(failed)
    }

    /// Waits up to `wait` until the command that goes on printed `mark` or came back to a prompt: what it
    /// printed meanwhile.
    pub async fn goes_on_until(&mut self, mark: &str, wait: Duration) -> Result<String, Error> {
        self.read_until(wait, |t| t.contains(mark) || cli::prompt(&cli::without_notices(t)).is_some()).await
    }

    /// Ends the session.
    pub async fn close(self) {
        let _ = self.channel.close().await;
        let _ = self.handle.disconnect(russh::Disconnect::ByApplication, "", "en").await;
    }

    async fn send(&mut self, line: &str) -> Result<(), Error> {
        self.unread.clear();
        self.channel
            .data_bytes(format!("{line}{ENTER}").into_bytes())
            .await
            .map_err(|e| Error::NoAnswer(format!("the session ended: {e}")))
    }

    /// Reads until `done` says what was read is complete, paging on where it stops at a pager.
    async fn read_until(&mut self, wait: Duration, done: impl Fn(&str) -> bool) -> Result<String, Error> {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if done(&self.unread) {
                return Ok(std::mem::take(&mut self.unread));
            }
            if cli::paged(&self.unread) {
                let cut = self.unread.rfind('\n').map_or(0, |n| n + 1);
                self.unread.truncate(cut);
                self.channel
                    .data_bytes(&b" "[..])
                    .await
                    .map_err(|e| Error::NoAnswer(format!("the session ended: {e}")))?;
            }
            let message = tokio::time::timeout_at(deadline, self.channel.wait())
                .await
                .map_err(|_| Error::NoAnswer(format!("no prompt came back within {} s", wait.as_secs())))?;
            match message {
                Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => {
                    self.unread.push_str(&cli::plain(&String::from_utf8_lossy(&data)));
                }
                Some(ChannelMsg::Eof | ChannelMsg::Close) | None => {
                    return Err(Error::NoAnswer("the session ended".into()));
                }
                Some(_) => {}
            }
        }
    }
}

/// Whether `command`, typed in `mode`, enters or leaves a radio (`wlan slot2`), SSID profile
/// (`wlan-ssid-profile …`) or security profile (`wlan-security-profile …`).
pub(crate) fn reconfigures(command: &str, mode: Option<&Mode>) -> bool {
    let mut words = command.split_whitespace();
    match (words.next(), words.next()) {
        (Some("exit"), None) => matches!(mode, Some(Mode::Config(m)) if m.starts_with("config-wlan")),
        (Some("wlan"), Some(slot)) => slot.starts_with("slot"),
        (Some("wlan-ssid-profile" | "wlan-security-profile"), Some(_)) => true,
        _ => false,
    }
}

/// Whether `command` reads something whose answer is long: its running configuration, or what its
/// radios hold, such as its Wi-Fi clients.
pub(crate) fn answers_long(command: &str) -> bool {
    ["show running-config", "show wireless-hal"].iter().any(|long| command.trim().starts_with(long))
}

/// Whether `text` ends at `prompt`, as a password prompt does, with nothing after it.
fn waits_for(text: &str, prompt: &str) -> bool {
    text.trim_end().ends_with(prompt)
}

/// `command` as it may be logged: a password's value left out.
fn shown(command: &str) -> String {
    match command.split_once(' ') {
        Some((key, _)) if key.contains("psk") || key == "password" => format!("{key} …"),
        _ => command.to_string(),
    }
}

/// Whether `methods` still offer sign-in by password, by either method.
fn by_password(methods: &russh::MethodSet) -> bool {
    methods.contains(&MethodKind::Password) || methods.contains(&MethodKind::KeyboardInteractive)
}

/// What a refusal of the password comes to: a refusal while sign-in by password is still offered,
/// the unit's lockout once it isn't (the refusal that locked it says nothing of the password).
fn refused(remaining: &russh::MethodSet) -> Error {
    if by_password(remaining) { Error::Password } else { Error::Locked }
}

/// Signs in as `admin` with `password`: by password, or where only that is offered, by keyboard
/// interactive with the password as the answer. One password, by one method, never both. No
/// sign-in by password offered is the unit's lockout.
async fn sign_in(handle: &mut client::Handle<Pinning>, password: &str) -> Result<(), Error> {
    let broke = |e: russh::Error| Error::NoAnswer(format!("its sign-in broke off: {e}"));
    let methods = match handle.authenticate_none(USER).await.map_err(broke)? {
        AuthResult::Success => return Ok(()),
        AuthResult::Failure { remaining_methods, .. } => remaining_methods,
    };
    if !by_password(&methods) {
        return Err(Error::Locked);
    }
    if methods.contains(&MethodKind::Password) {
        return match handle.authenticate_password(USER, password).await.map_err(broke)? {
            AuthResult::Success => Ok(()),
            AuthResult::Failure { remaining_methods, .. } => Err(refused(&remaining_methods)),
        };
    }
    let mut reply = handle.authenticate_keyboard_interactive_start(USER, None).await.map_err(broke)?;
    // A server may ask several rounds, some with no prompt at all; the password answers each prompt.
    for _ in 0..4 {
        match reply {
            KeyboardInteractiveAuthResponse::Success => return Ok(()),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, .. } => {
                return Err(refused(&remaining_methods));
            }
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                let answers = prompts.iter().map(|_| password.to_string()).collect();
                reply = handle.authenticate_keyboard_interactive_respond(answers).await.map_err(broke)?;
            }
        }
    }
    Err(Error::NoAnswer("its sign-in asked more than it should".into()))
}
