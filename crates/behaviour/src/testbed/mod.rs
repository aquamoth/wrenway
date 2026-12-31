//! One test's box: a container of its own, its ports, and what is plugged into them.
//!
//! The container's own network namespace is the box, where the HAL runs under its units. Each port
//! is a veth, `wp1` to `wp3` (the suite's port table names them, `container/ports.conf`). Its far
//! end, `cable1` to `cable3`, waits unplugged in the namespace `unplugged` until something is
//! plugged in: then it moves into that thing's namespace. Namespaces are entered with `nsenter`,
//! never `ip netns exec` or `ip -n`, which can't remount `/sys` in a rootless container.
//!
//! Its parts: this module starts the box and leaves the evidence of a failing test; [`lan`] plugs
//! clients, switches and another router into the ports; [`openwrt`] an OpenWrt switch (#209);
//! [`upstream`] plugs in the ISP, the fake internet beyond it, and a dead modem; [`traffic`] has the
//! clients ping, look names up, connect and measure throughput; and [`debian_hal`] alone knows the
//! Debian HAL's OS: its units, how its box boots, what a test does behind its back, and what its OS
//! leaves as evidence.

use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use wrenway_hal::varlink::Endpoint;

mod debian_hal;
mod lan;
mod openwrt;
mod os;
mod phone;
mod traffic;
mod upstream;

use lan::FOREIGN_LEASES;

pub use lan::{Client, FACTORY_ROUTER, FOREIGN_ROUTER, FOREIGN_ROUTER_HARDWARE, Refusal, Switch};
pub use openwrt::{OPENWRT_BRIDGE, OPENWRT_HARDWARE, OPENWRT_UPLINK, OpenWrtSwitch};
pub use os::{BOX, Os};
pub use phone::{PHONE, PHONE_LEASES};
pub use traffic::{Direction, Flow, HeardDisconnect, IPERF, Listed, Probe, RadiusAnswer};
pub use upstream::{DEAD_MODEM, EXAMPLE_AT, Https, INTERNET, ISP_DNS, ISP_ROUTER, SPEED_SERVER};

use crate::{
    core_end::{Core, Record},
    podman::{exec, exec_blocking, podman},
    preflight::{self, RUN_LABEL},
};

/// The box's ports, by number. Port N is the veth `wpN`.
pub const PORTS: [u32; 3] = [1, 2, 3];

/// Where, inside the container, the evidence of a failing test is gathered.
const EVIDENCE: &str = "/var/tmp/wrenway-evidence";

/// The testbed's own files inside the container.
const TESTBED: &str = "/run/wrenway-testbed";

/// The script busybox's DHCP client runs with each lease.
const UDHCPC_SCRIPT: &str = "/run/wrenway-testbed/udhcpc";

/// Set to `1`, a failing test's container is kept running for a look, and its name printed.
pub const KEEP: &str = "WRENWAY_BEHAVIOUR_KEEP";

/// The directory on the host that is the HAL's socket directory (`/run/wrenway`) in `container`.
pub fn socket_dir(container: &str) -> PathBuf {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    runtime.join("wrenway-behaviour").join(container)
}

/// The directory on the host that the plugins' sockets are in (`/run/wrenway-plugins`) in `container`.
fn plugin_socket_dir(container: &str) -> PathBuf {
    socket_dir(container).with_extension("plugins")
}

/// Removes `container`'s socket directories from the host.
pub(crate) fn remove_sockets(container: &str) {
    for dir in [socket_dir(container), plugin_socket_dir(container)] {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// One test's box. Dropped at the end of the test, it removes its container; when the test failed,
/// it first leaves its evidence in `test-results/behaviour/<test>/`.
pub struct Testbed {
    os: Os,
    /// The box's container.
    container: String,
    /// The container of the testbed's tools and of everything plugged in, in the box's network
    /// namespace: the box's own, unless its OS isn't the tools'.
    lab: String,
    test: String,
    record: Arc<Record>,
    /// The port the ISP is plugged into, if it is.
    isp: Mutex<Option<u32>>,
    /// How many iperf3 servers the fake internet runs, from port [`IPERF`] up.
    iperf_servers: tokio::sync::Mutex<usize>,
    /// Its turn among the containers that may run at once, given back once it is removed.
    _turn: OwnedSemaphorePermit,
}

impl Testbed {
    /// Starts the box: its container, booted, with its ports unplugged. The HAL starts on the
    /// core's first connection, as on the appliance. Panics when the box can't be made.
    pub async fn start() -> Self {
        Self::start_with_var(false).await
    }

    /// Starts a box that runs live, as from the install stick: its `/var` an empty RAM drive (a
    /// tmpfs), as the image's generator mounts it when the disk `/usr` came from has no `/var`.
    pub async fn start_live() -> Self {
        Self::start_with_var(true).await
    }

    async fn start_with_var(in_memory: bool) -> Self {
        let prepared = preflight::prepared();
        let os = Os::of_this_run();
        // Only so many containers at once: the rest of the tests wait their turn.
        static AT_ONCE: OnceLock<Arc<Semaphore>> = OnceLock::new();
        let turns = AT_ONCE
            .get_or_init(|| {
                let semaphore = Arc::new(Semaphore::new(prepared.containers));
                // Give back the reserved permits as soon as the marker disappears, even while all
                // test threads are already waiting on the semaphore.
                if let Some(reserve) = &prepared.reserve {
                    let extra = reserve.containers.saturating_sub(prepared.containers);
                    if extra > 0 {
                        let while_there = reserve.while_there.clone();
                        let grown = semaphore.clone();
                        std::thread::spawn(move || {
                            while while_there.exists() {
                                std::thread::sleep(Duration::from_millis(250));
                            }
                            grown.add_permits(extra);
                        });
                    }
                }
                semaphore
            })
            .clone();
        let turn = turns.acquire_owned().await.expect("the semaphore is never closed");
        // If another run on this host claimed inotify instances after our preflight counted, wait
        // briefly for headroom before booting systemd so we don't hit fs.inotify.max_user_instances.
        wait_for_inotify_headroom().await;
        static STARTED: AtomicU32 = AtomicU32::new(0);
        let run = std::process::id();
        let test = std::thread::current().name().unwrap_or("unnamed").to_string();
        let var: &[&str] = if in_memory { &["--tmpfs", "/var:mode=0755"] } else { &[] };
        let bed = {
            let mut attempt = 0;
            loop {
                attempt += 1;
                let container = format!("wrenway-behaviour-{run}-{}", STARTED.fetch_add(1, Ordering::Relaxed));
                let (sockets, plugin_sockets) = (socket_dir(&container), plugin_socket_dir(&container));
                for dir in [&sockets, &plugin_sockets] {
                    std::fs::create_dir_all(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
                }

                let label = format!("{RUN_LABEL}={run}");
                let sockets_mount = format!("{}:/run/wrenway", sockets.display());
                let plugin_sockets_mount = format!("{}:{}", plugin_sockets.display(), debian_hal::PLUGIN_SOCKETS);
                let hal_mount = format!("{}:{}:ro", prepared.hal.display(), debian_hal::HAL_PROGRAM);
                let mdns_mount = format!("{}:{}:ro", prepared.mdns.display(), debian_hal::MDNS_PROGRAM);
                let plugins_mount = format!("{}:{}:ro", prepared.unpacker.display(), debian_hal::PLUGINS_PROGRAM);
                #[rustfmt::skip]
                let base_run = [
                    "run", "--detach", "--name", &container, "--label", &label, "--hostname", "router",
                    // A network namespace of its own with only `lo`: no outside network, and no clash
                    // with any other test or checkout.
                    "--network", "none",
                    // The HAL's powers, SYS_ADMIN for the testbed's namespaces, and SYS_BOOT, with which the
                    // container's systemd ends it as it ends a box (`Testbed::went_down`). Each is held in the
                    // container's user namespace only, so none of them reaches the host: SYS_BOOT there ends
                    // only the container's own processes.
                    "--cap-add", "NET_ADMIN,NET_RAW,SYS_ADMIN,SYS_BOOT",
                    // Network sysctls are per namespace; podman mounts /proc/sys read-only by default.
                    "--security-opt", "unmask=/proc/sys",
                    "--volume", &sockets_mount,
                    "--volume", &plugin_sockets_mount,
                    "--volume", &hal_mount,
                    "--volume", &mdns_mount,
                    "--volume", &plugins_mount,
                ];
                let own_image: &[&str] = match os {
                    Os::Debian => &["--systemd", "always", &prepared.image, debian_hal::INIT],
                    // Its ports are there before it boots, as a box's are.
                    Os::OpenWrt => &["--systemd", "false", &prepared.openwrt_box, "sh", "-c", os::ONCE_PORTS_ARE_THERE],
                };
                podman(&[&base_run[..], var, own_image].concat())
                    .unwrap_or_else(|e| panic!("the container didn't start: {e}"));
                let lab = match os {
                    Os::Debian => container.clone(),
                    Os::OpenWrt => start_lab(&container, &label, &sockets_mount, &prepared.image),
                };
                let booted = async {
                    // The tools' container first: it is the box's own on Debian.
                    Os::Debian.wait_booted(&lab).await?;
                    exec(&lab, &ports_unplugged(os)).await?;
                    match os {
                        Os::Debian => Ok(()),
                        Os::OpenWrt => {
                            exec(&container, "touch /run/ports").await?;
                            os.wait_booted(&container).await
                        }
                    }
                };
                let booted = booted.await;
                match booted {
                    Ok(()) => {
                        break Testbed {
                            os,
                            container,
                            lab,
                            test,
                            record: Record::new(),
                            isp: Mutex::default(),
                            iperf_servers: tokio::sync::Mutex::default(),
                            _turn: turn,
                        };
                    }
                    Err(_) if attempt < 3 && (container_exited_255(&container) || container_exited_255(&lab)) => {
                        // Systemd exits 255 when a concurrent run briefly exhausts the host's
                        // inotify instances mid-boot; clean up, wait for headroom, and retry.
                        remove(&container, &lab);
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        wait_for_inotify_headroom().await;
                    }
                    Err(e) => {
                        let log = podman(&["logs", "--tail", "40", &container]).unwrap_or_default();
                        remove(&container, &lab);
                        panic!("the container didn't boot within 30 s: {e}\n{log}");
                    }
                }
            }
        };
        // The box sends every ICMP error it makes, unthrottled: a probe the box refuses (a UDP
        // "port unreachable") is then always seen as refused, never as silence.
        let mut script = String::from("set -e\necho 0 > /proc/sys/net/ipv4/icmp_ratelimit\n");
        // One pcap of the box's every interface, ports included: evidence, never a check.
        script.push_str(&format!(
            "mkdir -p {EVIDENCE}\n\
             systemd-run --quiet --unit=wrenway-pcap tcpdump -Z root -U -n -i any -w {EVIDENCE}/box.pcap\n"
        ));
        // What a client's DHCP client does with a lease: it takes the address, and the router it names
        // as its default route, and says which address. Its IPv4 addresses alone, as DHCPv4's: a
        // link-local IPv6 address stays.
        script.push_str(&format!(
            "mkdir -p {TESTBED}\n\
             cat > {UDHCPC_SCRIPT} <<'EOF'\n\
             #!/bin/sh\n\
             case \"$1\" in\n\
               deconfig) ip -4 address flush dev \"$interface\" ;;\n\
               bound|renew) ip -4 address flush dev \"$interface\"\n\
                 ip address add \"$ip/$mask\" dev \"$interface\"\n\
                 [ -z \"$router\" ] || ip route replace default via \"${{router%% *}}\" dev \"$interface\"\n\
                 echo \"leased $ip\" ;;\n\
             esac\n\
             EOF\n\
             chmod +x {UDHCPC_SCRIPT}\n"
        ));
        bed.run(&script).await;
        bed
    }

    /// The core, playing it over the HAL's socket. Every call and observation is recorded.
    pub fn core(&self) -> Core {
        Core::new(Endpoint::Unix(socket_dir(&self.container).join("hal.sock")), self.record.clone())
    }

    /// Waits for the box to go down, up to 30 seconds, and says how: turned off, or restarting.
    /// systemd ends the container as it ends a box, with `reboot(2)`, which in a container ends its
    /// init with SIGINT for a power off and SIGHUP for a reboot; podman tells which by the exit code
    /// (128 and the signal). A container can't start again by itself, so a reboot ends there.
    pub async fn went_down(&self) -> Down {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let state = podman(&["inspect", "--format", "{{.State.Status}} {{.State.ExitCode}}", &self.container])
                .unwrap_or_else(|e| panic!("the container is gone: {e}"));
            match state.split_whitespace().collect::<Vec<_>>()[..] {
                ["exited", "130"] => return Down::PoweredOff,
                ["exited", "129"] => return Down::Rebooted,
                ["exited", code] => return Down::Otherwise(code.parse().unwrap_or(-1)),
                _ if Instant::now() > deadline => panic!("the box didn't go down within 30 s: {}", state.trim()),
                _ => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
    }

    /// Runs a shell script among the testbed's tools, in the box's network namespace; panics when it
    /// fails.
    async fn run(&self, script: &str) -> String {
        exec(&self.lab, script).await.unwrap_or_else(|e| panic!("the testbed failed: {e}"))
    }

    /// Runs a shell script on the box, with its OS's own tools and files; panics when it fails.
    async fn on_the_box(&self, script: &str) -> String {
        exec(&self.container, script).await.unwrap_or_else(|e| panic!("the testbed failed on the box: {e}"))
    }

    /// What a failing test leaves for whoever looks into it: the calls and observations, the
    /// container's journal, the listings of every namespace (never read to pass a check), the
    /// lease file and the pcap.
    fn leave_evidence(&self) -> PathBuf {
        let dir = preflight::prepared().results.join(self.test.replace("::", "/"));
        let _ = std::fs::create_dir_all(&dir);
        let jsonl = |entries: &[serde_json::Value]| entries.iter().map(|e| format!("{e}\n")).collect::<String>();
        let _ = std::fs::write(dir.join("hal-calls.jsonl"), jsonl(&self.record.calls.lock().unwrap()));
        let _ = std::fs::write(dir.join("observations.jsonl"), jsonl(&self.record.observations.lock().unwrap()));

        let listings = format!(
            "mkdir -p {EVIDENCE}\n\
             cd {EVIDENCE}\n\
             listings() {{\n\
               for what in link address rule neighbour; do $2 ip -j $what show > $1.ip-$what.json 2>&1; done\n\
               $2 ip -j route show table all > $1.ip-route.json 2>&1\n\
               $2 ip -j neighbour show proxy > $1.ip-neighbour-proxy.json 2>&1\n\
               $2 bridge -j vlan show > $1.bridge-vlan.json 2>&1\n\
             }}\n\
             listings box ''\n\
             for ns in $(ls /run/netns 2>/dev/null); do listings $ns \"nsenter --net=/run/netns/$ns\"; done\n\
             cp {FOREIGN_LEASES} . 2>/dev/null || true\n"
        );
        let of_the_box = format!("mkdir -p {EVIDENCE}\n{}", self.os.evidence());
        let mut gathered = vec![(&self.container, dir.clone(), of_the_box), (&self.lab, dir.clone(), listings)];
        if self.lab != self.container {
            let of_the_lab = format!("mkdir -p {EVIDENCE}\ncd {EVIDENCE}\njournalctl -b --no-pager > lab.txt 2>&1\n");
            gathered.push((&self.lab, dir.clone(), of_the_lab));
        }
        for (container, dir, script) in gathered {
            let from = format!("{container}:{EVIDENCE}/.");
            let copied = exec_blocking(container, &script).and_then(|_| podman(&["cp", &from, &dir.to_string_lossy()]));
            if let Err(e) = copied {
                let _ = std::fs::write(dir.join("evidence-failed.txt"), e);
            }
        }
        dir
    }
}

impl Drop for Testbed {
    fn drop(&mut self) {
        let failed = std::thread::panicking();
        if failed {
            let dir = self.leave_evidence();
            eprintln!("behaviour: the evidence of {} is in {}", self.test, dir.display());
        }
        if failed && std::env::var_os(KEEP).is_some_and(|v| v == "1") {
            eprintln!(
                "behaviour: kept the container {0} ({KEEP}=1): look in with `podman exec -it {0} bash`, \
                 and namespaces with `nsenter --net=/run/netns/NAME`. The suite's next run removes it, \
                 or `podman rm -f {0}`.",
                self.container
            );
            return;
        }
        remove(&self.container, &self.lab);
    }
}

/// Shell lines that make the box's ports, their cables leading nowhere.
fn ports_unplugged(os: Os) -> String {
    format!("set -e\nip netns add unplugged\n{}", os.ports_made("unplugged"))
}

/// Removes a box's containers and its socket directories: what is in the box's network namespace first.
fn remove(container: &str, lab: &str) {
    if lab != container {
        let _ = podman(&["rm", "--force", "--time", "0", lab]);
    }
    let _ = podman(&["rm", "--force", "--time", "0", container]);
    remove_sockets(container);
}

/// Starts the container of the testbed's tools beside an OpenWrt `container`, in its network
/// namespace: the Debian box's image with nothing of the box's running, and the box's socket
/// directory. Its name.
fn start_lab(container: &str, label: &str, sockets_mount: &str, image: &str) -> String {
    let lab = format!("{container}-lab");
    let network = format!("container:{container}");
    #[rustfmt::skip]
    let args = [
        "run", "--detach", "--name", &lab, "--label", label,
        "--network", &network,
        "--cap-add", "NET_ADMIN,NET_RAW,SYS_ADMIN",
        "--security-opt", "unmask=/proc/sys",
        "--systemd", "always",
        "--volume", sockets_mount,
        image, debian_hal::INIT,
        // systemd in a container reads its own arguments as the kernel's: the box's links, clock and
        // HAL are the other container's.
        "systemd.mask=systemd-networkd.service", "systemd.mask=systemd-networkd.socket",
        "systemd.mask=systemd-sysctl.service", "systemd.mask=wrenway-hal.socket",
        "systemd.mask=nftables.service", "systemd.mask=systemd-resolved.service",
    ];
    podman(&args).unwrap_or_else(|e| panic!("the testbed's container didn't start: {e}"));
    lab
}

/// Waits (bounded) until the host user has enough free inotify instances to start another
/// container, so a second suite started concurrently doesn't push systemd over the limit.
async fn wait_for_inotify_headroom() {
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        let (max, in_use) = preflight::inotify_budget();
        if max.saturating_sub(in_use) >= preflight::INOTIFY_PER_CONTAINER {
            return;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Whether `container` already exited with status 255 (systemd's exit code on early boot failure
/// such as inotify exhaustion).
fn container_exited_255(container: &str) -> bool {
    podman(&["inspect", "--format", "{{.State.Status}} {{.State.ExitCode}}", container])
        .is_ok_and(|s| s.trim() == "exited 255")
}

/// How the box went down ([`Testbed::went_down`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Down {
    PoweredOff,
    Rebooted,
    /// Some other way, with the container's exit code: a crash, or a box that only stopped.
    Otherwise(i32),
}
