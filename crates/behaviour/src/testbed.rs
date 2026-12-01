//! One test's box: a container of its own, its ports, and what is plugged into them.
//!
//! The container's own network namespace is the box, where the HAL runs under its units. Each port
//! is a veth, `wp1` to `wp3` (the suite's port table names them, `container/ports.conf`). Its far
//! end, `cable1` to `cable3`, waits unplugged in the namespace `unplugged` until something is
//! plugged in: then it moves into that thing's namespace. Namespaces are entered with `nsenter`,
//! never `ip netns exec` or `ip -n`, which can't remount `/sys` in a rootless container.

use std::{
    net::Ipv4Addr,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{OwnedSemaphorePermit, Semaphore},
};
use wrenway_hal::varlink::Endpoint;

mod debian_hal;

use crate::{
    certificates::{CHECK_HOST, certificates},
    core_end::{Core, Record},
    dns,
    podman::{exec, exec_blocking, podman},
    preflight::{self, RUN_LABEL},
};

/// The box's ports, by number. Port N is the veth `wpN`.
pub const PORTS: [u32; 3] = [1, 2, 3];

/// The fake internet behind the ISP: one address, which answers on port 7.
pub const INTERNET: &str = "203.0.113.10";

/// The fake internet's first iperf3 server's port ([`Testbed::throughput`]).
pub const IPERF: u16 = 5201;

/// What the throughput script prints between two clients' results.
const RESULTS_APART: &str = "--- next client ---";

/// The ISP's router and DHCP and DNS server, on the ISP's side of the WAN port.
pub const ISP_ROUTER: &str = "198.51.100.1";

/// The ISP's DNS servers. Its DHCP server names the first, until a test has it name another
/// ([`Testbed::isp_names_dns`]). Each answers every name under `example.com` with an address of
/// its own ([`EXAMPLE_AT`]), for ten minutes, so a test tells which one a lookup reached, and
/// whether the answer came from a cache.
pub const ISP_DNS: [&str; 2] = ["198.51.100.53", "198.51.100.54"];

/// What each of [`ISP_DNS`] answers for every name under `example.com`.
pub const EXAMPLE_AT: [&str; 2] = ["203.0.113.53", "203.0.113.54"];

/// A modem whose internet is down: its router and DHCP and DNS server.
pub const DEAD_MODEM: &str = "192.0.2.1";

/// Where, inside the container, the fake internet keeps its certificates.
const INTERNET_FILES: &str = "/var/tmp/wrenway-internet";

/// The certificate the fake internet serves HTTPS with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Https {
    /// Signed by the run's test CA, which the box's trust store holds.
    Trusted,
    /// Self-signed, so no trust store knows it: what a captive upstream serves.
    Unknown,
}

/// Another router, such as an old one left on the LAN side: its own address, which it names the
/// router in the offers its DHCP server makes, from `192.0.2.100` up.
pub const FOREIGN_ROUTER: &str = "192.0.2.1";

/// The foreign router's hardware address.
const FOREIGN_ROUTER_HARDWARE: &str = "02:00:00:00:01:01";

/// The leases the foreign router's DHCP server has handed out, inside the container.
const FOREIGN_LEASES: &str = "/run/wrenway-testbed/old-router.leases";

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

/// One test's box. Dropped at the end of the test, it removes its container; when the test failed,
/// it first leaves its evidence in `test-results/behaviour/<test>/`.
pub struct Testbed {
    container: String,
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
        // Only so many containers at once: the rest of the tests wait their turn.
        static AT_ONCE: OnceLock<Arc<Semaphore>> = OnceLock::new();
        let turn = AT_ONCE.get_or_init(|| Arc::new(Semaphore::new(prepared.containers))).clone();
        let turn = turn.acquire_owned().await.expect("the semaphore is never closed");
        static STARTED: AtomicU32 = AtomicU32::new(0);
        let run = std::process::id();
        let container = format!("wrenway-behaviour-{run}-{}", STARTED.fetch_add(1, Ordering::Relaxed));
        let sockets = socket_dir(&container);
        std::fs::create_dir_all(&sockets).unwrap_or_else(|e| panic!("{}: {e}", sockets.display()));

        let label = format!("{RUN_LABEL}={run}");
        let sockets_mount = format!("{}:/run/wrenway", sockets.display());
        let hal_mount = format!("{}:/usr/libexec/wrenway/wrenway-debian-hal:ro", prepared.hal.display());
        #[rustfmt::skip]
        let run = [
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
            "--systemd", "always",
            "--volume", &sockets_mount,
            "--volume", &hal_mount,
        ];
        // An empty /var in memory, for a box that runs live.
        let var: &[&str] = if in_memory { &["--tmpfs", "/var:mode=0755"] } else { &[] };
        let run = [&run[..], var, &[&prepared.image, "/sbin/init"]].concat();
        podman(&run).unwrap_or_else(|e| panic!("the container didn't start: {e}"));

        let test = std::thread::current().name().unwrap_or("unnamed").to_string();
        let bed = Testbed {
            container,
            test,
            record: Record::new(),
            isp: Mutex::default(),
            iperf_servers: tokio::sync::Mutex::default(),
            _turn: turn,
        };
        bed.booted().await;
        // The box sends every ICMP error it makes, unthrottled: a probe the box refuses (a UDP
        // "port unreachable") is then always seen as refused, never as silence.
        let mut script = String::from("set -e\necho 0 > /proc/sys/net/ipv4/icmp_ratelimit\nip netns add unplugged\n");
        for n in PORTS {
            script.push_str(&format!("ip link add wp{n} type veth peer name cable{n} netns unplugged\n"));
        }
        // One pcap of the box's every interface, ports included: evidence, never a check.
        script.push_str(&format!(
            "mkdir -p {EVIDENCE}\n\
             systemd-run --quiet --unit=wrenway-pcap tcpdump -Z root -U -n -i any -w {EVIDENCE}/box.pcap\n"
        ));
        // What a client's DHCP client does with a lease: it takes the address, and the router it names
        // as its default route, and says which address.
        script.push_str(&format!(
            "mkdir -p {TESTBED}\n\
             cat > {UDHCPC_SCRIPT} <<'EOF'\n\
             #!/bin/sh\n\
             case \"$1\" in\n\
               deconfig) ip address flush dev \"$interface\" ;;\n\
               bound|renew) ip address flush dev \"$interface\"\n\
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

    /// Restarts the HAL under systemd, as an update of it or `systemctl restart` would: it stops,
    /// and starts again. The core connects again by itself on its next call.
    pub async fn restart_hal(&self) {
        self.run("systemctl restart wrenway-hal.service").await;
    }

    /// Kills the HAL, as a crash would. systemd starts it again.
    pub async fn crash_hal(&self) {
        self.run("systemctl kill --signal=KILL wrenway-hal.service").await;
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

    /// Plugs a client into `port`: a device of its own (a network namespace named `name`) with
    /// `hardware_address`, at the fixed `address` (with its prefix, `192.0.2.10/24`), on `eth0`,
    /// routing through `router`, the box's address on the LAN.
    pub async fn plug_client(
        &self,
        port: u32,
        name: &str,
        hardware_address: &str,
        address: &str,
        router: &str,
    ) -> Client {
        let client = self.plug_device(port, name, hardware_address).await;
        self.run(&format!(
            "nsenter --net=/run/netns/{name} sh -ec '\
               ip address add {address} dev eth0\n\
               ip route add default via {router}'\n"
        ))
        .await;
        client
    }

    /// Plugs a client into `port` that gets its address by DHCP, as most devices do: a device of
    /// its own (a network namespace named `name`) with `hardware_address` on `eth0`, and no address
    /// until it asks for one ([`Testbed::ask_for_address`]).
    pub async fn plug_dhcp_client(&self, port: u32, name: &str, hardware_address: &str) -> Client {
        self.plug_device(port, name, hardware_address).await
    }

    /// Plugs a client into `port` that asks for an address by DHCP each time its link comes up, as
    /// a laptop does, and again every few seconds until it has one: a device of its own (a network
    /// namespace named `name`) with `hardware_address`, which keeps its address while its link is
    /// down. [`Testbed::address`] is its address now, and [`Testbed::link_drops`] how often its link
    /// went down.
    pub async fn plug_dhcp_client_that_follows_its_link(
        &self,
        port: u32,
        name: &str,
        hardware_address: &str,
    ) -> Client {
        let client = self.plug_device(port, name, hardware_address).await;
        self.run(&format!(
            "set -e\n\
             cat > {TESTBED}/follow-{name} <<'EOF'\n\
             up=no leased=no\n\
             while :; do\n\
               if ip -o link show eth0 | grep -q LOWER_UP; then\n\
                 up=yes\n\
                 if [ $leased = no ]; then\n\
                   busybox udhcpc -i eth0 -f -q -n -t 3 -T 1 -x hostname:{name} -s {UDHCPC_SCRIPT} \
                     > /dev/null 2>&1 && leased=yes\n\
                 fi\n\
               else\n\
                 [ $up = no ] || echo down >> {TESTBED}/{name}.drops\n\
                 up=no leased=no\n\
               fi\n\
               sleep 0.2\n\
             done\n\
             EOF\n\
             systemd-run --quiet --unit=wrenway-testbed-{name} \
               nsenter --net=/run/netns/{name} sh {TESTBED}/follow-{name}\n"
        ))
        .await;
        client
    }

    /// The IPv4 address `client` holds now, without its prefix, if it holds one.
    pub async fn address(&self, client: &Client) -> Option<String> {
        let out = self.run(&format!("nsenter --net=/run/netns/{} ip -4 -o address show dev eth0\n", client.name)).await;
        let address = out.split_whitespace().skip_while(|word| *word != "inet").nth(1)?;
        address.split('/').next().map(String::from)
    }

    /// How often the link of `client` went down, since it was plugged in by
    /// [`Testbed::plug_dhcp_client_that_follows_its_link`].
    pub async fn link_drops(&self, client: &Client) -> usize {
        self.run(&format!("cat {TESTBED}/{}.drops 2> /dev/null || true\n", client.name)).await.lines().count()
    }

    /// `client` asks for an address by DHCP (busybox's `udhcpc`), giving its name as its host name,
    /// and takes the one it gets, with the router it names: that address, or `None` when no DHCP server answered within nine
    /// seconds. (Before it offers an address for the first time, dnsmasq pings it and waits three
    /// seconds for an answer.) It doesn't release the lease.
    pub async fn ask_for_address(&self, client: &Client) -> Option<String> {
        let name = &client.name;
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{name} busybox udhcpc -i eth0 -f -q -n -t 3 -T 3 \
                   -x hostname:{name} -s {UDHCPC_SCRIPT} || true\n"
            ))
            .await;
        out.lines().find_map(|line| line.strip_prefix("leased ")).map(String::from)
    }

    /// `client` pings `to` once (busybox's `ping`), and says whether an answer came within two
    /// seconds.
    pub async fn ping(&self, client: &Client, to: &str) -> bool {
        let name = &client.name;
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{name} busybox ping -c 1 -W 2 {to} > /dev/null 2>&1 \
                   && echo answered || true\n"
            ))
            .await;
        out.trim() == "answered"
    }

    /// `client` leaves the network, as a phone that walks out of an access point's range: its
    /// cable stays in, but nothing answers at its address any more.
    pub async fn leave(&self, client: &Client) {
        self.run(&format!("nsenter --net=/run/netns/{} ip address flush dev eth0\n", client.name)).await;
    }

    /// A device of its own, a network namespace named `name`, plugged into `port`, with
    /// `hardware_address` on `eth0`, up, and no address yet.
    async fn plug_device(&self, port: u32, name: &str, hardware_address: &str) -> Client {
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/unplugged ip link set cable{port} netns {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set cable{port} name eth0\n\
               ip link set eth0 address {hardware_address}\n\
               ip link set eth0 up\n\
               ip link set lo up'\n\
             {}",
            until_forwarding(None, &format!("wp{port}"))
        ))
        .await;
        Client { name: name.into() }
    }

    /// Plugs an unmanaged switch into `port`: a namespace of its own (`switchN`) holding a plain
    /// bridge, which clients are plugged into ([`Testbed::plug_client_into`]). Clients behind the
    /// same switch reach each other without the box, as they would at home. Like an unmanaged
    /// switch, it has no IP of its own and says nothing itself: IPv6 is off in its namespace, none
    /// of its interfaces joins a multicast group, and its bridge doesn't snoop multicast, since a
    /// snooping Linux bridge joins the snoopers' group (224.0.0.106) and sends an IGMP report from
    /// its own hardware address whenever it comes up, `multicast off` or not.
    pub async fn plug_switch(&self, port: u32) -> Switch {
        let name = format!("switch{port}");
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               echo 1 > /proc/sys/net/ipv6/conf/all/disable_ipv6\n\
               echo 1 > /proc/sys/net/ipv6/conf/default/disable_ipv6'\n\
             nsenter --net=/run/netns/unplugged ip link set cable{port} netns {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link add br0 type bridge mcast_snooping 0\n\
               ip link set br0 multicast off\n\
               ip link set cable{port} multicast off master br0\n\
               ip link set cable{port} up\n\
               ip link set br0 up'\n\
             {}{}",
            until_forwarding(None, &format!("wp{port}")),
            until_forwarding(Some(&name), &format!("cable{port}"))
        ))
        .await;
        Switch { name, port }
    }

    /// `switch` is switched off and on again, as a power cut does to it: its bridge goes down and
    /// comes up again, its cable to the box still in. Whatever a switch says when it comes up, the
    /// box then hears for sure.
    pub async fn restart_switch(&self, switch: &Switch) {
        let Switch { name, port } = switch;
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set br0 down\n\
               ip link set br0 up'\n\
             {}",
            until_forwarding(Some(name), &format!("cable{port}"))
        ))
        .await;
    }

    /// `switch` starts to speak spanning tree, as a managed switch does: every two seconds it sends a
    /// BPDU out of each of its ports, from that port's own hardware address, to the bridges' group
    /// address, which no bridge passes on. Nothing behind it needs to talk for the box to hear it.
    pub async fn speak_spanning_tree(&self, switch: &Switch) {
        self.run(&format!("nsenter --net=/run/netns/{} ip link set br0 type bridge stp_state 1\n", switch.name)).await;
    }

    /// Plugs a client into `switch`, as [`Testbed::plug_client`] plugs one into a port. `name` has
    /// at most 12 characters.
    pub async fn plug_client_into(
        &self,
        switch: &Switch,
        name: &str,
        hardware_address: &str,
        address: &str,
        router: &str,
    ) -> Client {
        let switch = &switch.name;
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/{switch} sh -ec '\
               ip link add sw-{name} type veth peer name eth0 netns {name}\n\
               ip link set sw-{name} multicast off master br0\n\
               ip link set sw-{name} up'\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set eth0 address {hardware_address}\n\
               ip address add {address} dev eth0\n\
               ip link set eth0 up\n\
               ip link set lo up\n\
               ip route add default via {router}'\n\
             {}",
            until_forwarding(Some(switch), &format!("sw-{name}"))
        ))
        .await;
        Client { name: name.into() }
    }

    /// Plugs a client into `switch` that gets its address by DHCP, as [`Testbed::plug_dhcp_client`]
    /// plugs one into a port: no address until it asks for one ([`Testbed::ask_for_address`]).
    /// `name` has at most 12 characters.
    pub async fn plug_dhcp_client_into(&self, switch: &Switch, name: &str, hardware_address: &str) -> Client {
        let switch = &switch.name;
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/{switch} sh -ec '\
               ip link add sw-{name} type veth peer name eth0 netns {name}\n\
               ip link set sw-{name} multicast off master br0\n\
               ip link set sw-{name} up'\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set eth0 address {hardware_address}\n\
               ip link set eth0 up\n\
               ip link set lo up'\n\
             {}",
            until_forwarding(Some(switch), &format!("sw-{name}"))
        ))
        .await;
        Client { name: name.into() }
    }

    /// Starts recording every DHCP answer (a datagram from port 67: an offer, an ACK or a NAK) that
    /// the box sends out of `port`, at the far end of its cable, in the switch plugged into it
    /// ([`Self::plug_switch`]). [`Self::dhcp_answers_from`] says what it recorded.
    pub async fn record_dhcp_answers_from(&self, port: u32) {
        self.run(&format!(
            "set -e\n\
             mkdir -p {TESTBED}\n\
             systemd-run --quiet --unit=wrenway-answers-{port} nsenter --net=/run/netns/switch{port} \
               tcpdump -Z root -U -n -Q in -i cable{port} -w {TESTBED}/answers-{port}.pcap 'udp src port 67'\n\
             for i in $(seq 50); do \
               journalctl -q -o cat -u wrenway-answers-{port} | grep -q 'listening on' && exit 0; sleep 0.1; \
             done\n\
             echo the recording never started; exit 1\n"
        ))
        .await;
    }

    /// The DHCP answers the box sent out of `port` since [`Self::record_dhcp_answers_from`] started,
    /// one line each, as `tcpdump` prints them: none, when it sent none.
    pub async fn dhcp_answers_from(&self, port: u32) -> String {
        self.run(&format!(
            "systemctl stop wrenway-answers-{port}\n\
             tcpdump -n -r {TESTBED}/answers-{port}.pcap 2>/dev/null\n"
        ))
        .await
    }

    /// Routes `prefix` (`192.168.37.0/24`) from the ISP through `via`, the WAN lease's address, as
    /// someone upstream trying to reach the LAN would.
    pub async fn route_from_isp(&self, prefix: &str, via: &str) {
        self.run(&format!("nsenter --net=/run/netns/isp ip route add {prefix} via {via}")).await;
    }

    /// Plugs the ISP into `port`: a namespace, `isp`, whose DHCP server ([`ISP_ROUTER`]) hands out
    /// two-minute leases from `198.51.100.100` up, naming itself the router and the first of
    /// [`ISP_DNS`] the DNS server, and behind which lie those DNS servers and the fake internet:
    /// [`INTERNET`], whose port 7 answers each line with the line and where it came from (`hello
    /// from 198.51.100.150`), so a test sees the address NAT gave it, and whose port 443 serves
    /// HTTPS for [`CHECK_HOST`] with a certificate from the run's test CA ([`Https::Trusted`]).
    /// Both DNS servers answer [`CHECK_HOST`] with [`INTERNET`]. The box's trust store holds the
    /// test CA from now on.
    ///
    /// Like a real one, the ISP answers ARP only for its addresses on the cable (its router's and its
    /// DNS servers'), never for [`INTERNET`]: a box that took the internet for on-link wouldn't
    /// reach it.
    ///
    /// The DHCP server listens on whichever `eth0` the namespace has, so it serves a cable moved to
    /// another port too.
    pub async fn plug_isp(&self, port: u32) {
        self.isp_behind_its_cable().await;
        self.isp_into(port).await;
        self.run(&isp_dhcp(ISP_DNS[0])).await;
    }

    /// Plugs the ISP into `switch` instead of a port, as [`Self::plug_isp`] plugs it into one: a
    /// network of someone else's, with a DHCP server and devices of its own
    /// ([`Self::plug_dhcp_client_into`]), which the box is plugged into. It can't be moved.
    pub async fn plug_isp_into(&self, switch: &Switch) {
        let [first, second] = ISP_DNS;
        let switch = &switch.name;
        self.isp_behind_its_cable().await;
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/{switch} sh -ec '\
               ip link add sw-isp type veth peer name eth0 netns isp\n\
               ip link set sw-isp master br0\n\
               ip link set sw-isp up'\n\
             nsenter --net=/run/netns/isp sh -ec '\
               ip address add {ISP_ROUTER}/24 dev eth0\n\
               ip address add {first}/32 dev eth0\n\
               ip address add {second}/32 dev eth0\n\
               ip link set eth0 up'\n\
             {}{}",
            until_forwarding(Some(switch), "sw-isp"),
            isp_dhcp(first)
        ))
        .await;
    }

    /// The ISP's namespace and all behind it, with its cable plugged in nowhere yet: its DNS servers,
    /// the fake internet, and the test CA in the box's trust store.
    async fn isp_behind_its_cable(&self) {
        let certificates = certificates();
        let [first, second] = ISP_DNS;
        let dns = |n: usize| {
            format!(
                "systemd-run --quiet --unit=wrenway-isp-dns{n} nsenter --net=/run/netns/isp \
                   dnsmasq --keep-in-foreground --user=root --pid-file= --listen-address={} \
                     --bind-interfaces --no-resolv --no-hosts --local-ttl=600 --address=/example.com/{} \
                     --address=/{CHECK_HOST}/{INTERNET} --log-queries\n",
                ISP_DNS[n], EXAMPLE_AT[n]
            )
        };
        self.run(&format!(
            "set -e\n\
             mkdir -p {INTERNET_FILES}\n\
             cat > /usr/local/share/ca-certificates/wrenway-behaviour-test-ca.crt <<'END'\n{}END\n\
             update-ca-certificates > /dev/null\n\
             cat > {INTERNET_FILES}/trusted.pem <<'END'\n{}END\n\
             cat > {INTERNET_FILES}/unknown.pem <<'END'\n{}END\n\
             ip netns add isp\n\
             nsenter --net=/run/netns/isp sh -ec '\
               ip link set lo up\n\
               ip address add {INTERNET}/32 dev lo\n\
               ip address add {first}/32 dev lo\n\
               ip address add {second}/32 dev lo\n\
               echo 1 > /proc/sys/net/ipv4/conf/all/arp_ignore'\n\
             systemd-run --quiet --unit=wrenway-internet nsenter --net=/run/netns/isp \
               socat TCP-LISTEN:7,bind={INTERNET},reuseaddr,fork \
               'SYSTEM:while read line; do echo \"$line from $SOCAT_PEERADDR\"; done'\n\
             {}{}",
            certificates.ca,
            certificates.trusted,
            certificates.unknown,
            dns(0),
            dns(1)
        ))
        .await;
        self.serve_https(Https::Trusted).await;
    }

    /// Has the ISP's DHCP server name `dns` as the DNS server from now on, as an ISP changing its
    /// servers does. A lease the box holds keeps the old one until the box asks again.
    pub async fn isp_names_dns(&self, dns: &str) {
        self.run(&format!("systemctl stop wrenway-isp-dhcp\n{}", isp_dhcp(dns))).await;
    }

    /// The fake internet serves HTTPS for [`CHECK_HOST`] on [`INTERNET`]'s port 443 with
    /// `certificate` from now on, in place of what it served before.
    pub async fn serve_https(&self, certificate: Https) {
        let file = match certificate {
            Https::Trusted => "trusted.pem",
            Https::Unknown => "unknown.pem",
        };
        self.run(&format!(
            "systemctl stop wrenway-https 2>/dev/null || true\n\
             systemd-run --quiet --collect --unit=wrenway-https nsenter --net=/run/netns/isp \
               socat OPENSSL-LISTEN:443,bind={INTERNET},reuseaddr,fork,cert={INTERNET_FILES}/{file},verify=0 \
               EXEC:cat\n\
             for i in $(seq 50); do \
               nsenter --net=/run/netns/isp ss -Hltn 'sport = :443' | grep -q . && exit 0; sleep 0.1; \
             done\n\
             echo the fake internet never served HTTPS; exit 1\n"
        ))
        .await;
    }

    /// The fake internet stops serving HTTPS, as an internet that is down beyond a modem that still
    /// hands out leases and answers DNS.
    pub async fn stop_https(&self) {
        self.run("systemctl stop wrenway-https").await;
    }

    /// Plugs a modem whose internet is down into `port`: a namespace, `modem`, whose DHCP server
    /// ([`DEAD_MODEM`]) hands out leases from `192.0.2.100` up, naming itself the router and the DNS
    /// server. Its DNS answers [`CHECK_HOST`] with [`INTERNET`], which nothing behind it reaches.
    pub async fn plug_dead_modem(&self, port: u32) {
        self.run(&format!(
            "set -e\n\
             ip netns add modem\n\
             nsenter --net=/run/netns/unplugged ip link set cable{port} netns modem\n\
             nsenter --net=/run/netns/modem sh -ec '\
               ip link set lo up\n\
               ip link set cable{port} name eth0\n\
               ip address add {DEAD_MODEM}/24 dev eth0\n\
               ip link set eth0 up'\n\
             systemd-run --quiet --unit=wrenway-modem-dhcp nsenter --net=/run/netns/modem \
               dnsmasq --keep-in-foreground --user=root --interface=eth0 \
                 --no-resolv --no-hosts --address=/{CHECK_HOST}/{INTERNET} \
                 --dhcp-range=192.0.2.100,192.0.2.199,2m --dhcp-option=option:router,{DEAD_MODEM} \
                 --dhcp-option=option:dns-server,{DEAD_MODEM} --leasefile-ro --pid-file= --log-dhcp\n"
        ))
        .await;
    }

    /// Moves the ISP's cable to `port`, as an owner plugging the modem into another port does.
    pub async fn move_isp(&self, port: u32) {
        self.unplug_isp().await;
        self.isp_into(port).await;
    }

    /// Pulls the ISP's cable out of its port, as a modem that restarts does for a moment.
    pub async fn unplug_isp(&self) {
        let from = self.isp.lock().unwrap().take().expect("the ISP is plugged in");
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/isp ip link set eth0 netns unplugged\n\
             nsenter --net=/run/netns/unplugged ip link set eth0 name cable{from}\n"
        ))
        .await;
    }

    /// Plugs the ISP's cable, unplugged, back into `port`.
    pub async fn replug_isp(&self, port: u32) {
        self.isp_into(port).await;
    }

    /// Pulls `port`'s NIC out of the box, as a USB NIC unplugged: its interface, `wpN`, is gone, and
    /// the far end of its cable with it. Whatever the cable led to keeps its place.
    pub async fn unplug_nic(&self, port: u32) {
        self.run(&format!("ip link del wp{port}\n")).await;
    }

    /// Plugs `port`'s NIC back in, after [`Self::unplug_nic`], its cable leading to `switch` again:
    /// the kernel makes a new interface with the same name, `wpN`, with nothing of the old one's.
    pub async fn plug_nic_back(&self, port: u32, switch: &Switch) {
        let switch = &switch.name;
        self.run(&format!(
            "set -e\n\
             ip link add wp{port} type veth peer name cable{port} netns {switch}\n\
             nsenter --net=/run/netns/{switch} sh -ec '\
               ip link set cable{port} master br0\n\
               ip link set cable{port} up'\n\
             {}",
            until_forwarding(Some(switch), &format!("cable{port}"))
        ))
        .await;
    }

    /// Plugs `port`'s NIC back in, after [`Self::unplug_nic`], its cable leading to the ISP again,
    /// whose DHCP server starts again on the new cable.
    pub async fn plug_nic_back_to_isp(&self, port: u32) {
        self.run(&format!(
            "set -e\n\
             ip link add wp{port} type veth peer name cable{port} netns unplugged\n\
             systemctl stop wrenway-isp-dhcp\n"
        ))
        .await;
        self.isp_into(port).await;
        self.run(&isp_dhcp(ISP_DNS[0])).await;
    }

    /// Plugs another router into `port`, as an owner who leaves an old router on the LAN side does:
    /// a namespace, `old-router`, at [`FOREIGN_ROUTER`], whose DHCP server hands out addresses from
    /// `192.0.2.100` up, naming itself the router, and keeps the leases it handed out
    /// ([`Self::foreign_router_leases`]).
    pub async fn plug_foreign_router(&self, port: u32) -> Client {
        let router = self.plug_device(port, "old-router", FOREIGN_ROUTER_HARDWARE).await;
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/old-router ip address add {FOREIGN_ROUTER}/24 dev eth0\n\
             touch {FOREIGN_LEASES}\n\
             systemd-run --quiet --unit=wrenway-old-router-dhcp nsenter --net=/run/netns/old-router \
               dnsmasq --keep-in-foreground --user=root --port=0 --interface=eth0 \
                 --dhcp-range=192.0.2.100,192.0.2.199,10m --dhcp-option=option:router,{FOREIGN_ROUTER} \
                 --dhcp-leasefile={FOREIGN_LEASES} --pid-file= --log-dhcp\n"
        ))
        .await;
        router
    }

    /// The leases the foreign router's DHCP server has handed out, one line each, as its lease file
    /// has them: an offer it made is no lease until the device asks for it.
    pub async fn foreign_router_leases(&self) -> String {
        self.run(&format!("cat {FOREIGN_LEASES}")).await
    }

    /// Whether anything on `from`'s link answers ARP for `to` (an IPv4 address) within a second:
    /// whether a device there holds that address, whatever its firewall lets through.
    pub async fn answers_arp(&self, from: &Client, to: &str) -> bool {
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{} busybox arping -q -c 1 -w 1 -I eth0 {to} && echo yes || echo no\n",
                from.name
            ))
            .await;
        out.trim() == "yes"
    }

    /// The ISP, as a device on the WAN side of the box that asks it things ([`Self::look_up`]).
    pub fn isp(&self) -> Client {
        Client { name: "isp".into() }
    }

    /// Asks `server` (an address, on port 53) from `from` for `name`'s IPv4 addresses, over UDP,
    /// and waits a second for the answer: the addresses, or why there are none.
    pub async fn look_up(&self, from: &Client, server: &str, name: &str) -> Result<Vec<Ipv4Addr>, String> {
        Ok(self.look_up_with_ttl(from, server, name).await?.into_iter().map(|(address, _)| address).collect())
    }

    /// As [`Self::look_up`], with each address's TTL in seconds.
    pub async fn look_up_with_ttl(
        &self,
        from: &Client,
        server: &str,
        name: &str,
    ) -> Result<Vec<(Ipv4Addr, u32)>, String> {
        self.ask(from, &format!("{server}:53"), name).await
    }

    /// Asks the LAN `from` is on over mDNS (`224.0.0.251`, port 5353) for `name`'s IPv4 addresses,
    /// and waits a second for an answer: the addresses, or why there are none.
    pub async fn look_up_mdns(&self, from: &Client, name: &str) -> Result<Vec<Ipv4Addr>, String> {
        Ok(self.ask(from, "224.0.0.251:5353", name).await?.into_iter().map(|(address, _)| address).collect())
    }

    /// Sends a query for `name` from `from`'s `eth0` to `to`, and reads the first answer, from
    /// whichever address it comes.
    async fn ask(&self, from: &Client, to: &str, name: &str) -> Result<Vec<(Ipv4Addr, u32)>, String> {
        static QUERIES: AtomicU32 = AtomicU32::new(1);
        let id = (QUERIES.fetch_add(1, Ordering::Relaxed) & 0xffff) as u16;
        let mut child = tokio::process::Command::new("podman")
            .args(["exec", "--interactive", &self.container])
            .args(["nsenter", &format!("--net=/run/netns/{}", from.name)])
            .args(["socat", "-t", "1", "-", &format!("UDP4-DATAGRAM:{to},so-bindtodevice=eth0")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("podman");
        let mut input = child.stdin.take().expect("piped");
        input.write_all(&dns::query(id, name)).await.map_err(|e| format!("can't send: {e}"))?;
        drop(input);
        let out = child.wait_with_output().await.map_err(|e| format!("can't ask: {e}"))?;
        if out.stdout.is_empty() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!("no answer from {to} within 1 s {}", why.trim()).trim_end().into());
        }
        dns::records(id, &out.stdout)
    }

    /// The ISP's end of `port`'s cable, into the ISP's namespace.
    async fn isp_into(&self, port: u32) {
        let [first, second] = ISP_DNS;
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/unplugged ip link set cable{port} netns isp\n\
             nsenter --net=/run/netns/isp sh -ec '\
               ip link set cable{port} name eth0\n\
               ip address add {ISP_ROUTER}/24 dev eth0\n\
               ip address add {first}/32 dev eth0\n\
               ip address add {second}/32 dev eth0\n\
               ip link set eth0 up'\n"
        ))
        .await;
        *self.isp.lock().unwrap() = Some(port);
    }

    /// The core's stand-in on the box: ports 80 and 443 on every address, as systemd binds them for
    /// the core, each answering each line with the same line.
    pub async fn serve_as_core(&self) {
        self.run(
            "set -e\n\
             for port in 80 443; do\n\
               systemd-run --quiet --unit=wrenway-core-stand-in-$port \
                 socat TCP-LISTEN:$port,reuseaddr,fork EXEC:cat\n\
             done\n\
             for i in $(seq 50); do\n\
               [ $(ss -Hltn '( sport = :80 or sport = :443 )' | wc -l) = 2 ] && exit 0; sleep 0.1\n\
             done\n\
             echo the stand-in for the core never listened; exit 1\n",
        )
        .await;
    }

    /// Whether each probe is answered within a second, all of them at once: whether its client
    /// reaches what it probes. A refusal is an answer (a TCP reset, or an ICMP "port unreachable"),
    /// since only something that let the probe through can refuse it; silence is not.
    pub async fn answered(&self, probes: &[(&Client, Probe)]) -> Vec<bool> {
        let mut script = String::from(
            "d=$(mktemp -d)\n\
             tcp() { nsenter --net=/run/netns/$1 timeout 3 socat -u /dev/null TCP:$2,connect-timeout=1 > $3.out 2>&1 \
               && echo yes > $3 || { grep -q refused $3.out && echo yes > $3 || echo no > $3; }; }\n\
             udp() { printf \"$3\" | nsenter --net=/run/netns/$1 timeout 3 socat -t 1 - UDP:$2 > $4.out 2> $4.err; \
               if [ -s $4.out ] || grep -q refused $4.err; then echo yes > $4; else echo no > $4; fi; }\n",
        );
        for (i, (client, probe)) in probes.iter().enumerate() {
            let client = &client.name;
            script.push_str(&match probe {
                Probe::Tcp(to) => format!("tcp {client} {to} $d/{i} &\n"),
                Probe::Dns(server) => format!("udp {client} {server}:53 '{DNS_QUERY}' $d/{i} &\n"),
                Probe::Udp(to) => format!("udp {client} {to} x $d/{i} &\n"),
            });
        }
        script
            .push_str(&format!("wait\nfor i in $(seq 0 {}); do cat $d/$i; done\nrm -r $d\n", probes.len() as i64 - 1));
        let out = self.run(&script).await;
        let answers: Vec<bool> = out.lines().map(|l| l == "yes").collect();
        assert_eq!(answers.len(), probes.len(), "every probe answers: {out}");
        answers
    }

    /// Opens a TCP connection from `client` to `to` (`192.0.2.1:80`), and keeps it open until
    /// the flow is dropped. It returns once the client is about to connect: starting `podman exec`
    /// can take seconds on a busy computer, and that wait is the testbed's, so it never counts
    /// against the time [`Flow::exchange`] gives the box.
    pub async fn connect(&self, client: &Client, to: &str) -> Flow {
        let name = &client.name;
        let mut child = tokio::process::Command::new("podman")
            .args(["exec", "--interactive", &self.container, "sh", "-c"])
            .arg(format!("echo {CONNECTING}; exec nsenter --net=/run/netns/{name} socat - TCP:{to},connect-timeout=1"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("podman");
        let input = child.stdin.take().expect("piped");
        let mut output = BufReader::new(child.stdout.take().expect("piped"));
        let mut started = String::new();
        match tokio::time::timeout(Duration::from_secs(30), output.read_line(&mut started)).await {
            Ok(Ok(_)) if started.trim() == CONNECTING => {}
            other => panic!("{name}'s connection to {to} didn't start: {other:?}, {started:?}"),
        }
        Flow { _child: child, input, output }
    }

    /// Whether a datagram `from` sends to `address` (port 9) arrives at `to`, which listens there for
    /// two seconds: one-way traffic, which a client can't see dropped any other way.
    pub async fn datagram_arrives(&self, from: &Client, to: &Client, address: &str) -> bool {
        let (from, to) = (&from.name, &to.name);
        let out = self
            .run(&format!(
                "d=$(mktemp -d)\n\
                 nsenter --net=/run/netns/{to} timeout 2 socat -u UDP4-RECV:9 - > $d/got 2>/dev/null &\n\
                 sleep 0.5\n\
                 printf x | nsenter --net=/run/netns/{from} socat -u - UDP4-SENDTO:{address}:9 || true\n\
                 wait\n\
                 [ -s $d/got ] && echo yes || echo no\n\
                 rm -r $d\n"
            ))
            .await;
        out.trim() == "yes"
    }

    /// Tells `client` that `address` is at `hardware_address` for good, so it sends to it without
    /// asking over ARP, as a device that knew it from before would.
    pub async fn pin_neighbour(&self, client: &Client, address: &str, hardware_address: &str) {
        let name = &client.name;
        self.run(&format!(
            "nsenter --net=/run/netns/{name} ip neighbour replace {address} lladdr {hardware_address} \
               dev eth0 nud permanent\n"
        ))
        .await;
    }

    /// How fast each of `clients` moves data to or from the fake internet, all of them at once, in
    /// kilobits per second: TCP with iperf3, measured where it is received over three seconds, after
    /// one to get going (TCP's slow start, and a shaper's first burst). The fake internet runs an
    /// iperf3 server per client, from port [`IPERF`] up. Panics when a client gets no connection.
    pub async fn throughput(&self, clients: &[&Client], direction: Direction) -> Vec<u64> {
        self.serve_iperf(clients.len()).await;
        let reverse = match direction {
            Direction::Download => " -R",
            Direction::Upload => "",
        };
        let mut script = String::from("d=$(mktemp -d)\n");
        for (i, client) in clients.iter().enumerate() {
            script.push_str(&format!(
                "nsenter --net=/run/netns/{} iperf3 -c {INTERNET} -p {} -t 3 -O 1 -J --connect-timeout 2000{reverse} \
                   > $d/{i} 2>&1 &\n",
                client.name,
                IPERF + i as u16
            ));
        }
        script.push_str(&format!(
            "wait\nfor i in $(seq 0 {}); do cat $d/$i; echo; echo {RESULTS_APART}; done\nrm -r $d\n",
            clients.len() as i64 - 1
        ));
        let out = self.run(&script).await;
        let results: Vec<&str> = out.split(RESULTS_APART).filter(|r| !r.trim().is_empty()).collect();
        assert_eq!(results.len(), clients.len(), "iperf3 answers for every client: {out}");
        results
            .iter()
            .zip(clients)
            .map(|(result, client)| {
                let json: serde_json::Value = serde_json::from_str(result.trim())
                    .unwrap_or_else(|e| panic!("iperf3 for {}: {e}: {result}", client.name));
                match json["end"]["sum_received"]["bits_per_second"].as_f64() {
                    Some(bits) => (bits / 1000.0).round() as u64,
                    None => panic!("iperf3 for {} measured nothing: {}", client.name, json["error"]),
                }
            })
            .collect()
    }

    /// Has the fake internet run at least `servers` iperf3 servers, from port [`IPERF`] up.
    async fn serve_iperf(&self, servers: usize) {
        let mut running = self.iperf_servers.lock().await;
        if *running >= servers {
            return;
        }
        let ports: Vec<u16> = (*running..servers).map(|i| IPERF + i as u16).collect();
        let mut script = String::from("set -e\n");
        for port in &ports {
            script.push_str(&format!(
                "systemd-run --quiet --unit=wrenway-iperf-{port} nsenter --net=/run/netns/isp \
                   iperf3 --server --bind {INTERNET} --port {port}\n"
            ));
        }
        let listening = ports.iter().map(|p| format!("sport = :{p}")).collect::<Vec<_>>().join(" or ");
        script.push_str(&format!(
            "for i in $(seq 50); do\n\
               [ $(nsenter --net=/run/netns/isp ss -Hltn '( {listening} )' | wc -l) = {} ] && exit 0; sleep 0.1\n\
             done\n\
             echo the iperf3 servers never listened; exit 1\n",
            ports.len()
        ));
        self.run(&script).await;
        *running = servers;
    }

    /// Runs a shell script in the box; panics when it fails.
    async fn run(&self, script: &str) -> String {
        exec(&self.container, script).await.unwrap_or_else(|e| panic!("the testbed failed: {e}"))
    }

    /// Waits until systemd has booted the container.
    async fn booted(&self) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let state = exec(&self.container, "systemctl is-system-running --wait || true").await;
            match state.as_deref().map(str::trim) {
                Ok("running" | "degraded") => return,
                _ if Instant::now() > deadline => panic!("the container didn't boot within 30 s: {state:?}"),
                _ => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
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

        let ports = PORTS.map(|n| format!("wp{n}")).join(" ");
        let script = format!(
            "mkdir -p {EVIDENCE} && cd {EVIDENCE}\n\
             journalctl -b --no-pager -o short-precise > journal.txt 2>&1\n\
             systemctl list-units --all --no-pager > units.txt 2>&1\n\
             nft -j list ruleset > box.nft.json 2>&1\n\
             tc -j -s qdisc show > box.tc-qdisc.json 2>&1\n\
             for p in {ports} lan; do\n\
               tc -j -s class show dev $p > box.tc-class.$p.json 2>&1\n\
               tc -j filter show dev $p > box.tc-filter.$p.json 2>&1\n\
             done\n\
             listings() {{\n\
               for what in link address rule neighbour; do $2 ip -j $what show > $1.ip-$what.json 2>&1; done\n\
               $2 ip -j route show table all > $1.ip-route.json 2>&1\n\
             }}\n\
             listings box ''\n\
             for ns in $(ls /run/netns 2>/dev/null); do listings $ns \"nsenter --net=/run/netns/$ns\"; done\n\
             networkctl --json=short status > box.networkd.json 2>&1\n\
             cp -r /run/systemd/network networkd 2>/dev/null || true\n\
             unbound-control -c /run/wrenway-hal/unbound.conf forward > unbound-forward.txt 2>&1\n\
             unbound-control -c /run/wrenway-hal/unbound.conf list_local_data > unbound-local-data.txt 2>&1\n\
             unbound-control -c /run/wrenway-hal/unbound.conf view_list_local_data captive > unbound-captive.txt 2>&1\n\
             cp /var/lib/misc/dnsmasq.leases . 2>/dev/null || true\n\
             cp {FOREIGN_LEASES} . 2>/dev/null || true\n\
             cp -r /run/wrenway-hal hal-run 2>/dev/null || true\n"
        );
        if let Err(e) = exec_blocking(&self.container, &script) {
            let _ = std::fs::write(dir.join("evidence-failed.txt"), e);
        }
        let from = format!("{}:{EVIDENCE}/.", self.container);
        if let Err(e) = podman(&["cp", &from, &dir.to_string_lossy()]) {
            let _ = std::fs::write(dir.join("evidence-failed.txt"), e);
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
        let _ = podman(&["rm", "--force", "--time", "0", &self.container]);
        let _ = std::fs::remove_dir_all(socket_dir(&self.container));
    }
}

/// Starts the ISP's DHCP server, naming `dns` the DNS server. It is authoritative, so a box that
/// asks again for the address it had gets it at once, from a server that has just started.
fn isp_dhcp(dns: &str) -> String {
    format!(
        "systemd-run --quiet --unit=wrenway-isp-dhcp nsenter --net=/run/netns/isp \
           dnsmasq --keep-in-foreground --user=root --port=0 --interface=eth0 \
             --dhcp-range=198.51.100.100,198.51.100.199,2m --dhcp-option=option:router,{ISP_ROUTER} \
             --dhcp-option=option:dns-server,{dns} --dhcp-authoritative --leasefile-ro --pid-file= \
             --log-dhcp\n"
    )
}

/// How the box went down ([`Testbed::went_down`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Down {
    PoweredOff,
    Rebooted,
    /// Some other way, with the container's exit code: a crash, or a box that only stopped.
    Otherwise(i32),
}

/// A client: a device of its own, plugged into a port or a switch.
#[derive(Debug, Clone)]
pub struct Client {
    name: String,
}

/// An unmanaged switch, plugged into a port.
#[derive(Debug, Clone)]
pub struct Switch {
    name: String,
    /// The box's port its cable leads to.
    port: u32,
}

/// Which way data goes, as a client sees it, in [`Testbed::throughput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// From the fake internet to the client.
    Download,
    /// From the client to the fake internet.
    Upload,
}

/// What a client probes, in [`Testbed::answered`].
#[derive(Debug, Clone)]
pub enum Probe {
    /// A TCP connection to an address and port (`192.0.2.1:443`).
    Tcp(String),
    /// A DNS query over UDP, for `router.home.arpa`, to a server's address.
    Dns(String),
    /// One UDP datagram to an address and port (`192.0.2.1:67`).
    Udp(String),
}

/// A DNS query for `router.home.arpa` (A, IN, recursion desired), as `printf` takes it in octal.
const DNS_QUERY: &str = "\\022\\064\\001\\000\\000\\001\\000\\000\\000\\000\\000\\000\
                         \\006router\\004home\\004arpa\\000\\000\\001\\000\\001";

/// What the shell of [`Testbed::connect`] says before its client connects.
const CONNECTING: &str = "connecting";

/// A TCP connection from a client, open until it is dropped.
pub struct Flow {
    _child: tokio::process::Child,
    input: tokio::process::ChildStdin,
    output: BufReader<tokio::process::ChildStdout>,
}

impl Flow {
    /// Sends `line` and gives the line that comes back within 2 s (the client connects in that time
    /// on a flow's first exchange), or why none did.
    pub async fn exchange(&mut self, line: &str) -> Result<String, String> {
        self.input.write_all(format!("{line}\n").as_bytes()).await.map_err(|e| format!("can't send: {e}"))?;
        self.input.flush().await.map_err(|e| format!("can't send: {e}"))?;
        let mut answer = String::new();
        match tokio::time::timeout(Duration::from_secs(2), self.output.read_line(&mut answer)).await {
            Err(_) => Err("no answer within 2 s".into()),
            Ok(Err(e)) => Err(format!("can't read: {e}")),
            Ok(Ok(0)) => Err("the connection is closed".into()),
            Ok(Ok(_)) => Ok(answer.trim_end().into()),
        }
    }
}

/// A shell line that waits, for up to two seconds, until `interface` (in the namespace `namespace`,
/// or the box's own with `None`) forwards, when it is a bridge's port. A port whose carrier just
/// came on forwards only once the kernel's link watch has seen the carrier, which may take up to a
/// second; until then the bridge drops what it would send there, such as a client's first ARP.
fn until_forwarding(namespace: Option<&str>, interface: &str) -> String {
    let enter = namespace.map(|n| format!("nsenter --net=/run/netns/{n} ")).unwrap_or_default();
    format!(
        "for i in $(seq 100); do l=$({enter}bridge link show dev {interface}); \
           case \"$l\" in *'state forwarding'*|'') break ;; esac; \
           sleep 0.02; done\n"
    )
}
