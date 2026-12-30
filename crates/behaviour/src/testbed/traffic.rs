//! What the clients do on the network: ping, look names up, connect, send datagrams, measure
//! throughput, and the probes that many at once answer or not; and the core's stand-in on the box.

use std::{
    net::Ipv4Addr,
    process::Stdio,
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::{INTERNET, TESTBED, Testbed, lan::Client};
use crate::dns;

/// The fake internet's first iperf3 server's port ([`Testbed::throughput`]).
pub const IPERF: u16 = 5201;

/// What the throughput script prints between two clients' results.
const RESULTS_APART: &str = "--- next client ---";

/// A service [`Testbed::browse`] lists, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub host: String,
    pub address: String,
    pub port: u16,
}

impl Listed {
    /// A line of `avahi-browse --parsable`: `=;eth0;IPv4;Wrenway;_https._tcp;local;router.local;192.0.2.1;443;`
    /// for one it resolved.
    fn read(line: &str) -> Option<Listed> {
        let fields: Vec<&str> = line.split(';').collect();
        let ["=", _, _, name, _, _, host, address, port, ..] = fields[..] else { return None };
        Some(Listed { name: name.into(), host: host.into(), address: address.into(), port: port.parse().ok()? })
    }
}

impl Testbed {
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

    /// `client` starts pinging `to`, one ping a tenth of a second after the last was answered or a
    /// second went by without, until [`Testbed::pings_unanswered`].
    pub async fn keep_pinging(&self, client: &Client, to: &str) {
        let name = &client.name;
        self.run(&format!(
            "systemd-run --quiet --unit=wrenway-testbed-pinging-{name} nsenter --net=/run/netns/{name} sh -c \
               'while :; do busybox ping -c 1 -W 1 {to} > /dev/null 2>&1 && echo answered || echo unanswered; \
                sleep 0.1; done >> {TESTBED}/{name}.pings'\n"
        ))
        .await;
    }

    /// Stops `client`'s pinging ([`Testbed::keep_pinging`]), and says how many pings it sent and how
    /// many of them went unanswered.
    pub async fn pings_unanswered(&self, client: &Client) -> (usize, usize) {
        let name = &client.name;
        let out = self
            .run(&format!("systemctl stop wrenway-testbed-pinging-{name}.service\ncat {TESTBED}/{name}.pings\n"))
            .await;
        let sent = out.lines().filter(|l| ["answered", "unanswered"].contains(l)).count();
        (sent, out.lines().filter(|l| *l == "unanswered").count())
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

    /// Looks `name` up at the resolver `server` on the box itself, as a VPN's plugin hands on what a device looks
    /// up through its tunnel, over UDP or TCP: the addresses, or why there are none.
    pub async fn look_up_from_the_box(&self, server: &str, name: &str, tcp: bool) -> Result<Vec<Ipv4Addr>, String> {
        let to = if tcp { format!("TCP4:{server}:53") } else { format!("UDP4-DATAGRAM:{server}:53") };
        let mut query = dns::query(1, name);
        if tcp {
            query.splice(0..0, (query.len() as u16).to_be_bytes());
        }
        let mut child = crate::podman::async_command()
            .args(["exec", "--interactive", &self.lab, "socat", "-t", "1", "-", &to])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("podman");
        let mut input = child.stdin.take().expect("piped");
        input.write_all(&query).await.map_err(|e| format!("can't send: {e}"))?;
        drop(input);
        let out = child.wait_with_output().await.map_err(|e| format!("can't ask: {e}"))?.stdout;
        let answer = out.get(if tcp { 2 } else { 0 }..).filter(|answer| !answer.is_empty());
        let records = dns::records(1, answer.ok_or(format!("no answer from {to} within 1 s"))?)?;
        Ok(records.into_iter().map(|(address, _)| address).collect())
    }

    /// Asks the LAN `from` is on over mDNS (`224.0.0.251`, port 5353) for `name`'s IPv4 addresses,
    /// and waits a second for an answer: the addresses, or why there are none.
    pub async fn look_up_mdns(&self, from: &Client, name: &str) -> Result<Vec<Ipv4Addr>, String> {
        Ok(self.ask(from, "224.0.0.251:5353", name).await?.into_iter().map(|(address, _)| address).collect())
    }

    /// Looks `name` up on `from` as a desktop Linux does: `getent`, through nss-mdns
    /// (`mdns4_minimal` alone) and an avahi-daemon of the client's own, a full mDNS querier on port
    /// 5353 that checks where an answer comes from (RFC 6762, 11). The address it gives, or why
    /// there is none (avahi's log, when nothing came within 5 seconds). Each look-up starts a fresh
    /// avahi-daemon, in a mount namespace of its own (its socket, and `nsswitch.conf`), so nothing
    /// is cached and clients don't share it.
    pub async fn resolve_as_a_desktop(&self, from: &Client, name: &str) -> Result<Vec<Ipv4Addr>, String> {
        let client = &from.name;
        let out = self
            .run(&format!(
                "d=$(mktemp -d)\n\
                 printf '[server]\\nhost-name={client}\\nuse-ipv4=yes\\nuse-ipv6=no\\nallow-interfaces=eth0\\n\
                   enable-dbus=no\\n[wide-area]\\nenable-wide-area=no\\n[publish]\\ndisable-publishing=yes\\n' \
                   > $d/avahi-daemon.conf\n\
                 echo 'hosts: mdns4_minimal' > $d/nsswitch.conf\n\
                 mkdir -p /run/avahi-daemon\n\
                 cat > $d/look-up <<'EOF'\n\
                 mount -t tmpfs tmpfs /run/avahi-daemon\n\
                 mount --bind $1/nsswitch.conf /etc/nsswitch.conf\n\
                 avahi-daemon --no-drop-root --no-chroot --no-rlimits -f $1/avahi-daemon.conf > $1/avahi.log 2>&1 &\n\
                 for i in $(seq 50); do grep -q 'Server startup complete' $1/avahi.log && break; sleep 0.1; done\n\
                 timeout 5 getent ahostsv4 $2 > $1/found\n\
                 kill $! 2> /dev/null; wait\n\
                 EOF\n\
                 nsenter --net=/run/netns/{client} unshare --mount sh $d/look-up $d {name}\n\
                 if [ -s $d/found ]; then echo found; awk '{{print $1}}' $d/found | sort -u; \
                 else echo none; cat $d/avahi.log; fi\n\
                 rm -r $d\n"
            ))
            .await;
        let mut lines = out.lines();
        match lines.next() {
            Some("found") => lines.map(|l| l.parse().map_err(|e| format!("{l}: {e}"))).collect(),
            _ => Err(format!("{name} not found on {client}: {out}")),
        }
    }

    /// What `avahi-browse` lists on `from` of the services of type `kind` (`_https._tcp`), looking for as long
    /// as it takes to have them all: an avahi-daemon of the client's own, with a system bus of its own, as in
    /// [`Self::resolve_as_a_desktop`].
    pub async fn browse(&self, from: &Client, kind: &str) -> Vec<Listed> {
        let client = &from.name;
        let out = self
            .run(&format!(
                "d=$(mktemp -d)\n\
                 printf '[server]\\nhost-name={client}\\nuse-ipv4=yes\\nuse-ipv6=no\\nallow-interfaces=eth0\\n\
                   [wide-area]\\nenable-wide-area=no\\n[publish]\\ndisable-publishing=yes\\n' > $d/avahi-daemon.conf\n\
                 mkdir -p /run/avahi-daemon\n\
                 cat > $d/browse <<'EOF'\n\
                 mount -t tmpfs tmpfs /run/avahi-daemon\n\
                 mount -t tmpfs tmpfs /run/dbus\n\
                 dbus-daemon --system --nofork --nopidfile > $1/bus.log 2>&1 &\n\
                 bus=$!\n\
                 for i in $(seq 50); do [ -S /run/dbus/system_bus_socket ] && break; sleep 0.1; done\n\
                 avahi-daemon --no-drop-root --no-chroot --no-rlimits -f $1/avahi-daemon.conf > $1/avahi.log 2>&1 &\n\
                 avahi=$!\n\
                 for i in $(seq 50); do grep -q 'Server startup complete' $1/avahi.log && break; sleep 0.1; done\n\
                 timeout 10 avahi-browse --resolve --parsable --terminate $2 > $1/listed 2> $1/browse.log \
                   || echo failed >> $1/listed\n\
                 kill $avahi $bus; wait\n\
                 EOF\n\
                 nsenter --net=/run/netns/{client} unshare --mount sh $d/browse $d {kind}\n\
                 cat $d/listed; grep -q failed $d/listed && cat $d/*.log\n\
                 rm -r $d\n"
            ))
            .await;
        assert!(!out.contains("failed"), "avahi-browse on {client}: {out}");
        out.lines().filter_map(Listed::read).collect()
    }

    /// `client` has a name of its own, `<its name>.local`, as a printer or a TV has: an avahi-daemon
    /// in its namespaces tells it and answers for it, until the testbed ends.
    pub async fn has_an_mdns_name(&self, client: &Client) {
        self.answers_as(client, "").await;
    }

    /// `client` has the service `service` of type `kind` (`_ipp._tcp`), with the text `text`, as well as a
    /// name of its own ([`Self::has_an_mdns_name`]): its avahi-daemon announces it.
    pub async fn has_a_service(&self, client: &Client, service: &str, kind: &str, text: &str) {
        self.answers_as(
            client,
            &format!(
                "<service-group><name>{service}</name><service><type>{kind}</type><port>631</port>\
                 <txt-record>{text}</txt-record></service></service-group>"
            ),
        )
        .await;
    }

    /// `client` runs an avahi-daemon of its own, with the service file `service` unless that is empty.
    async fn answers_as(&self, client: &Client, service: &str) {
        let name = &client.name;
        self.run(&format!(
            "d={TESTBED}/{name}.avahi\n\
             mkdir -p $d/services /run/avahi-daemon /etc/avahi/services\n\
             [ -z '{service}' ] || echo '{service}' > $d/services/one.service\n\
             printf '[server]\\nhost-name={name}\\nuse-ipv4=yes\\nuse-ipv6=no\\nallow-interfaces=eth0\\n\
               enable-dbus=no\\n[wide-area]\\nenable-wide-area=no\\n' > $d/avahi-daemon.conf\n\
             systemd-run --quiet --unit=avahi-{name} nsenter --net=/run/netns/{name} unshare --mount sh -c \
               \"mount -t tmpfs tmpfs /run/avahi-daemon && mount --bind $d/services /etc/avahi/services && \
                 exec avahi-daemon --no-drop-root --no-chroot --no-rlimits -f $d/avahi-daemon.conf > $d/log 2>&1\"\n\
             for i in $(seq 100); do grep -q 'Server startup complete' $d/log 2>/dev/null && exit 0; sleep 0.1; done\n\
             cat $d/log; exit 1\n"
        ))
        .await;
    }

    /// `client` answers each SSDP search as a TV does: it is at `client`'s address, by unicast to whoever asks.
    pub async fn answers_ssdp(&self, client: &Client) {
        let name = &client.name;
        self.run(&format!(
            "printf 'cat > /dev/null; printf \"HTTP/1.1 200 OK\\\\r\\\\nST: ssdp:tv\\\\r\\\\nUSN: {name}\\\\r\\\\n\\\\r\\\\n\"\\n' \
               > {TESTBED}/{name}.ssdp\n\
             systemd-run --quiet --unit=ssdp-{name} nsenter --net=/run/netns/{name} \
               socat UDP4-RECVFROM:1900,ip-add-membership=239.255.255.250:eth0,fork 'EXEC:sh {TESTBED}/{name}.ssdp'\n\
             for i in $(seq 50); do\n\
               nsenter --net=/run/netns/{name} ss -Hlun 'sport = :1900' | grep -q . && exit 0; sleep 0.1\n\
             done\n\
             echo {name} never listened; exit 1\n"
        ))
        .await;
    }

    /// What `from` hears within two seconds of searching for a TV over SSDP.
    pub async fn search_ssdp(&self, from: &Client) -> String {
        let name = &from.name;
        self.run(&format!(
            "printf 'M-SEARCH * HTTP/1.1\\r\\nHOST: 239.255.255.250:1900\\r\\nMAN: \"ssdp:discover\"\\r\\nMX: 1\\r\\n\
               ST: ssdp:tv\\r\\n\\r\\n' | nsenter --net=/run/netns/{name} \
               socat -t 2 - UDP4-DATAGRAM:239.255.255.250:1900,so-bindtodevice=eth0\n"
        ))
        .await
    }

    /// Whether what `from` sends to everyone (`255.255.255.255`, port 9) arrives at each of `to`, which listen
    /// for two seconds.
    pub async fn broadcast_arrives(&self, from: &Client, to: &[&Client]) -> Vec<bool> {
        let from = &from.name;
        let names: Vec<&str> = to.iter().map(|c| c.name.as_str()).collect();
        let names = names.join(" ");
        let out = self
            .run(&format!(
                "d=$(mktemp -d)\n\
                 for c in {names}; do\n\
                   nsenter --net=/run/netns/$c timeout 2 socat -u UDP4-RECV:9 - > $d/$c 2>/dev/null &\n\
                 done\n\
                 sleep 0.5\n\
                 printf x | nsenter --net=/run/netns/{from} \
                   socat -u - UDP4-DATAGRAM:255.255.255.255:9,broadcast,so-bindtodevice=eth0 || true\n\
                 wait\n\
                 for c in {names}; do [ -s $d/$c ] && echo yes || echo no; done\n\
                 rm -r $d\n"
            ))
            .await;
        out.lines().map(|line| line == "yes").collect()
    }

    /// Sends a query for `name` from `from`'s `eth0` to `to`, and reads the first answer, from
    /// whichever address it comes.
    async fn ask(&self, from: &Client, to: &str, name: &str) -> Result<Vec<(Ipv4Addr, u32)>, String> {
        static QUERIES: AtomicU32 = AtomicU32::new(1);
        let id = (QUERIES.fetch_add(1, Ordering::Relaxed) & 0xffff) as u16;
        let mut child = crate::podman::async_command()
            .args(["exec", "--interactive", &self.lab])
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

    /// `client` answers each UDP datagram to its `port` with the same.
    pub async fn answers_datagrams(&self, client: &Client, port: u16) {
        let name = &client.name;
        self.run(&format!(
            "systemd-run --quiet --unit=datagrams-{name} \\
               nsenter --net=/run/netns/{name} socat UDP4-RECVFROM:{port},fork EXEC:cat\n\
             for i in $(seq 50); do\n\
               nsenter --net=/run/netns/{name} ss -Hlun 'sport = :{port}' | grep -q . && exit 0; sleep 0.1\n\
             done\n\
             echo {name} never listened; exit 1\n"
        ))
        .await;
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

    /// The core's burst from the box toward `address` (#221): `datagrams` UDP datagrams of a byte
    /// each to its discard port, 9, one after another, as the core's locating sends them.
    pub async fn burst_from_the_box(&self, address: &str, datagrams: u64) {
        self.run(&format!("for i in $(seq {datagrams}); do printf x | socat -u - UDP4-SENDTO:{address}:9; done\n"))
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
        self.open(client, &format!("TCP:{to},connect-timeout=1")).await
    }

    /// Opens `to`, as socat names it, from `client`, and keeps it open until the flow is dropped.
    async fn open(&self, client: &Client, to: &str) -> Flow {
        let name = &client.name;
        let mut child = crate::podman::async_command()
            .args(["exec", "--interactive", &self.lab, "sh", "-c"])
            .arg(format!("echo {CONNECTING}; exec nsenter --net=/run/netns/{name} socat - {to}"))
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

    /// `viewer` asks `source` for a stream over UDP, at `address`, with one datagram, and says nothing
    /// more; `source` then sends ten lines a second until the flow is dropped, as a camera does.
    /// [`Flow::streams`] tells whether they arrive.
    pub async fn stream(&self, viewer: &Client, source: &Client, address: &str) -> Flow {
        let name = &source.name;
        self.run(&format!(
            "systemd-run --quiet --unit=wrenway-testbed-stream-{name} nsenter --net=/run/netns/{name} \
               socat UDP4-RECVFROM:5004,fork SYSTEM:'while echo frame; do sleep 0.1; done'\n\
             for i in $(seq 50); do nsenter --net=/run/netns/{name} ss -Hlun 'sport = :5004' | grep -q . && exit 0; \
               sleep 0.1; done; exit 1\n"
        ))
        .await;
        let mut flow = self.open(viewer, &format!("UDP4:{address}:5004")).await;
        flow.input.write_all(b"go\n").await.expect("the viewer runs");
        flow.input.flush().await.expect("the viewer runs");
        flow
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

    /// Turns IPv6 on for `client`'s `eth0`, as most devices have it, and waits until its link-local
    /// address is its own (duplicate detection done): a [`Probe::Tcp`] to `[fe80::…%eth0]:443` then
    /// goes out of it. Its link goes down and up for it, so this comes before it asks for an address.
    pub async fn turn_on_link_local(&self, client: &Client) {
        let name = &client.name;
        self.run(&format!(
            "nsenter --net=/run/netns/{name} sh -ec '\
               echo 0 > /proc/sys/net/ipv6/conf/all/disable_ipv6\n\
               echo 0 > /proc/sys/net/ipv6/conf/default/disable_ipv6\n\
               echo 0 > /proc/sys/net/ipv6/conf/eth0/disable_ipv6\n\
               ip link set eth0 down\n\
               ip link set eth0 up\n\
               {}'\n",
            until_link_local("eth0")
        ))
        .await;
    }

    /// Gives `client`, its IPv6 on ([`Testbed::turn_on_link_local`]), an interface `eth0.{vlan}` that
    /// sends on `vlan` tagged out of its `eth0`, as a device that tries to hop onto another VLAN does,
    /// and waits until its link-local address there is its own. Its name.
    pub async fn tag_onto(&self, client: &Client, vlan: u16) -> String {
        let (name, device) = (&client.name, format!("eth0.{vlan}"));
        self.run(&format!(
            "nsenter --net=/run/netns/{name} sh -ec '\
               ip link add link eth0 name {device} type vlan id {vlan}\n\
               ip link set {device} up\n\
               {}'\n",
            until_link_local(&device)
        ))
        .await;
        device
    }

    /// The link-local addresses that answer `client`'s ping to every IPv6 node on its link
    /// (`ff02::1`), sent out of its `eth0` twice, a second apart, but its own: whoever it reaches
    /// over IPv6 there without a router in between. Its own answer proves the ping went out: panics
    /// without it.
    pub async fn answer_all_nodes(&self, client: &Client) -> Vec<String> {
        let name = &client.name;
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{name} ip -6 -o address show dev eth0 scope link | awk '{{print \"own\", $4}}'\n\
                 nsenter --net=/run/netns/{name} busybox ping -6 -I eth0 -c 2 -W 2 ff02::1 2>&1 | \
                   sed -n 's/.* bytes from \\([^ %]*\\)[%:].*/\\1/p' | sort -u\n"
            ))
            .await;
        let own: Vec<&str> =
            out.lines().filter_map(|l| l.strip_prefix("own ")).filter_map(|a| a.split('/').next()).collect();
        let answered: Vec<String> = out.lines().filter(|l| !l.starts_with("own ")).map(String::from).collect();
        assert!(answered.iter().any(|a| own.contains(&a.as_str())), "{name}'s ping to ff02::1 never went out: {out}");
        answered.into_iter().filter(|a| !own.contains(&a.as_str())).collect()
    }

    /// Gives `client` a route to `address` on its own link, out of `eth0`: it asks for it over ARP
    /// there, as a device on the same subnet would, whatever its own subnet is.
    pub async fn route_on_link(&self, client: &Client, address: &str) {
        let name = &client.name;
        self.run(&format!("nsenter --net=/run/netns/{name} ip route replace {address} dev eth0\n")).await;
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

    /// How fast `from` sends to `to`, another client, at its `address`, or receives from it, in kilobits
    /// per second, measured as [`Self::throughput`] measures it. `from` opens the connection.
    pub async fn throughput_between(&self, from: &Client, to: &Client, address: &str, direction: Direction) -> u64 {
        let reverse = if direction == Direction::Download { " -R" } else { "" };
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{to} iperf3 --server --one-off --daemon --bind {address} --port {IPERF}\n\
                 for i in $(seq 50); do\n\
                   [ -n \"$(nsenter --net=/run/netns/{to} ss -Hltn 'sport = :{IPERF}')\" ] && break; sleep 0.1\n\
                 done\n\
                 nsenter --net=/run/netns/{from} iperf3 -c {address} -p {IPERF} -t 3 -O 1 -J --connect-timeout 2000{reverse} 2>&1 \
                   || true\n",
                to = to.name,
                from = from.name,
            ))
            .await;
        let json: serde_json::Value =
            serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("iperf3 for {}: {e}: {out}", from.name));
        match json["end"]["sum_received"]["bits_per_second"].as_f64() {
            Some(bits) => (bits / 1000.0).round() as u64,
            None => panic!("iperf3 for {} measured nothing: {}", from.name, json["error"]),
        }
    }

    /// How fast the box itself moves data to or from the fake internet, as [`Self::iperf3_from_the_box`]
    /// measures it.
    pub async fn throughput_of_the_box(&self, direction: Direction) -> u64 {
        self.serve_iperf(1).await;
        self.iperf3_from_the_box(INTERNET, direction).await
    }

    /// How fast the box moves data to or from the iperf3 server at `to`, in bits a second: over four
    /// connections, measured where it is received over five seconds, after one to get going.
    pub async fn iperf3_from_the_box(&self, to: &str, direction: Direction) -> u64 {
        let reverse = if direction == Direction::Download { " -R" } else { "" };
        let out = self
            .run(&format!("iperf3 -c {to} -p {IPERF} -P 4 -t 5 -O 1 -J --connect-timeout 2000{reverse} 2>&1 || true\n"))
            .await;
        let json: serde_json::Value =
            serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("iperf3 on the box: {e}: {out}"));
        match json["end"]["sum_received"]["bits_per_second"].as_f64() {
            Some(bits) => bits as u64,
            None => panic!("iperf3 on the box measured nothing: {}", json["error"]),
        }
    }

    /// How many connections the box holds to the internet speed test's server.
    pub async fn speed_test_connections(&self) -> usize {
        let out = self.run(&format!("ss -Htn state established dst {INTERNET} dport = :80\n")).await;
        out.lines().count()
    }

    /// `client` moves about `bytes` to or from the fake internet over TCP (iperf3), and gives how many
    /// were received at the other end: what the transfer carried, without any header.
    pub async fn transfer(&self, client: &Client, direction: Direction, bytes: u64) -> u64 {
        self.serve_iperf(1).await;
        let reverse = if direction == Direction::Download { " -R" } else { "" };
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{} iperf3 -c {INTERNET} -p {IPERF} -n {bytes} -J --connect-timeout 2000{reverse} \
                   2>&1 || true\n",
                client.name
            ))
            .await;
        let json: serde_json::Value =
            serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("iperf3 for {}: {e}: {out}", client.name));
        json["end"]["sum_received"]["bytes"]
            .as_u64()
            .unwrap_or_else(|| panic!("iperf3 for {} moved nothing: {}", client.name, json["error"]))
    }

    /// `client` opens a TLS connection to the fake internet's port 443, asking for the server `name`, and
    /// sends it `bytes`, which it sends back.
    pub async fn send_over_https(&self, client: &Client, name: &str, bytes: u64) {
        let client = &client.name;
        self.run(&format!(
            "[ $(head -c {bytes} /dev/zero | nsenter --net=/run/netns/{client} timeout 20 \
                 socat -t 2 - OPENSSL:{INTERNET}:443,verify=0,snihost={name} | wc -c) = {bytes} ] \
               || {{ echo {client} never got its bytes back from {name}; exit 1; }}\n"
        ))
        .await;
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
}

/// Which way data goes, as a client sees it, in [`Testbed::throughput`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// From the fake internet to the client.
    Download,
    /// From the client to the fake internet.
    Upload,
}

/// Waits, up to ten seconds, until `device`'s IPv6 link-local address is its own: there, and no
/// longer tentative. The end of a script in the client's namespace.
fn until_link_local(device: &str) -> String {
    format!(
        "for i in $(seq 100); do\n\
           ip -6 address show dev {device} scope link | grep -q inet6 \
             && ! ip -6 address show dev {device} tentative | grep -q inet6 && exit 0\n\
           sleep 0.1\n\
         done\n\
         echo the link-local address of {device} never came; exit 1"
    )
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
    /// Whether what its other end sends by itself ([`Testbed::stream`]) still arrives: lines sent
    /// before now are read away first.
    pub async fn streams(&mut self) -> bool {
        let mut line = String::new();
        let sent_before = tokio::time::Instant::now() + Duration::from_millis(500);
        while tokio::time::timeout_at(sent_before, self.output.read_line(&mut line)).await.is_ok_and(|n| n.is_ok()) {}
        tokio::time::timeout(Duration::from_secs(2), self.output.read_line(&mut line)).await.is_ok_and(|n| n.is_ok())
    }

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

/// What the box's RADIUS server answered a switch that asked for a hardware address
/// ([`Testbed::ask_radius`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RadiusAnswer {
    /// Access-Accept, with the VLAN its tunnel attributes give (RFC 3580), or none.
    Accepted { vlan: Option<u16> },
    /// Access-Reject.
    Rejected,
}

impl Testbed {
    /// `switch` asks the box's RADIUS server at `server` for `hardware_address`, as a switch's MAC
    /// authentication (MAB) does: `User-Name` and `User-Password` the address as 12 hex digits,
    /// `Calling-Station-Id` in RFC 3580's upper case with dashes, and `NAS-Port` `port`, signed with
    /// `secret` (radclient, from the testbed's freeradius-utils). Gives the answer, or `None` when
    /// nothing answered within 2 seconds.
    pub async fn ask_radius(
        &self,
        switch: &Client,
        server: &str,
        hardware_address: &str,
        port: u32,
        secret: &str,
    ) -> Option<RadiusAnswer> {
        let bare: String = hardware_address.chars().filter(|c| *c != ':').collect();
        let dashed = hardware_address.to_ascii_uppercase().replace(':', "-");
        let request = format!(
            "User-Name = {bare}, User-Password = {bare}, Calling-Station-Id = \\\"{dashed}\\\", NAS-Port = {port}"
        );
        let out = self
            .run(&format!(
                "echo \"{request}\" | nsenter --net=/run/netns/{} radclient -x -r 1 -t 2 {server}:1812 auth {secret} 2>&1 || true\n",
                switch.name
            ))
            .await;
        if out.contains("Received Access-Reject") {
            return Some(RadiusAnswer::Rejected);
        }
        if !out.contains("Received Access-Accept") {
            return None;
        }
        let vlan = out
            .lines()
            .find_map(|line| line.trim().strip_prefix("Tunnel-Private-Group-Id:0 = "))
            .and_then(|vlan| vlan.trim_matches('"').parse().ok());
        Some(RadiusAnswer::Accepted { vlan })
    }
}

/// A RADIUS Disconnect-Request a switch heard ([`Testbed::disconnect_heard`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeardDisconnect {
    /// The hardware address its `Calling-Station-Id` names, as written there.
    pub calling_station_id: Option<String>,
    /// Whether its Request Authenticator is right for the secret (RFC 5176, section 3.1): it was
    /// signed with that secret.
    pub signed: bool,
}

/// Where a switch's listener keeps every datagram it got, one after the other.
fn disconnects_of(switch: &Client) -> String {
    format!("/run/wrenway-testbed-disconnects-{}", switch.name)
}

impl Testbed {
    /// `switch` listens for RADIUS Disconnect-Requests on its UDP port 3799, as a switch set up for
    /// them does, and keeps what it gets without answering ([`Testbed::disconnect_heard`]).
    pub async fn listen_for_disconnects(&self, switch: &Client) {
        let (name, kept) = (&switch.name, disconnects_of(switch));
        self.run(&format!(
            "rm -f {kept}\n\
             systemd-run --quiet --unit=wrenway-testbed-disconnects-{name} nsenter --net=/run/netns/{name} \
               socat -u UDP4-RECV:3799,reuseaddr OPEN:{kept},creat,append\n\
             for _ in $(seq 50); do \
               nsenter --net=/run/netns/{name} ss -Hlun 'sport = :3799' | grep -q . && break; sleep 0.1; done\n"
        ))
        .await;
    }

    /// The first Disconnect-Request `switch` heard since it listened, waiting up to 5 seconds for
    /// one, checked against `secret`; `None` when none came, or what came is no Disconnect-Request
    /// (RADIUS code 40).
    pub async fn disconnect_heard(&self, switch: &Client, secret: &str) -> Option<HeardDisconnect> {
        let kept = disconnects_of(switch);
        // The first datagram (its length is in its bytes 3 and 4), and the MD5 of it with its
        // authenticator zeroed and the secret after it.
        let out = self
            .run(&format!(
                "for _ in $(seq 50); do [ -s {kept} ] && break; sleep 0.1; done\n\
                 [ -s {kept} ] || exit 0\n\
                 length=$(od -An -tu1 -j2 -N2 {kept} | awk '{{print $1 * 256 + $2}}')\n\
                 head -c $length {kept} > {kept}.first\n\
                 od -An -tx1 -v {kept}.first | tr -d ' \\n'; echo\n\
                 {{ head -c 4 {kept}.first; head -c 16 /dev/zero; tail -c +21 {kept}.first; printf '%s' '{secret}'; }} \
                   | openssl dgst -md5 -r | cut -d' ' -f1\n"
            ))
            .await;
        let mut lines = out.lines();
        let packet = hex(lines.next()?)?;
        let digest = lines.next()?.trim().to_owned();
        if packet.len() < 20 || packet[0] != 40 {
            return None;
        }
        let authenticator: String = packet[4..20].iter().map(|b| format!("{b:02x}")).collect();
        let mut calling_station_id = None;
        let mut attributes = &packet[20..];
        while let [kind, length, ..] = *attributes {
            let length = usize::from(length);
            if length < 2 || length > attributes.len() {
                break;
            }
            if kind == 31 {
                calling_station_id = Some(String::from_utf8_lossy(&attributes[2..length]).into_owned());
            }
            attributes = &attributes[length..];
        }
        Some(HeardDisconnect { calling_station_id, signed: authenticator == digest })
    }
}

/// The bytes `text` writes in hexadecimal, two digits each.
fn hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}
