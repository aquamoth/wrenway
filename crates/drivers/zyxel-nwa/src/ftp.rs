//! Newer firmware, put on the unit over its own FTP server (#416), the one way its CLI reference
//! gives (§23.6.3): the image is put in the root, the unit checks it, writes it to its other slot
//! and restarts into it by itself, its settings and password kept.
//!
//! **Its password is never sent in the clear.** The server is told to require TLS, and shows the
//! certificate its CLI, reached over the pinned SSH host key, says it has: any other, and nothing is
//! sent. Turned on for the upload and never saved, so the restart turns it off again.

use std::{net::Ipv4Addr, path::Path, time::Duration};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use wrenway_adoption::{
    Failure,
    http::{Connector, Stream, fingerprint_of_pem, pinned_tls},
};

use crate::{
    cli,
    ssh::{Shell, USER},
};

/// How long the unit may take to receive its image: 40 MB, encrypted, on an access point's processor.
const UPLOAD: Duration = Duration::from_secs(10 * 60);
/// How long it may take to check it, once it has it all.
const VERIFY: Duration = Duration::from_secs(5 * 60);
/// How long it may take to write it, once it began.
const INSTALLS: Duration = Duration::from_secs(5 * 60);
/// How long its FTP server may take to listen, once turned on.
const STARTS: Duration = Duration::from_secs(20);

/// Its FTP server, as `show ip ftp server status` tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub active: bool,
    pub port: u16,
    pub certificate: String,
    pub tls_required: bool,
}

pub fn server(answer: &str) -> Option<Server> {
    let fields = cli::fields(answer);
    Some(Server {
        active: fields.get("active")? == "yes",
        port: fields.get("port")?.parse().ok()?,
        certificate: fields.get("certificate")?.clone(),
        tls_required: fields.get("tls")? == "yes",
    })
}

/// Turns its FTP server on over TLS, in `shell` in configuration mode: how it was, and the
/// fingerprint of the certificate it shows.
pub async fn turn_on(shell: &mut Shell) -> Result<(Server, String), Failure> {
    let status = shell.run("show ip ftp server status").await?;
    let was = server(&status).ok_or_else(|| Failure::new("it doesn't tell how its FTP server is set"))?;
    let known = was.certificate.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !known || was.certificate.is_empty() {
        return Err(Failure::new("it doesn't tell which certificate its FTP server shows"));
    }
    let certificate = shell.run(&format!("show ca category local name {} format pem", was.certificate)).await?;
    let pin = fingerprint_of_pem(&certificate)
        .ok_or_else(|| Failure::new("it doesn't show the certificate of its FTP server"))?;
    if !was.tls_required {
        shell.run("ip ftp server tls-required").await?;
    }
    if !was.active {
        shell.run("ip ftp server").await?;
    }
    Ok((was, pin))
}

/// Puts its FTP server back as it `was`, after an upload that failed. Never after one it took: it is
/// writing its firmware then, and the restart puts it back.
pub async fn put_back(shell: &mut Shell, was: &Server) -> Result<(), Failure> {
    if !was.active {
        shell.run("no ip ftp server").await?;
    }
    if !was.tls_required {
        shell.run("no ip ftp server tls-required").await?;
    }
    Ok(())
}

/// Puts the image at `path` on the unit at `at` as `name`, its FTP server on `port` showing the
/// certificate `pin` is of, and answers once it is installing it.
#[allow(clippy::too_many_arguments)]
pub async fn put(
    connector: &Connector,
    at: Ipv4Addr,
    port: u16,
    pin: &str,
    password: &str,
    path: &Path,
    name: &str,
    answer: Duration,
) -> Result<(), Failure> {
    let mut control = Control::open(connector, at, port, answer).await?;
    control.expect("AUTH TLS", &[234]).await?;
    let mut control = control.secured(at, pin).await?;
    control.expect(&format!("USER {USER}"), &[331]).await?;
    control.expect(&format!("PASS {password}"), &[230]).await?;
    control.expect("PBSZ 0", &[200]).await?;
    // The image is no secret, and the unit checks it: in the clear where it can't do otherwise.
    let private = control.ask("PROT P").await?.0 == 200;
    control.expect("TYPE I", &[200]).await?;
    let passive = control.expect("PASV", &[227]).await?;
    let data_port = passive_port(&passive).ok_or_else(|| Failure::new("its FTP server gave no port for the image"))?;
    let data = within(answer, "its FTP server took no connection for the image", connector.connect(at, data_port));
    let data =
        data.await?.map_err(|e| Failure::new(format!("its FTP server took no connection for the image: {e}")))?;

    control.send(&format!("STOR {name}")).await?;
    // Whether it agrees before or after the image's connection is encrypted differs by server.
    let mut data = if private {
        let mut secured = Box::pin(pinned_tls(data, at, pin));
        tokio::select! {
            data = &mut secured => {
                let data = data?;
                agreed(control.reply(answer).await?)?;
                data
            }
            // A real unit an upload was broken off on takes no other before it restarts.
            reply = control.reply(answer) => {
                agreed(reply.map_err(|_| Failure::new("it takes no image now: restart it, then try again"))?)?;
                within(answer, "its FTP server didn't encrypt the image's connection", secured).await??
            }
        }
    } else {
        agreed(control.reply(answer).await?)?;
        data
    };
    let broke = |e: std::io::Error| Failure::new(format!("its FTP server broke off the image: {e}"));
    let mut image = tokio::fs::File::open(path)
        .await
        .map_err(|e| Failure::new(format!("the firmware's file couldn't be read: {e}")))?;
    let sent = async {
        tokio::io::copy(&mut image, &mut data).await?;
        data.shutdown().await
    };
    within(UPLOAD, "it took too long to take the image", sent).await?.map_err(broke)?;
    // Kept open and read until the unit answers: closed with something of the unit's unread, as TLS's own
    // messages are, the connection is reset, and the unit loses what it hasn't read of the image.
    let kept_open = async {
        let _ = tokio::io::copy(&mut data, &mut tokio::io::sink()).await;
        std::future::pending::<()>().await;
    };
    tokio::select! {
        answered = control.installing() => answered,
        () = kept_open => unreachable!("it is kept open until the unit answers"),
    }
}

/// What `future` gives within `wait`, or a failure that says `else_why`.
async fn within<T>(wait: Duration, else_why: &str, future: impl Future<Output = T>) -> Result<T, Failure> {
    tokio::time::timeout(wait, future).await.map_err(|_| Failure::new(else_why))
}

/// Whether it takes the file: `150`, or `125`.
fn agreed((code, text): (u16, String)) -> Result<(), Failure> {
    if (100..200).contains(&code) { Ok(()) } else { Err(Failure::new(format!("it refused the image: {text}"))) }
}

/// The port a `227` answer gives: `227 Entering Passive Mode (192,0,2,7,200,13)`. The address in it
/// isn't used: the image goes to the unit alone.
fn passive_port(answer: &str) -> Option<u16> {
    let numbers = answer.split_once('(')?.1.split(')').next()?;
    let numbers: Vec<u8> = numbers.split(',').map(|n| n.trim().parse().ok()).collect::<Option<_>>()?;
    match numbers[..] {
        [_, _, _, _, high, low] => Some(u16::from_be_bytes([high, low])),
        _ => None,
    }
}

/// What a line of the final answer says of the image.
#[derive(Debug, PartialEq, Eq)]
enum Said {
    Installing,
    Refused,
    Nothing,
}

/// Its words while it installs one, as a real unit said them (`transcripts/v7.12-acge.1/ftp-upgrade.txt`)
/// and as its CLI reference has them, which numbers them 226: `999 firmware verifying...`,
/// `999 firmware updating...`, `999 system will reboot automatically after finished updating.`
fn said(line: &str) -> Said {
    let line = line.to_ascii_lowercase();
    if ["fail", "error", "invalid", "incorrect", "wrong"].iter().any(|word| line.contains(word)) {
        Said::Refused
    } else if ["updating", "reboot"].iter().any(|word| line.contains(word)) {
        Said::Installing
    } else {
        Said::Nothing
    }
}

/// The FTP control connection.
struct Control {
    stream: BufReader<Box<dyn Stream>>,
    answer: Duration,
}

impl Control {
    /// Connected and greeted: its server may still be starting.
    async fn open(connector: &Connector, at: Ipv4Addr, port: u16, answer: Duration) -> Result<Control, Failure> {
        let until = tokio::time::Instant::now() + STARTS;
        loop {
            let greeted = async {
                let stream = within(answer, "its FTP server doesn't answer", connector.connect(at, port)).await?;
                let stream = stream.map_err(|e| Failure::new(format!("its FTP server doesn't answer: {e}")))?;
                let mut control = Control { stream: BufReader::new(stream), answer };
                match control.reply(answer).await? {
                    (220, _) => Ok(control),
                    (_, text) => Err(Failure::new(format!("its FTP server refused the router: {text}"))),
                }
            };
            match greeted.await {
                Err(_) if tokio::time::Instant::now() < until => tokio::time::sleep(Duration::from_millis(500)).await,
                greeted => return greeted,
            }
        }
    }

    /// The same connection over TLS, once `AUTH TLS` was agreed to.
    async fn secured(self, at: Ipv4Addr, pin: &str) -> Result<Control, Failure> {
        // Anything it sent already would be read as if it came encrypted.
        if !self.stream.buffer().is_empty() {
            return Err(Failure::new("its FTP server said more than it was asked"));
        }
        let secured = pinned_tls(self.stream.into_inner(), at, pin);
        let stream = within(self.answer * 2, "its FTP server didn't take TLS", secured).await??;
        Ok(Control { stream: BufReader::new(stream), answer: self.answer })
    }

    async fn send(&mut self, line: &str) -> Result<(), Failure> {
        let broke = |e: std::io::Error| Failure::new(format!("its FTP server broke off: {e}"));
        self.stream.get_mut().write_all(format!("{line}\r\n").as_bytes()).await.map_err(broke)?;
        self.stream.get_mut().flush().await.map_err(broke)
    }

    /// The next line it sends; `None` once it hung up.
    async fn line(&mut self) -> Result<Option<String>, Failure> {
        let mut line = Vec::new();
        match self.stream.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => Ok(None),
            Ok(_) => Ok(Some(String::from_utf8_lossy(&line).trim_end().to_string())),
        }
    }

    /// Its next whole answer: the code, and its last line's text.
    async fn reply(&mut self, wait: Duration) -> Result<(u16, String), Failure> {
        let read = async {
            loop {
                let line = self.line().await?.ok_or_else(|| Failure::new("its FTP server hung up"))?;
                tracing::debug!("its FTP server says {line}");
                if let Some((code, text)) = last_line(&line) {
                    return Ok((code, text.to_string()));
                }
            }
        };
        within(wait, "its FTP server gave no answer", read).await?
    }

    async fn ask(&mut self, command: &str) -> Result<(u16, String), Failure> {
        self.send(command).await?;
        self.reply(self.answer).await
    }

    /// Asks `command` and gives its answer's text, a failure unless its code is one of `codes`.
    async fn expect(&mut self, command: &str, codes: &[u16]) -> Result<String, Failure> {
        let (code, text) = self.ask(command).await?;
        if codes.contains(&code) {
            return Ok(text);
        }
        // Never the password: its command alone.
        let command = command.split(' ').next().unwrap_or_default();
        let why = format!("its FTP server refused {command}: {text}");
        Err(if command == "PASS" { Failure::refused(why) } else { Failure::new(why) })
    }

    /// Waits, once it has the whole image, until it hangs up to restart into it, or has said for
    /// [`INSTALLS`] that it installs it. The connection stays open until then: a unit left while it
    /// checked its image installed nothing. One that hangs up without a word may be restarting: whether
    /// it took it shows when it is back.
    async fn installing(&mut self) -> Result<(), Failure> {
        let mut until = tokio::time::Instant::now() + VERIFY;
        let mut installs = false;
        loop {
            let line = match tokio::time::timeout_at(until, self.line()).await {
                Ok(line) => line?,
                Err(_) if installs => return Ok(()),
                Err(_) => return Err(Failure::new("it didn't say whether it takes the image")),
            };
            let Some(line) = line else { return Ok(()) };
            tracing::info!("the unit says of its image: {line}");
            match (said(&line), last_line(&line)) {
                // What it is at comes as `999`, no code of FTP's.
                (Said::Refused, _) | (_, Some((400..600, _))) => {
                    return Err(Failure::new(format!("it refused the image: {line}")));
                }
                (Said::Installing, _) if !installs => {
                    installs = true;
                    until = tokio::time::Instant::now() + INSTALLS;
                }
                _ => {}
            }
        }
    }
}

/// The code and text of an answer's last line: `226 Done`, not `226-firmware verifying...`.
fn last_line(line: &str) -> Option<(u16, &str)> {
    let (code, rest) = line.split_at_checked(3)?;
    let code = code.parse().ok()?;
    match rest.chars().next() {
        None => Some((code, "")),
        Some(' ') => Some((code, rest.trim())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_server_reads_as_the_unit_tells_it() {
        let status = include_str!("../transcripts/v7.12-acge.1/adopted.txt");
        let (_, status) = status.split_once("show ip ftp server status").unwrap();
        let status = status.split("Router(config)#").next().unwrap();
        assert_eq!(
            server(status),
            Some(Server { active: false, port: 21, certificate: "default".into(), tls_required: false })
        );
        assert_eq!(server("% Parse error"), None);
    }

    #[test]
    fn an_answer_ends_at_the_line_with_a_space_after_its_code() {
        assert_eq!(last_line("226-firmware verifying..."), None);
        assert_eq!(last_line("226 Transfer complete"), Some((226, "Transfer complete")));
        assert_eq!(last_line("nonsense"), None);
        assert_eq!(passive_port("Entering Passive Mode (192,0,2,7,200,13)"), Some(200 * 256 + 13));
        assert_eq!(passive_port("Entering Passive Mode"), None);
    }

    #[test]
    fn the_unit_says_whether_it_installs_the_image() {
        assert_eq!(said("226-firmware verifying..."), Said::Nothing);
        assert_eq!(said("226-firmware updating..."), Said::Installing);
        assert_eq!(said("226-system will reboot automatically after finished updating."), Said::Installing);
        assert_eq!(said("226-firmware verify failed"), Said::Refused);

        let real = include_str!("../transcripts/v7.12-acge.1/ftp-upgrade.txt");
        let (_, real) = real.split_once("150 Accepted data connection\n").unwrap();
        assert!(real.lines().all(|line| said(line) != Said::Refused));
        assert!(real.lines().any(|line| said(line) == Said::Installing));
        assert_eq!(real.lines().last().and_then(last_line), Some((226, "226 Transfer complete.")));
    }
}
