//! The unit's FTP server, as far as putting an image on it goes: its CLI reference's session
//! (§23.6.3), and TLS on both connections as RFC 4217 has it. No real unit's session over TLS was
//! captured when this was written.

use std::net::IpAddr;

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
};

use super::{Fault, ZyxelNwa};

/// How it is set, and where it listens.
#[derive(Debug, Default)]
pub(super) struct Server {
    pub active: bool,
    pub tls_required: bool,
    pub port: u16,
}

impl Server {
    /// As `show ip ftp server status` prints it.
    pub fn status(&self) -> String {
        let yes = |on: bool| if on { "yes" } else { "no" };
        format!(
            "active     : {}\nport       : {}\ncertificate: default\nTLS        : {}",
            yes(self.active),
            self.port,
            yes(self.tls_required)
        )
    }
}

/// `der` as `show ca category … format pem` prints it.
pub(super) fn pem(der: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text: String = der
        .chunks(3)
        .flat_map(|chunk| {
            let bits = chunk.iter().chain([&0; 2]).take(3).fold(0u32, |bits, b| bits << 8 | u32::from(*b));
            let letter = |n: usize| match n <= chunk.len() {
                true => char::from(LETTERS[(bits >> (18 - 6 * n) & 63) as usize]),
                false => '=',
            };
            [letter(0), letter(1), letter(2), letter(3)]
        })
        .collect();
    let lines: Vec<&str> = text.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).unwrap_or_default()).collect();
    format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----", lines.join("\n"))
}

trait Stream: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Stream for T {}

impl ZyxelNwa {
    pub(super) async fn serve_ftp(self, listener: TcpListener) {
        loop {
            let Ok((stream, _)) = listener.accept().await else { return };
            let _ = stream.set_nodelay(true);
            if self.down() || !self.inner().ftp.active {
                continue;
            }
            let unit = self.clone();
            tokio::spawn(async move {
                let _ = unit.ftp_session(stream).await;
            });
        }
    }

    async fn ftp_session(&self, stream: TcpStream) -> std::io::Result<()> {
        let ip = stream.local_addr()?.ip();
        let acceptor = tokio_rustls::TlsAcceptor::from(self.certificate.0.clone());
        let mut control: BufReader<Box<dyn Stream>> = BufReader::new(Box::new(stream));
        let (mut secured, mut private, mut user, mut signed_in) = (false, false, String::new(), false);
        let mut passive: Option<TcpListener> = None;
        control.write_all(b"220 FTP Server [192.0.2.10]\r\n").await?;
        loop {
            let mut line = String::new();
            if control.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            let (command, argument) = line.trim_end().split_once(' ').unwrap_or((line.trim_end(), ""));
            let answer = match command.to_ascii_uppercase().as_str() {
                "AUTH" if argument == "TLS" && !secured => {
                    control.write_all(b"234 AUTH TLS successful\r\n").await?;
                    control = BufReader::new(Box::new(acceptor.accept(control.into_inner()).await?));
                    secured = true;
                    continue;
                }
                "USER" | "PASS" if !secured && self.inner().ftp.tls_required => {
                    "550 SSL/TLS required on the control channel".into()
                }
                "USER" => {
                    user = argument.into();
                    format!("331 Password required for {argument}")
                }
                "PASS" => {
                    let mut inner = self.inner();
                    inner.sign_ins += 1;
                    signed_in = user == "admin" && inner.running.admin.as_deref() == Some(argument);
                    if !signed_in {
                        inner.wrong += 1;
                    }
                    if signed_in { "230 User admin logged in" } else { "530 Login incorrect." }.into()
                }
                _ if !signed_in => "530 Please login with USER and PASS".into(),
                "PBSZ" => "200 PBSZ 0 successful".into(),
                "PROT" => {
                    private = argument == "P";
                    "200 Protection set".into()
                }
                "TYPE" => "200 Type set to I".into(),
                "PASV" => {
                    let listener = TcpListener::bind((ip, 0)).await?;
                    let [high, low] = listener.local_addr()?.port().to_be_bytes();
                    passive = Some(listener);
                    let ip = match ip {
                        IpAddr::V4(ip) => ip.octets().map(|b| b.to_string()).join(","),
                        IpAddr::V6(_) => "0,0,0,0".into(),
                    };
                    format!("227 Entering Passive Mode ({ip},{high},{low}).")
                }
                "STOR" => {
                    let Some(listener) = passive.take() else {
                        control.write_all(b"425 Unable to build data connection\r\n").await?;
                        continue;
                    };
                    let (stream, _) = listener.accept().await?;
                    control.write_all(b"150 Accepted data connection\r\n").await?;
                    let mut data: Box<dyn Stream> =
                        if private { Box::new(acceptor.accept(stream).await?) } else { Box::new(stream) };
                    let slow = self.inner().faults.iter().find_map(|f| match f {
                        Fault::SlowToTake(ms) => Some(std::time::Duration::from_millis(*ms)),
                        _ => None,
                    });
                    tokio::time::sleep(slow.unwrap_or_default()).await;
                    let mut image = Vec::new();
                    data.read_to_end(&mut image).await?;
                    control.write_all(b"999-File successfully transferred\r\n999 firmware verifying...\r\n").await?;
                    let refuses = self.inner().faults.contains(&Fault::RefusesImage);
                    match crate::makers::read_image(&image, "zyxel").filter(|_| !refuses) {
                        Some(image) => {
                            self.inner().log.push(format!("ftp: {argument}"));
                            let said = "999 firmware updating...\r\n999 Please Wait about 5 minutes!!\r\n999 Do not poweroff or reset,\r\n999 system will reboot automatically after finished updating.\r\n226 226 Transfer complete.\r\n";
                            control.write_all(said.as_bytes()).await?;
                            self.upgrades_to(&image.version);
                            return Ok(());
                        }
                        None => "999 firmware verify failed!".into(),
                    }
                }
                "QUIT" => return Ok(()),
                _ => "500 command not understood".into(),
            };
            control.write_all(format!("{answer}\r\n").as_bytes()).await?;
        }
    }
}
