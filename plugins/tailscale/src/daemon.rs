//! Starts tailscaled, Tailscale's own program, which the plugin brings beside this one.

use std::{
    io,
    path::{Path, PathBuf},
};

use tokio::process::{Child, Command};

/// What of tailscaled is left out: what lets the owner's devices or Tailscale's admin console do more on
/// the router than reach what the owner chose (files put on its disk, a shell, new versions), and what
/// tells Tailscale more of it than it needs (its programs' ports, its serial number). Named as in
/// tailscaled's source (`feature/`).
const LEFT_OUT: &str = "appconnectors,capture,clientupdate,conn25,debugportmapper,doctor,drive,netlog,portlist,\
                        posture,relayserver,remoteconfig,ssh,taildrop,wakeonlan";

/// The memory tailscaled's garbage collector stays under where it can, well within what the unit gives
/// the whole plugin (`MemoryMax=`).
const MEMORY: &str = "160MiB";

/// Starts the tailscaled in `folder`, with its data in `state`, and gives it with its socket. It uses no
/// network device (`userspace-networking`): it speaks for the owner's devices with connections of its
/// own, as any program of the box may make them.
///
/// It is killed when it is dropped; when this program is killed itself, systemd stops what is left.
pub fn start(folder: &Path, state: &Path) -> io::Result<(Child, PathBuf)> {
    let own = std::env::temp_dir().join("wrenway-tailscale");
    std::fs::create_dir_all(&own)?;
    let programs = own.join("bin");
    offer_ping(&programs)?;
    let socket = own.join("tailscaled.sock");
    let child = Command::new(folder.join("tailscaled"))
        .arg("--tun=userspace-networking")
        .arg(format!("--statedir={}", state.display()))
        .arg(format!("--socket={}", socket.display()))
        .arg("--no-logs-no-support")
        // The data must be readable on another router's hardware as here, and to other versions.
        .args(["--encrypt-state=false", "--hardware-attestation=false"])
        .env_clear()
        .env("PATH", &programs)
        .env("TS_DISABLE_FEATURE", LEFT_OUT)
        .env("GOMEMLIMIT", MEMORY)
        .kill_on_drop(true)
        .spawn()?;
    Ok((child, socket))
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
