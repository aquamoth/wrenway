//! Starts tailscaled, Tailscale's own program, which the plugin brings beside this one.

use std::{
    io,
    path::{Path, PathBuf},
    process::Stdio,
};

use tokio::{
    io::{AsyncBufReadExt, AsyncRead, BufReader},
    process::{Child, Command},
};

/// What of tailscaled is left out: what lets the owner's devices or Tailscale's admin console do more on
/// the router than reach what the owner chose (files put on its disk, a shell, new versions), what opens
/// a port towards the internet on a router in front of this one, and what tells Tailscale more of it than
/// it needs (its programs' ports, its serial number). Named as in tailscaled's source (`feature/`).
const LEFT_OUT: &str = "appconnectors,capture,clientupdate,conn25,debugportmapper,doctor,drive,netlog,portlist,\
                        portmapper,posture,relayserver,remoteconfig,ssh,taildrop,wakeonlan";

/// The port its tunnels use, Tailscale's own choice where it has one: the router's firewall goes by it
/// where a device at home whose internet is off has a tunnel to the router
/// (`crates/debian-hal/src/render/nftables.rs`, `TUNNEL`). tailscaled takes another when the owner's
/// network tells it to ([`crate::tailnet::Seen::keeps_its_port`]).
pub const TUNNEL: u16 = 41641;

/// The memory tailscaled's garbage collector stays under where it can, well within what the unit gives
/// the whole plugin (`MemoryMax=`).
const MEMORY: &str = "160MiB";

/// What tailscaled starts with, on top of what it was last set to: it serves nobody until the keeper has
/// set it as wanted now, and lets it be set (`ipn/conf.go` in its source).
const AT_FIRST: &str = r#"{ "version": "alpha0", "Locked": false, "Enabled": false }"#;

/// The plugin's folder for what lasts as long as it runs.
fn own() -> PathBuf {
    std::env::temp_dir().join("wrenway-tailscale")
}

/// Where tailscaled takes calls once it is started.
pub fn socket() -> PathBuf {
    own().join("tailscaled.sock")
}

/// Starts the tailscaled in `folder`, with its data in `state`. It uses no
/// network device (`userspace-networking`): it speaks for the owner's devices with connections of its
/// own, as any program of the box may make them.
///
/// It is killed when it is dropped; when this program is killed itself, systemd stops what is left.
pub fn start(folder: &Path, state: &Path) -> io::Result<Child> {
    let programs = own().join("bin");
    offer_ping(&programs)?;
    let at_first = own().join("at-first.json");
    std::fs::write(&at_first, AT_FIRST)?;
    let mut child = Command::new(folder.join("tailscaled"))
        .arg("--tun=userspace-networking")
        .arg(format!("--statedir={}", state.display()))
        .arg(format!("--socket={}", socket().display()))
        .arg(format!("--config={}", at_first.display()))
        .arg(format!("--port={TUNNEL}"))
        .arg("--no-logs-no-support")
        // The data must be readable on another router's hardware as here, and to other versions.
        .args(["--encrypt-state=false", "--hardware-attestation=false"])
        .env_clear()
        .env("PATH", &programs)
        .env("TS_DISABLE_FEATURE", LEFT_OUT)
        .env("GOMEMLIMIT", MEMORY)
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    if let Some(log) = child.stderr.take() {
        tokio::spawn(pass_on(log));
    }
    Ok(child)
}

/// Makes this program tailscaled's `ping` ([`crate::ping`]), in the folder `programs`.
fn offer_ping(programs: &Path) -> io::Result<()> {
    std::fs::create_dir_all(programs)?;
    let link = programs.join("ping");
    match std::fs::remove_file(&link) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    std::os::unix::fs::symlink(std::env::current_exe()?, link)
}

/// Passes on what tailscaled logs, but for the links in it: it logs the sign-in link whole, and whoever
/// has that can sign the router in to a network of their own.
async fn pass_on(log: impl AsyncRead + Unpin) {
    let mut lines = BufReader::new(log).split(b'\n');
    while let Ok(Some(line)) = lines.next_segment().await {
        eprintln!("{}", without_links(&String::from_utf8_lossy(&line)));
    }
}

/// `line` with each web address in it cut to its host.
fn without_links(line: &str) -> String {
    let mut parts = line.split("https://");
    let mut kept = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let host = part.find(|c: char| !(c.is_ascii_alphanumeric() || ".-:".contains(c))).unwrap_or(part.len());
        let address = part.find(|c: char| c.is_whitespace() || "\"'<>()".contains(c)).unwrap_or(part.len());
        kept += &format!("https://{}", &part[..host]);
        if address > host {
            kept += "/…";
        }
        kept += &part[address.max(host)..];
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_tailscaled_logs_is_passed_on_without_the_sign_in_link() {
        for (logged, passed) in [
            ("AuthURL is https://login.example.com/a/1b2c3d", "AuthURL is https://login.example.com/…"),
            (
                "To start, visit: \"https://login.example.com/a/1b2c3d\" (now)",
                "To start, visit: \"https://login.example.com/…\" (now)",
            ),
            (
                "https://a.example.com:443 and https://b.example.com?k=1 fail",
                "https://a.example.com:443 and https://b.example.com/… fail",
            ),
            ("magicsock: ready", "magicsock: ready"),
        ] {
            assert_eq!(without_links(logged), passed);
        }
    }
}
