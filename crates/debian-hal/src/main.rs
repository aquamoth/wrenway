//! `wrenway-debian-hal`: the Debian HAL as a program. See `lib.rs`.
//!
//! It takes its socket from systemd (or binds `--socket` when started by hand), finds its ports,
//! tells systemd it is ready, then serves the core, telling systemd every 10 seconds that it is
//! alive, runs the clock and the internet off area's timer, follows what each port sees upstream
//! (asking on the served ports itself, with the probe) and the leases its DHCP server hands out,
//! and reads back what it converged, putting back what drifted (the drift loop). It changes
//! nothing on the box when it starts: it waits for the core.
//!
//! Exit codes: 0 when stopped (SIGTERM, Ctrl-C), 1 when it can't start (its socket, its ports, its
//! timers) or a timer fails, 2 when its command line is wrong.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("wrenway-debian-hal: the Debian HAL runs on Linux only");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{path::PathBuf, process::ExitCode, sync::Arc};

    use clap::Parser;
    use wrenway_debian_hal::{
        drift,
        hal::DebianHal,
        interfaces,
        ports::{Port, PortTable},
        systemd,
        timerfd::Timerfd,
    };
    use wrenway_hal::varlink::{Endpoint, HalServer, Listener};

    /// The Debian HAL. On the box systemd starts it on the core's first connection to its socket.
    #[derive(Debug, Parser)]
    #[command(name = "wrenway-debian-hal", version)]
    struct Cli {
        /// The model's port table, when it has one: one port per line, port 1 first, each
        /// `pci ADDRESS`, `usb PATH` or `name INTERFACE`. Without the file the ports are numbered
        /// by the general rule: PCI NICs in PCI order, then USB NICs in USB path order.
        #[arg(long, value_name = "FILE", default_value = "/usr/lib/wrenway/ports.conf")]
        ports: PathBuf,

        /// The socket to listen on when systemd hands over none: a Unix socket (unix:PATH, or just
        /// PATH) or TCP on the loopback (tcp:127.0.0.1:PORT).
        #[arg(long, value_name = "SOCKET", default_value = "/run/wrenway/hal.sock")]
        socket: Endpoint,

        /// Let the LAN bridge reach sshd (port 22) too: the debug profile's. The shipped image has
        /// no sshd and doesn't pass it.
        #[arg(long)]
        ssh: bool,
    }

    pub fn main() -> ExitCode {
        let cli = Cli::parse();
        // The journal stamps each line, so the log has no time of its own, and colours only a terminal.
        tracing_subscriber::fmt()
            .without_time()
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
            .init();
        // One thread: a zlink server stays on the thread that runs it.
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a Tokio runtime");
        match runtime.block_on(run(cli)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("wrenway-debian-hal: {e}");
                ExitCode::FAILURE
            }
        }
    }

    async fn run(cli: Cli) -> Result<(), String> {
        let listener = match systemd::socket().map_err(|e| format!("the socket systemd passed: {e}"))? {
            Some(socket) => Listener::handed_over(socket).map_err(|e| format!("the socket systemd passed: {e}"))?,
            None => cli.socket.bind().await.map_err(|e| format!("{}: {e}", cli.socket))?,
        };
        let ports = ports(&cli.ports)?;
        tracing::info!("listening on {}; ports: {}", listener.endpoint(), describe(&ports));

        let timer = Timerfd::new().map_err(|e| format!("can't make the clock's timer: {e}"))?;
        let internet_off_timer =
            Timerfd::new().map_err(|e| format!("can't make the internet off area's timer: {e}"))?;
        let hal = DebianHal::new(ports);
        let hal = Arc::new(if cli.ssh { hal.admitting_ssh() } else { hal });
        // systemd names the HAL's runtime directory (`RuntimeDirectory=`), which it keeps across the
        // HAL's restarts and empties at boot. Started by hand, the HAL keeps nothing.
        let kept = std::env::var_os("RUNTIME_DIRECTORY").map(|dir| PathBuf::from(dir).join("upstream.json"));
        // The behaviour suite reads back sooner; the image never sets it.
        let every = drift::read_back_every(std::env::var(drift::READ_BACK_EVERY_VARIABLE).ok().as_deref());
        let server = HalServer::listen(hal.clone(), listener);
        if let Err(e) = systemd::ready() {
            tracing::warn!("can't tell systemd the HAL is ready: {e}");
        }
        tokio::select! {
            r = server.run_until(stopped()) => r.map_err(|e| e.to_string()),
            () = systemd::keep_alive() => Ok(()),
            r = hal.clock().run(timer) => r.map_err(|e| format!("the clock's timer failed: {e}")),
            r = hal.keep_internet_off(internet_off_timer) => {
                r.map_err(|e| format!("the internet off area's timer failed: {e}"))
            }
            () = hal.watch_upstream(kept) => Ok(()),
            () = hal.follow_leases() => Ok(()),
            () = hal.probe() => Ok(()),
            () = hal.follow_presence() => Ok(()),
            () = hal.watch_drift(every) => Ok(()),
        }
    }

    /// The ports: by the model's table when there is one, else by the general rule, each with its
    /// interface now.
    fn ports(table: &std::path::Path) -> Result<Vec<Port>, String> {
        let found = interfaces::found(std::path::Path::new(interfaces::SYSFS))
            .map_err(|e| format!("can't list the network interfaces: {e}"))?;
        let table = match std::fs::read_to_string(table) {
            Ok(text) => PortTable::parse(&text).map_err(|e| format!("{}: {e}", table.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => PortTable::general_rule(&found),
            Err(e) => return Err(format!("{}: {e}", table.display())),
        };
        Ok(table.resolve(&found))
    }

    fn describe(ports: &[Port]) -> String {
        if ports.is_empty() {
            return "none".into();
        }
        let port = |p: &Port| format!("{} = {}", p.number, p.interface.as_deref().unwrap_or("(none now)"));
        ports.iter().map(port).collect::<Vec<_>>().join(", ")
    }

    /// SIGTERM, as systemd stops it, or Ctrl-C.
    async fn stopped() {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("a SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = terminate.recv() => {}
        }
    }
}
