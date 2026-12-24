//! An OpenWrt switch plugged into a port (#209): OpenWrt's switch build in a container of its own,
//! booted as a four-port switch at its first-boot settings, as a factory-fresh one would be.
//!
//! OpenWrt publishes no container of its switch build (the `realtek` target, on MIPS), so the lab
//! makes one of its x86-64 root filesystem (`crates/behaviour/openwrt/Containerfile`, built by the
//! preflight): without the router packages the switch build hasn't got, so it serves no addresses
//! and sends no router advertisements, and with a `board.json` as the switch build's `02_network`
//! writes one: its ports `lan1` to `lan4` in the bridge `switch`, the LAN on it at a fixed
//! 192.168.1.1/24, each port with a hardware address of its own. `lan4` is the far end of the box's
//! cable, and `lan1` to `lan3` lead to cables waiting unplugged in the box's container, for clients
//! ([`Testbed::plug_dhcp_client_into_openwrt`]). Each must exist before OpenWrt boots, so the
//! container waits for them before it runs its init.
//!
//! OpenWrt's router build, as an access point at its factory settings runs it, boots the same way
//! ([`Testbed::plug_openwrt_router`], #316): the same root filesystem kept whole, so its dnsmasq
//! hands out addresses on that LAN.
//!
//! Its web server is reached out of band, as a bench's management cable would: the container's own
//! network (podman's), outside `switch`, its HTTP and HTTPS published on the host's loopback
//! ([`OpenWrtSwitch::http_port`], [`OpenWrtSwitch::https_port`]). What it does on its ports is all
//! that reaches the box.

use std::time::{Duration, Instant};

use super::{Client, KEEP, Testbed, lan::until_forwarding};
use crate::{
    podman::{exec, podman},
    preflight::{RUN_LABEL, prepared},
};

/// The hardware address of its bridge, `switch`, and so of its management on any VLAN.
pub const OPENWRT_HARDWARE: &str = "02:00:00:00:00:31";

/// Its bridge, as the switch build names it.
pub const OPENWRT_BRIDGE: &str = "switch";

/// Its port toward the box.
pub const OPENWRT_UPLINK: u32 = 4;

/// What its first boot makes of it, as the switch build's `02_network` does: a switch's four ports
/// in the bridge `switch`, the LAN on it at a fixed address, the bridge at `hardware_address` and
/// each port's hardware address counted up from it.
fn board(hardware_address: &str) -> String {
    let (prefix, last) = hardware_address.rsplit_once(':').expect("a hardware address");
    let last = u8::from_str_radix(last, 16).expect("a hardware address");
    let port = |n: u8| format!("{prefix}:{:02x}", last + n - 1);
    format!(
        r#"{{
  "model": {{ "id": "example,switch-4", "name": "Example 4-port switch" }},
  "bridge": {{ "name": "switch", "macaddr": "{hardware_address}" }},
  "network": {{
    "lan": {{ "ports": ["lan1", "lan2", "lan3", "lan4"], "protocol": "static", "macaddr": "{hardware_address}" }}
  }},
  "network_device": {{
    "lan1": {{ "macaddr": "{}" }},
    "lan2": {{ "macaddr": "{}" }},
    "lan3": {{ "macaddr": "{}" }},
    "lan4": {{ "macaddr": "{}" }}
  }}
}}"#,
        port(1),
        port(2),
        port(3),
        port(4)
    )
}

/// An OpenWrt switch plugged into one of the box's ports. Dropped, its container is removed.
pub struct OpenWrtSwitch {
    container: String,
    /// What its cables for clients are named after: `ow2` for one on the box's port 2, `ow2x2` for
    /// one behind that one's `lan2`.
    tag: String,
    /// The box's port its cable leads to, through the switches it is behind.
    pub port: u32,
    /// The hardware address of its bridge, and so of its management.
    pub hardware_address: String,
    /// The host's loopback ports its web server, and so its ubus, answers on.
    pub http_port: u16,
    pub https_port: u16,
}

impl OpenWrtSwitch {
    /// Give the container a router build's initial bridge and server settings.
    /// Its dnsmasq takes the fake internet's addresses, which it would hold for private ones.
    /// The radio is a disabled UCI section. Actual association runs in the VM lab.
    pub async fn as_factory_ap(&self) {
        exec(
            &self.container,
            r#"
            set -e
            uci delete network.lan_vlan
            uci set network.switch.name=br-lan
            uci add_list network.switch.ports=lan4
            uci delete network.@device[1]
            uci set network.wan=interface
            uci set network.wan.device=lan2
            uci set network.wan.proto=dhcp
            uci set network.lan.device=br-lan
            uci commit network
            printf '%s\n' 'config wifi-device radio0' ' option type mac80211' \
                'config wifi-iface default_radio0' ' option device radio0' ' option mode ap' \
                ' option ssid OpenWrt' ' option disabled 1' > /etc/config/wireless
            printf '%s\n' 'config dhcp lan' ' option interface lan' 'config dnsmasq' ' option port 53' \
                ' option rebind_protection 0' >/etc/config/dhcp
            printf '%s\n' 'config defaults' ' option forward ACCEPT' >/etc/config/firewall
            ubus call network reload
        "#,
        )
        .await
        .expect("router bridge and disabled radio");
    }

    /// Stand in for a radio on a guest without a wireless driver. The first
    /// veth is the station interface and the fourth is the AP's sole uplink.
    pub async fn attach_station(&self, vlan: u16) {
        exec(
            &self.container,
            &format!(
                r#"
            set -e
            uci set network.radio=device
            uci set network.radio.name=br-ww{vlan}
            uci set network.radio.type=bridge
            uci add_list network.radio.ports=br-lan.{vlan}
            uci add_list network.radio.ports=lan1
            uci set network.station=interface
            uci set network.station.device=br-ww{vlan}
            uci set network.station.proto=none
            uci commit network
            ubus call network reload
        "#
            ),
        )
        .await
        .expect("station bridge");
    }

    /// A hand edit to the live firewall alone, leaving its saved include intact.
    pub async fn remove_guard(&self) {
        exec(&self.container, "nft delete table bridge wrenway").await.expect("remove the guard");
    }

    /// The IPv4 address it holds on its interface `device` now (`switch.99`), if any.
    pub async fn address_on(&self, device: &str) -> Option<String> {
        let out =
            exec(&self.container, &format!("ip -4 -o address show dev {device} 2>/dev/null || true")).await.ok()?;
        let address = out.split_whitespace().skip_while(|w| *w != "inet").nth(1)?;
        address.split('/').next().map(String::from)
    }

    /// Every address it holds now, IPv4 and IPv6, each with its interface (`switch.99`,
    /// `192.168.61.10`; `switch`, `fe80::…`): those on its bridge, the bridge's VLANs and its ports,
    /// not the loopback's or those on the container's own network, out of band.
    pub async fn addresses(&self) -> Vec<(String, String)> {
        let out = exec(&self.container, "ip -o address show").await.unwrap_or_else(|e| panic!("its addresses: {e}"));
        let vlan = format!("{OPENWRT_BRIDGE}.");
        out.lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace().skip(1);
                let device = words.next()?.split('@').next()?;
                let address = words.nth(1)?.split('/').next()?;
                let on_its_ports = device == OPENWRT_BRIDGE || device.starts_with(&vlan) || device.starts_with("lan");
                on_its_ports.then(|| (device.to_string(), address.to_string()))
            })
            .collect()
    }

    /// Whether it finds `name`'s address when it asks itself, as its own programs do.
    pub async fn resolves(&self, name: &str) -> bool {
        exec(&self.container, &format!("nslookup -type=a {name} 127.0.0.1")).await.is_ok()
    }

    /// Its UCI setting `key` (`network.lan.proto`) as it runs, if it has it.
    pub async fn setting(&self, key: &str) -> Option<String> {
        let out = exec(&self.container, &format!("uci -q get {key} || true")).await.ok()?;
        Some(out.trim().to_string()).filter(|v| !v.is_empty())
    }
}

impl Drop for OpenWrtSwitch {
    fn drop(&mut self) {
        // Kept for a look beside the box's, as the box keeps its own.
        if std::thread::panicking() && std::env::var_os(KEEP).is_some_and(|v| v == "1") {
            eprintln!("behaviour: kept the OpenWrt switch {0} ({KEEP}=1): `podman exec -it {0} sh`", self.container);
            return;
        }
        let _ = podman(&["rm", "--force", "--time", "0", &self.container]);
    }
}

impl Testbed {
    /// Plugs an OpenWrt switch at its first-boot settings into `port`, its `lan4` the cable's far
    /// end, its bridge at [`OPENWRT_HARDWARE`], and waits until its ubus answers.
    pub async fn plug_openwrt(&self, port: u32) -> OpenWrtSwitch {
        self.plug_openwrt_at(port, OPENWRT_HARDWARE).await
    }

    /// Plugs an OpenWrt switch as [`Testbed::plug_openwrt`] does, its bridge at `hardware_address`
    /// and its ports counted up from it: another switch beside the first, at the same first-boot
    /// address.
    pub async fn plug_openwrt_at(&self, port: u32, hardware_address: &str) -> OpenWrtSwitch {
        let tag = format!("ow{port}");
        self.boot_openwrt(
            &prepared().openwrt,
            &format!("{}-openwrt{port}", self.container),
            &tag,
            port,
            hardware_address,
            &format!("cable{port}"),
        )
        .await
    }

    /// Plugs an OpenWrt switch into `port` as [`Testbed::plug_openwrt`] does, with the packages
    /// an adopted one gets installed (#214), as the router installs them from OpenWrt's
    /// feed once it is adopted, which the testbed has no internet to reach.
    pub async fn plug_openwrt_with_reader(&self, port: u32) -> OpenWrtSwitch {
        let tag = format!("ow{port}");
        self.boot_openwrt(
            &prepared().openwrt_reader,
            &format!("{}-openwrt{port}", self.container),
            &tag,
            port,
            OPENWRT_HARDWARE,
            &format!("cable{port}"),
        )
        .await
    }

    /// Plugs OpenWrt's router build into `port` as [`Testbed::plug_openwrt`] plugs its switch build
    /// (#316), as an access point at its factory settings, with no radios: the same board and the
    /// same LAN at `192.168.1.1/24`, but its dnsmasq hands out `192.168.1.100` to `192.168.1.249`
    /// there, for twelve hours, as OpenWrt's router build does at its first boot. Its offers come
    /// from [`OPENWRT_HARDWARE`]. Laid out as a switch, the core's driver reads it as one.
    pub async fn plug_openwrt_router(&self, port: u32) -> OpenWrtSwitch {
        let tag = format!("ow{port}");
        self.boot_openwrt(
            &prepared().openwrt_router,
            &format!("{}-openwrt{port}", self.container),
            &tag,
            port,
            OPENWRT_HARDWARE,
            &format!("cable{port}"),
        )
        .await
    }

    /// Plugs an OpenWrt switch at its first-boot settings into `upstream`'s port `lan` (1 to 3), its
    /// `lan4` the cable's far end, its bridge at `hardware_address` and its ports counted up from it
    /// (#221): a chain of switches behind the box's port.
    pub async fn plug_openwrt_behind(
        &self,
        upstream: &OpenWrtSwitch,
        lan: u32,
        hardware_address: &str,
    ) -> OpenWrtSwitch {
        let tag = format!("{}x{lan}", upstream.tag);
        let container = format!("{}-openwrt-{tag}", self.container);
        self.boot_openwrt(
            &prepared().openwrt,
            &container,
            &tag,
            upstream.port,
            hardware_address,
            &cable(&upstream.tag, lan),
        )
        .await
    }

    /// Boots OpenWrt's `image` as a switch in `container`, the cable `uplink` (in the box's
    /// container, its namespace of unplugged cables, or the box's own cable to its port) as its
    /// `lan4`, and its `lan1` to `lan3` cables named after `tag` waiting unplugged in the box's
    /// container.
    async fn boot_openwrt(
        &self,
        image: &str,
        container: &str,
        tag: &str,
        port: u32,
        hardware_address: &str,
        uplink: &str,
    ) -> OpenWrtSwitch {
        let container = container.to_string();
        let run = std::process::id();
        let label = format!("{RUN_LABEL}={run}");
        let board = format!("BOARD={}", board(hardware_address));
        #[rustfmt::skip]
        let create = [
            "create", "--name", &container, "--label", &label, "--hostname", "OpenWrt",
            "--cap-add", "NET_ADMIN,NET_RAW",
            "--publish", "127.0.0.1::80", "--publish", "127.0.0.1::443",
            "--env", &board,
            image,
            "sh", "-c",
            "while [ ! -e /tmp/ports ]; do sleep 0.1; done; printf %s \"$BOARD\" > /etc/board.json; \
             /bin/config_generate > /dev/null; exec /sbin/init",
        ];
        podman(&create).unwrap_or_else(|e| panic!("OpenWrt's container: {e}"));
        let mut switch = OpenWrtSwitch {
            container: container.clone(),
            tag: tag.to_string(),
            port,
            hardware_address: hardware_address.into(),
            http_port: 0,
            https_port: 0,
        };
        podman(&["start", &container]).unwrap_or_else(|e| panic!("OpenWrt's container didn't start: {e}"));
        let pid = |name: &str| {
            podman(&["inspect", "--format", "{{.State.Pid}}", name])
                .unwrap_or_else(|e| panic!("{name}'s process: {e}"))
                .trim()
                .to_string()
        };
        let (box_pid, openwrt_pid) = (pid(&self.lab), pid(&container));
        // The box's cable into it as lan4, and lan1 to lan3's far ends into the box's container,
        // unplugged; from the host, the one place that sees both.
        let mut moves = format!("set -e\nip link set {uplink} netns {openwrt_pid}\n");
        for n in 1..OPENWRT_UPLINK {
            moves.push_str(&format!("ip link add {} type veth peer name lan{n} netns {openwrt_pid}\n", cable(tag, n)));
        }
        unshared(&format!("/proc/{box_pid}/root/run/netns/unplugged"), &moves);
        unshared(
            &format!("/proc/{openwrt_pid}/ns/net"),
            &format!("set -e\nip link set {uplink} name lan{OPENWRT_UPLINK}\nip link set lan{OPENWRT_UPLINK} up\n"),
        );
        exec(&container, "touch /tmp/ports").await.unwrap_or_else(|e| panic!("OpenWrt didn't boot: {e}"));
        switch.http_port = published(&container, 80);
        switch.https_port = published(&container, 443);
        if uplink.starts_with("cable") {
            self.run(&until_forwarding(None, &format!("wp{port}"))).await;
        }
        until_ubus_answers(switch.http_port).await;
        // Wait for netifd to finish bringing up the factory LAN address on switch.1 too: uhttpd
        // can answer on the out-of-band port slightly before switch.1 holds 192.168.1.1.
        let deadline = Instant::now() + Duration::from_secs(30);
        while switch.address_on(&format!("{OPENWRT_BRIDGE}.1")).await.is_none() {
            assert!(Instant::now() < deadline, "OpenWrt's switch.1 got no factory address within 30 s");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        switch
    }

    /// Plugs a client into `switch`'s port `lan` (1 to 3) that gets its address by DHCP, as
    /// [`Testbed::plug_dhcp_client`] plugs one into the box: a device of its own (a namespace named
    /// `name`), no address until it asks for one ([`Testbed::ask_for_address`]).
    pub async fn plug_dhcp_client_into_openwrt(
        &self,
        switch: &OpenWrtSwitch,
        lan: u32,
        name: &str,
        hardware_address: &str,
    ) -> Client {
        let cable = cable(&switch.tag, lan);
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/unplugged ip link set {cable} netns {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set {cable} name eth0\n\
               ip link set eth0 address {hardware_address}\n\
               ip link set eth0 up\n\
               ip link set lo up'\n"
        ))
        .await;
        Client { name: name.into() }
    }

    /// Plugs a client into `switch`'s port `lan` (1 to 3) that sends on `vlan` tagged, as an access
    /// point's management on the Infrastructure VLAN does behind a trunk: its `eth0` the VLAN's
    /// interface on its cable, at `hardware_address`, no address until it asks for one
    /// ([`Testbed::ask_for_address`]).
    pub async fn plug_dhcp_client_into_openwrt_on_vlan(
        &self,
        switch: &OpenWrtSwitch,
        lan: u32,
        name: &str,
        hardware_address: &str,
        vlan: u16,
    ) -> Client {
        let cable = cable(&switch.tag, lan);
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/unplugged ip link set {cable} netns {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set {cable} name wire\n\
               ip link set wire address {hardware_address}\n\
               ip link set wire up\n\
               ip link add link wire name eth0 type vlan id {vlan}\n\
               ip link set eth0 up\n\
               ip link set lo up'\n"
        ))
        .await;
        Client { name: name.into() }
    }
}

/// The cable from port `lan` of the OpenWrt switch tagged `tag`.
fn cable(tag: &str, lan: u32) -> String {
    format!("{tag}c{lan}")
}

/// Runs `script` in the network namespace at `namespace`, from the host, in podman's user
/// namespace: where a rootless container's namespaces all are.
fn unshared(namespace: &str, script: &str) {
    let net = format!("--net={namespace}");
    podman(&["unshare", "nsenter", &net, "sh", "-c", script]).unwrap_or_else(|e| panic!("OpenWrt's ports: {e}"));
}

/// Waits, up to 60 seconds, until its ubus answers on the host's loopback at `port`.
async fn until_ubus_answers(port: u16) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"list","params":[]}"#;
        let request = format!("POST /ubus HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        let answer = async {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
            stream.write_all(request.as_bytes()).await.ok()?;
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).await.ok()?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        };
        if tokio::time::timeout(Duration::from_secs(2), answer)
            .await
            .ok()
            .flatten()
            .is_some_and(|a| a.contains("jsonrpc"))
        {
            return;
        }
        assert!(Instant::now() < deadline, "OpenWrt's ubus didn't answer within 60 s");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// The host's loopback port the container's port `port` is published on.
fn published(container: &str, port: u16) -> u16 {
    let published =
        podman(&["port", container, &format!("{port}/tcp")]).unwrap_or_else(|e| panic!("its port {port}: {e}"));
    published
        .trim()
        .rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("its port {port}: {published}"))
}
