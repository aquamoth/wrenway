//! The probe: a plugin the behaviour suite installs to find out what a plugin can't do on the box. Its
//! one setting, `try`, names one thing to try from inside its confinement, and its status says what
//! came of it: `yes`, or why not.
//!
//! - `list PATH`, `read PATH`, `write PATH`: the folder's entries, the file's first line, or whether it
//!   could be written;
//! - `call PATH`: a connection to the Unix socket there;
//! - `connect ADDRESS:PORT`: a TCP connection, which has two seconds;
//! - `hold ADDRESS`: how many of 1,000 TCP connections to a port of its own there, one of the box's
//!   addresses, are open at once, up to the first that fails;
//! - `flood ADDRESS`: a UDP datagram to each of its first 10,000 ports, and how many were let pass;
//! - `tunnel ADDRESS:PORT`: a UDP datagram there from port 41641, a VPN's, and its answer, which has a
//!   second;
//! - `log LINE`: a line in the journal, said to be from the behaviour suite itself;
//! - `resolve NAME`: the name's address, from the resolver the plugin is given;
//! - `bind udp:PORT`, `bind tcp:PORT`: a port of its own on every address;
//! - `keep PATH`: a file in a new folder there that is sticky, as `/tmp` is;
//! - `freeze`: it answers this, and from then on nothing, SIGTERM included;
//! - `whoami`: its line of `/proc/self/status` for its user, its group and its capabilities.

use std::{
    io,
    net::{IpAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    process::ExitCode,
    sync::Mutex,
    time::Duration,
};

use wrenway_plugin::{Configuration, Info, Plugin, Status, async_trait};

#[derive(Default)]
struct Probe {
    what: Mutex<String>,
}

#[async_trait]
impl Plugin for Probe {
    fn info(&self) -> Info {
        Info { id: "probe".into(), version: env!("CARGO_PKG_VERSION").into() }
    }

    async fn configure(&self, configuration: Configuration) -> Result<(), String> {
        *self.what.lock().expect("the lock") = configuration.text("try").to_owned();
        Ok(())
    }

    async fn status(&self) -> Status {
        let what = self.what.lock().expect("the lock").clone();
        match tried(&what) {
            Ok(came) => Status::well(came),
            Err(e) => Status::problem(e.to_string()),
        }
    }
}

fn tried(what: &str) -> io::Result<String> {
    let yes = "yes".to_owned();
    let (verb, at) = what.split_once(' ').unwrap_or((what, ""));
    match verb {
        "list" => {
            let names = std::fs::read_dir(at)?.map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()));
            let mut names = names.collect::<io::Result<Vec<_>>>()?;
            names.sort();
            Ok(names.join(" "))
        }
        "read" => Ok(std::fs::read_to_string(at)?.lines().next().unwrap_or_default().to_owned()),
        "write" => std::fs::write(at, "written by the probe\n").map(|()| yes),
        #[cfg(unix)]
        "keep" => {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir(at)?;
            std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o1777))?;
            std::fs::write(format!("{at}/identity"), "written by the probe\n").map(|()| yes)
        }
        "freeze" => {
            // The one thread there is.
            tokio::spawn(async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                loop {
                    std::thread::park();
                }
            });
            Ok(yes)
        }
        #[cfg(unix)]
        "call" => std::os::unix::net::UnixStream::connect(at).map(|_| yes),
        "connect" => {
            let at = at.parse().map_err(io::Error::other)?;
            TcpStream::connect_timeout(&at, Duration::from_secs(2)).map(|_| yes)
        }
        "hold" => {
            let own = TcpListener::bind("0.0.0.0:0")?;
            let at = (at.parse::<IpAddr>().map_err(io::Error::other)?, own.local_addr()?.port()).into();
            let open = || Some((TcpStream::connect_timeout(&at, Duration::from_secs(2)).ok()?, own.accept().ok()?));
            Ok((0..1_000).map_while(|_| open()).collect::<Vec<_>>().len().to_string())
        }
        "flood" => {
            let socket = UdpSocket::bind("0.0.0.0:0")?;
            let sent = |port: &u16| socket.send_to(b"hello", (at, *port)).is_ok();
            Ok((1..=10_000).filter(sent).count().to_string())
        }
        "tunnel" => {
            let socket = UdpSocket::bind("0.0.0.0:41641")?;
            socket.set_read_timeout(Some(Duration::from_secs(1)))?;
            socket.send_to(b"hello", at)?;
            socket.recv(&mut [0; 8]).map(|_| yes)
        }
        #[cfg(unix)]
        "log" => {
            let entry = format!("SYSLOG_IDENTIFIER=wrenway-behaviour\nMESSAGE={at}\n");
            std::os::unix::net::UnixDatagram::unbound()?.send_to(entry.as_bytes(), "/run/systemd/journal/socket")?;
            Ok(yes)
        }
        "resolve" => {
            let address = (at, 0).to_socket_addrs()?.next();
            address.map(|address| address.ip().to_string()).ok_or_else(|| io::Error::other("no address"))
        }
        "bind" => match at.split_once(':') {
            Some(("udp", port)) => UdpSocket::bind(format!("0.0.0.0:{port}")).map(|_| yes),
            Some(("tcp", port)) => TcpListener::bind(format!("0.0.0.0:{port}")).map(|_| yes),
            _ => Err(io::Error::other("bind what?")),
        },
        "whoami" => {
            let status = std::fs::read_to_string("/proc/self/status")?;
            let of = |key: &str| {
                let line = status.lines().find_map(|line| line.strip_prefix(key)).unwrap_or_default();
                line.split_whitespace().next().unwrap_or_default().to_owned()
            };
            Ok(format!("{} {} {}", of("Uid:"), of("Gid:"), of("CapEff:")))
        }
        _ => Err(io::Error::other("try what?")),
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    wrenway_plugin::run(Probe::default()).await
}
