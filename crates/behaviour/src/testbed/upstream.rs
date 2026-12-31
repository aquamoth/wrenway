//! What is plugged in upstream: the ISP (its router, DHCP and DNS servers, and the fake internet
//! beyond it, with HTTPS for the check host), a modem whose internet is down, and moving the ISP
//! from port to port.

use super::{
    Testbed,
    lan::{Client, Switch, until_forwarding},
};
use crate::certificates::{CHECK_HOST, certificates};

/// The fake internet behind the ISP: one address, which answers on port 7.
pub const INTERNET: &str = "203.0.113.10";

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

/// The internet speed test's server, which is [`INTERNET`] here.
pub const SPEED_SERVER: &str = "speed.cloudflare.com";

/// What the fake internet answers one connection to [`SPEED_SERVER`] with: as many bytes as asked for,
/// or a word once it took what was sent, one request after another.
const SPEED: &str = r#"while read -r method path rest; do
  length=0
  while read -r name value && [ "$name" != "$(printf '\r')" ]; do
    [ "$name" = Content-Length: ] && length=${value%?}
  done
  case $method in
    GET) printf 'HTTP/1.1 200 OK\r\nContent-Length: %s\r\n\r\n' "${path#*bytes=}"; head -c "${path#*bytes=}" /dev/zero ;;
    POST) head -c "$length" > /dev/null; printf 'HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok' ;;
  esac
done
"#;

/// Where, inside the container, the fake internet keeps its certificates.
pub(super) const INTERNET_FILES: &str = "/var/tmp/wrenway-internet";

/// The certificate the fake internet serves HTTPS with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Https {
    /// Signed by the run's test CA, which the box's trust store holds.
    Trusted,
    /// Self-signed, so no trust store knows it: what a captive upstream serves.
    Unknown,
}

impl Testbed {
    /// Routes `prefix` (`192.168.37.0/24`) from the ISP through `via`, the WAN lease's address, as
    /// someone upstream trying to reach the LAN would.
    pub async fn route_from_isp(&self, prefix: &str, via: &str) {
        self.run(&format!("nsenter --net=/run/netns/isp ip route add {prefix} via {via}")).await;
    }

    /// Plugs the ISP into `port`: a namespace, `isp`, whose DHCP server ([`ISP_ROUTER`]) hands out
    /// two-minute leases from `198.51.100.100` up, naming itself the router and the first of
    /// [`ISP_DNS`] the DNS server, and behind which lie those DNS servers and the fake internet:
    /// [`INTERNET`], whose port 853 takes a connection, as a resolver over TLS does, and whose port 7 answers
    /// each line with the line and where it came from (`hello
    /// from 198.51.100.150`), so a test sees the address NAT gave it, and whose port 443 serves
    /// HTTPS for [`CHECK_HOST`] with a certificate from the run's test CA ([`Https::Trusted`]).
    /// Its port 80 serves the internet speed test ([`SPEED_SERVER`]).
    /// Both DNS servers answer [`CHECK_HOST`] and [`SPEED_SERVER`] with [`INTERNET`]. The box's trust store holds the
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
                     --address=/{CHECK_HOST}/{INTERNET} --address=/{SPEED_SERVER}/{INTERNET} --log-queries\n",
                ISP_DNS[n], EXAMPLE_AT[n]
            )
        };
        self.on_the_box(&format!("cat >> /etc/ssl/certs/ca-certificates.crt <<'END'\n{}END\n", certificates.ca)).await;
        self.run(&format!(
            "set -e\n\
             mkdir -p {INTERNET_FILES}\n\
             cat > {INTERNET_FILES}/trusted.pem <<'END'\n{}END\n\
             cat > {INTERNET_FILES}/unknown.pem <<'END'\n{}END\n\
             cat > {INTERNET_FILES}/speed <<'END'\n{SPEED}END\n\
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
             systemd-run --quiet --unit=wrenway-dns-over-tls nsenter --net=/run/netns/isp \
               socat TCP-LISTEN:853,bind={INTERNET},reuseaddr,fork PIPE\n\
             systemd-run --quiet --unit=wrenway-speed nsenter --net=/run/netns/isp \
               socat TCP-LISTEN:80,bind={INTERNET},reuseaddr,fork EXEC:'sh {INTERNET_FILES}/speed'\n\
             {}{}",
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

    /// The names the ISP's DNS servers were asked for so far, one per query, lowercase, as they
    /// logged them: what the box sent upstream.
    pub async fn asked_upstream(&self) -> Vec<String> {
        let log = self
            .run(
                "journalctl --sync\n\
                 journalctl --no-pager --quiet --output=cat -u wrenway-isp-dns0 -u wrenway-isp-dns1 || true\n",
            )
            .await;
        // `query[A] www.example.com from 198.51.100.100`
        log.lines()
            .filter_map(|line| line.strip_prefix("query["))
            .filter_map(|rest| rest.split_whitespace().nth(1))
            .map(str::to_ascii_lowercase)
            .collect()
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

    /// Plugs `port`'s NIC back in, after [`Self::unplug_nic`], its cable leading to the ISP again,
    /// whose DHCP server starts again on the new cable.
    pub async fn plug_nic_back_to_isp(&self, port: u32) {
        self.run(&format!(
            "set -e\n\
             {}\
             systemctl stop wrenway-isp-dhcp\n",
            self.os.port_made(port, "unplugged")
        ))
        .await;
        self.isp_into(port).await;
        self.run(&isp_dhcp(ISP_DNS[0])).await;
    }

    /// The line to the ISP, plugged into `port`, carries `down` and `up` megabits a second from now on.
    pub async fn line_carries(&self, port: u32, down: u32, up: u32) {
        self.run(&format!("nsenter --net=/run/netns/isp tc qdisc replace dev eth0 {}\n", shaped(down))).await;
        self.cable_carries(port, up).await;
    }

    /// The cable in `port` carries `megabits` a second away from the box from now on.
    pub async fn cable_carries(&self, port: u32, megabits: u32) {
        self.run(&format!("tc qdisc replace dev wp{port} {}\n", shaped(megabits))).await;
    }

    /// The ISP, as a device on the WAN side of the box that asks it things ([`Self::look_up`]).
    pub fn isp(&self) -> Client {
        Client { name: "isp".into() }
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
}

/// What tc holds an interface to `megabits` a second with.
fn shaped(megabits: u32) -> String {
    format!("root tbf rate {megabits}mbit burst 64kb latency 50ms")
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
