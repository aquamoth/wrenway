//! `wrenway-debian-hal`: the Debian HAL as a program. See `lib.rs`.
//!
//! It takes its socket from systemd (or binds `--socket` when started by hand), finds its ports,
//! tells systemd it is ready, then serves the core, telling systemd every 10 seconds that it is
//! alive, runs the clock and the internet off area's timer, follows what each port sees upstream
//! (asking on the served ports itself, with the probe) and the leases its DHCP server hands out,
//! keeps the plugins running, and reads back what it converged, putting back what drifted (the drift loop). It changes
//! nothing on the box when it starts: it waits for the core, and logs what it leaves as it is.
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
    use std::{
        path::{Path, PathBuf},
        process::ExitCode,
        sync::Arc,
    };

    use clap::Parser;
    use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
    use wrenway_debian_hal::{
        box_id, drift,
        hal::DebianHal,
        interfaces, internet, live, openwrt, phones, platform, plugins,
        ports::{Nic, Port, PortTable},
        presence, render, systemd,
        timerfd::Timerfd,
    };
    use wrenway_hal::{
        restart::restarting,
        varlink::{Endpoint, HalServer, Listener, QuietDisconnects},
    };

    /// The Debian HAL. On the box systemd starts it on the core's first connection to its socket.
    #[derive(Debug, Parser)]
    #[command(name = "wrenway-debian-hal", version)]
    struct Cli {
        /// The model's port table, when it has one: one port per line, port 1 first, each
        /// `pci ADDRESS`, `board PATH`, `usb PATH` or `name INTERFACE`. Without the file the ports
        /// are numbered by the general rule: built-in NICs first, PCI NICs in PCI order then the
        /// others by their path on the board, then USB NICs in USB path order, as found at the first
        /// start since boot (kept in the runtime directory).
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
        // The core restarting is ordinary: the socket logs it at info, and zlink's warning of it is
        // dropped (`QuietDisconnects`).
        tracing_subscriber::fmt()
            .without_time()
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
            .finish()
            .with(QuietDisconnects)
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
        let listener = match Listener::from_systemd().map_err(|e| format!("the socket systemd passed: {e}"))? {
            Some(listener) => listener,
            None => {
                let listener = cli.socket.bind().await.map_err(|e| format!("{}: {e}", cli.socket))?;
                for_the_group(listener.endpoint()).map_err(|e| format!("{}: {e}", cli.socket))?;
                listener
            }
        };
        // systemd names the HAL's runtime directory (`RuntimeDirectory=`), which it keeps across the
        // HAL's restarts and empties at boot. Started by hand, the HAL keeps nothing.
        let runtime = std::env::var_os("RUNTIME_DIRECTORY").map(PathBuf::from);
        if platform::openwrt()
            && let Err(e) = openwrt::switch_ports::make_missing(Path::new(interfaces::SYSFS)).await
        {
            tracing::warn!("a port of the box's switch is missing: {e}");
        }
        let ports = runtime.as_ref().map(|dir| dir.join("ports.conf"));
        let hal = DebianHal::new(table(&cli.ports, ports.as_deref())?, interfaces::SYSFS);
        let hal = {
            let (box_id, model) = this_box(&hal.ports());
            hal.on_box(box_id, model)
        };
        tracing::info!("listening on {}; ports: {}", listener.endpoint(), describe(&hal.ports()));
        hal.log_left_alone().await;

        let timer = Timerfd::new().map_err(|e| format!("can't make the clock's timer: {e}"))?;
        let internet_off_timer =
            Timerfd::new().map_err(|e| format!("can't make the internet off area's timer: {e}"))?;
        let hal = if cli.ssh { hal.admitting_ssh() } else { hal };
        // The relays' sockets go beside the HAL's own.
        let hal = match listener.endpoint() {
            Endpoint::Unix(path) => hal.on_socket(path.clone()),
            Endpoint::Tcp(_) => hal,
        };
        // Decided once, at boot: `/var` is a RAM drive on a box that runs from the install stick,
        // and on one whose card couldn't take its layout.
        let state = if platform::openwrt() { live::OPENWRT } else { live::VAR };
        let found = live::of(Path::new(state), Path::new("/"));
        if found.live {
            tracing::info!("the box runs live, from the install stick: /var is in memory");
        }
        if let Some(problem) = found.card {
            tracing::warn!("the card couldn't take /var and the second slot ({problem:?}): /var is in memory");
        }
        // The behaviour suite overrides these timers via drop-ins; the image never sets them.
        let env = |name: &str| std::env::var(name).ok();
        let every = drift::read_back_every(env(drift::READ_BACK_EVERY_VARIABLE).as_deref());
        let presence_grace = presence::grace(env(presence::GRACE_VARIABLE).as_deref());
        let reachable_ms = presence::reachable_for_ms(env(presence::REACHABLE_FOR_MS_VARIABLE).as_deref());
        let passing_every = internet::every(env(internet::PASSING_EVERY_VARIABLE).as_deref(), internet::PASSING_EVERY);
        let failing_every = internet::every(env(internet::FAILING_EVERY_VARIABLE).as_deref(), internet::FAILING_EVERY);
        let dhcp_t1_t2 = render::dnsmasq::t1_t2(
            env(render::dnsmasq::T1_VARIABLE).as_deref(),
            env(render::dnsmasq::T2_VARIABLE).as_deref(),
        );
        let hal = Arc::new(
            hal.running_live(found.live)
                .with_card(found.card)
                .with_reachable_for_ms(reachable_ms)
                .with_dhcp_t1_t2(dhcp_t1_t2)
                .with_phone_stand_in(env(phones::STAND_IN_VARIABLE)),
        );
        let kept = runtime.map(|dir| dir.join("upstream.json"));
        let server = HalServer::listen(hal.clone(), listener);
        if let Err(e) = systemd::ready() {
            tracing::warn!("can't tell systemd the HAL is ready: {e}");
        }
        // Each task but the server starts again when it panics; the server answers a call the HAL
        // panics on with a failure. So a bug in one task stops neither the others nor the HAL.
        let mut timer = Some(timer);
        let mut internet_off_timer = Some(internet_off_timer);
        tokio::select! {
            r = server.run_until(stopped()) => r.map_err(|e| e.to_string()),
            () = systemd::keep_alive() => Ok(()),
            r = restarting("the clock", || {
                let timer = timer.take().map_or_else(Timerfd::new, Ok);
                async { hal.clock().run(timer?).await }
            }) => r.map_err(|e| format!("the clock's timer failed: {e}")),
            r = restarting("the internet off area's timer", || {
                let timer = internet_off_timer.take().map_or_else(Timerfd::new, Ok);
                async { hal.keep_internet_off(timer?).await }
            }) => r.map_err(|e| format!("the internet off area's timer failed: {e}")),
            () = restarting("the upstream watch", || hal.watch_upstream(kept.clone(), passing_every, failing_every)) => Ok(()),
            () = restarting("the phone in use at home", || hal.find_the_phone_at_home()) => Ok(()),
            () = restarting("the leases", || hal.follow_leases()) => Ok(()),
            () = restarting("the cables", || hal.follow_carrier()) => Ok(()),
            () = restarting("the probe", || hal.probe()) => Ok(()),
            () = restarting("presence", || hal.follow_presence(presence_grace)) => Ok(()),
            () = restarting("hearing", || hal.hear()) => Ok(()),
            () = restarting("hairpin on the radio", || hal.keep_hairpin()) => Ok(()),
            () = restarting("the radio", || hal.watch_radios()) => Ok(()),
            () = restarting("the dropped VLANs", || hal.hear_dropped_vlans()) => Ok(()),
            () = restarting("LLDP", || hal.hear_lldp()) => Ok(()),
            () = restarting("the RADIUS requests", || hal.follow_radius()) => Ok(()),
            () = restarting("the names devices announce", || hal.follow_announced()) => Ok(()),
            () = restarting("the sites", || hal.count_sites()) => Ok(()),
            () = restarting("the plugins", || hal.keep_plugins()), if plugins::run_here() => Ok(()),
            () = restarting("the drift loop", || hal.watch_drift(every)) => Ok(()),
        }
    }

    /// Lets the group of the socket the HAL made itself call it, as `SocketMode=` does for systemd's.
    fn for_the_group(endpoint: &Endpoint) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;

        match endpoint {
            Endpoint::Unix(path) => std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660)),
            Endpoint::Tcp(_) => Ok(()),
        }
    }

    /// The port table: the model's when there is one, else the general rule as the HAL first applied
    /// it since boot, kept in `kept` (in its runtime directory), so a USB NIC unplugged across a HAL
    /// restart keeps its port; at the first start, the general rule over the NICs found now.
    fn table(table: &Path, kept: Option<&Path>) -> Result<PortTable, String> {
        let found = interfaces::found(Path::new(interfaces::SYSFS))
            .map_err(|e| format!("can't list the network interfaces: {e}"))?;
        match std::fs::read_to_string(table) {
            Ok(text) => PortTable::parse(&text).map_err(|e| format!("{}: {e}", table.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let first = kept.and_then(|path| std::fs::read_to_string(path).ok());
                let general_rule = PortTable::first_found(first.as_deref(), &found);
                let text = general_rule.to_string();
                if let Some(path) = kept.filter(|_| first.as_deref() != Some(text.as_str()))
                    && let Err(e) = std::fs::write(path, text)
                {
                    tracing::warn!("{}: {e}", path.display());
                }
                Ok(general_rule)
            }
            Err(e) => Err(format!("{}: {e}", table.display())),
        }
    }

    /// Which box this is ([`box_id`]): its id, from the firmware's UUID, else the board's serial
    /// number, else the hardware address of port 1's NIC, else its machine ID (empty when none
    /// tells), and its model, as the firmware or else the board names it.
    fn this_box(ports: &[Port]) -> (String, String) {
        let sysfs = Path::new(interfaces::SYSFS);
        let read = |path: &Path| std::fs::read_to_string(path).ok();
        let port_1 = ports
            .iter()
            .find(|p| p.number == 1 && (platform::openwrt() || !matches!(p.nic, Nic::Name(_))))
            .and_then(|p| read(&sysfs.join("class/net").join(p.interface.as_deref()?).join("address")));
        let id = box_id::choose(
            read(&sysfs.join(box_id::PRODUCT_UUID)).as_deref(),
            read(&sysfs.join(box_id::SERIAL_NUMBER)).as_deref(),
            port_1.as_deref(),
            read(Path::new("/etc/machine-id")).as_deref(),
        )
        .unwrap_or_else(|| {
            tracing::warn!("neither the firmware, the board, port 1 nor a machine ID tells which box this is");
            String::new()
        });
        let model = box_id::model(
            read(&sysfs.join(box_id::SYS_VENDOR)).as_deref(),
            read(&sysfs.join(box_id::PRODUCT_NAME)).as_deref(),
            read(&sysfs.join(box_id::BOARD_MODEL)).as_deref(),
        );
        (id, model)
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
