//! The part of the testbed that knows the Debian HAL's OS: where its program goes in the box and how
//! the box boots, its unit (restarted, or killed as a crash would), what a test does to the box
//! behind the HAL's back (a hand edit of the firewall, a daemon killed or stopped), how the HAL is
//! told to read back sooner, what the box logs, what its OS leaves as a failing test's evidence, and
//! what the box's LAN bridge is called. Everything else in the
//! suite speaks only the contract, and checks only real traffic and what the HAL observes.
//!
//! A third-party HAL that runs this suite supplies its own version of this file, with the same
//! methods doing the same thing to its own OS: a test only says what happens ("someone flushes the
//! firewall by hand"), never how.

use std::time::{Duration, Instant};

use wrenway_hal::{PluginState, varlink::Endpoint};
use wrenway_plugin::{Client, Configuration, Info};

use super::{EVIDENCE, PORTS, Testbed, plugin_socket_dir};
use crate::podman::{exec, podman};

/// Where the HAL's program goes in the box, as the image installs it, which its unit starts.
pub(super) const HAL_PROGRAM: &str = "/usr/libexec/wrenway/wrenway-debian-hal";

/// Where its mDNS responder goes, as the image installs it, which the responder's unit starts.
pub(super) const MDNS_PROGRAM: &str = "/usr/libexec/wrenway/wrenway-mdns";

/// Where its program for the plugins goes, as the image installs it.
pub(super) const PLUGINS_PROGRAM: &str = "/usr/libexec/wrenway/wrenway-plugins";

/// The folder [`Testbed::hold_on_to_plugins`] holds.
const HELD: &str = "/var/lib/wrenway-plugins/held";

/// Where the plugins' sockets are.
pub(super) const PLUGIN_SOCKETS: &str = "/run/wrenway-plugins";

/// Where the core keeps what it downloads: its own user's alone.
const DOWNLOADS: &str = "/var/cache/wrenway";

/// The box's init, which the container runs: systemd, as on the appliance.
pub(super) const INIT: &str = "/sbin/init";

/// Waits until systemd has booted `container`, failing fast if the container already exited.
pub(super) async fn wait_booted(container: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let state = exec(container, "systemctl is-system-running --wait || true").await;
        match state.as_deref().map(str::trim) {
            Ok("running" | "degraded") => return Ok(()),
            Err(e) if e.contains("container state improper") => return Err(e.to_string()),
            _ if Instant::now() > deadline => return Err(format!("{state:?}")),
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

impl Testbed {
    /// Simulate a missing firewall tool in this test's container. The clock still works.
    pub async fn firewall_tool_available(&self, available: bool) {
        self.run(if available { "mv /usr/sbin/nft.off /usr/sbin/nft" } else { "mv /usr/sbin/nft /usr/sbin/nft.off" })
            .await;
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

    /// What the box's OS leaves as a failing test's evidence, as a script run in `EVIDENCE`: the
    /// journal, the units, the firewall, the shaping, networkd's state and files, the resolver's
    /// forwarders and local data, the DHCP server's leases, and the HAL's runtime files.
    pub(super) fn os_evidence() -> String {
        let ports = PORTS.map(|n| format!("wp{n}")).join(" ");
        format!(
            "cd {EVIDENCE}\n\
             journalctl --namespace='*' -b --no-pager -o short-precise > journal.txt 2>&1\n\
             systemctl list-units --all --no-pager > units.txt 2>&1\n\
             nft -j list ruleset > box.nft.json 2>&1\n\
             tc -j -s qdisc show > box.tc-qdisc.json 2>&1\n\
             for p in {ports} lan; do\n\
               tc -j -s class show dev $p > box.tc-class.$p.json 2>&1\n\
               tc -j filter show dev $p > box.tc-filter.$p.json 2>&1\n\
             done\n\
             networkctl --json=short status > box.networkd.json 2>&1\n\
             cp -r /run/systemd/network networkd 2>/dev/null || true\n\
             unbound-control -c /run/wrenway-hal/unbound.conf forward > unbound-forward.txt 2>&1\n\
             unbound-control -c /run/wrenway-hal/unbound.conf list_local_data > unbound-local-data.txt 2>&1\n\
             unbound-control -c /run/wrenway-hal/unbound.conf view_list_local_data captive > unbound-captive.txt 2>&1\n\
             cp /var/lib/misc/dnsmasq.leases . 2>/dev/null || true\n\
             cp -r /run/wrenway-hal hal-run 2>/dev/null || true\n\
             ls -lR /var/lib/wrenway-plugins /var/lib/private > plugins.txt 2>&1 || true\n"
        )
    }

    /// The core's download `file`, as it leaves one for the HAL: in a directory that only the core's
    /// own user may look into. Gives the path the core names it by.
    pub async fn download(&self, name: &str, file: &[u8]) -> String {
        let here = tempfile::NamedTempFile::new().expect("a file for the download");
        std::fs::write(here.path(), file).expect("the download");
        let to = format!("{DOWNLOADS}/{name}.wrenway-plugin");
        self.run(&format!("install -d -m 0700 -o 4242 -g 4242 {DOWNLOADS}")).await;
        podman(&["cp", &here.path().to_string_lossy(), &format!("{}:{to}", self.container)]).expect("podman cp");
        self.run(&format!("chown 4242:4242 {to} && chmod 0600 {to}")).await;
        to
    }

    /// The core's end of a plugin the HAL told of, run with `configuration`.
    pub fn plugin(&self, state: &PluginState, configuration: Configuration) -> Client {
        let version = state.running.clone().expect("a version runs");
        let endpoint: Endpoint = state.endpoint.as_deref().expect("it has a socket").parse().expect("an endpoint");
        let Endpoint::Unix(path) = endpoint else { panic!("{endpoint} is no Unix socket") };
        let here = plugin_socket_dir(&self.container).join(path.strip_prefix(PLUGIN_SOCKETS).expect("in its place"));
        Client::new(Endpoint::Unix(here), Info { id: state.id.clone(), version }, configuration)
    }

    /// Kills the plugin `id`, as a crash would.
    pub async fn crash_plugin(&self, id: &str) {
        self.run(&format!("systemctl kill --signal=KILL wrenway-plugin@{id}.service")).await;
    }

    /// Something writes over `version` of the plugin `id` on the box's disk, behind the HAL's back.
    pub async fn damage_plugin(&self, id: &str, version: &str) {
        self.run(&format!("printf 'something else' > /var/lib/wrenway-plugins/{id}/{version}/root/version")).await;
    }

    /// Makes a folder in the plugins' store that can't be deleted, until [`Testbed::let_go_of_plugins`]:
    /// something is mounted there.
    pub async fn hold_on_to_plugins(&self) {
        self.run(&format!("mkdir -p {HELD} && mount -t tmpfs held {HELD}")).await;
    }

    pub async fn let_go_of_plugins(&self) {
        self.run(&format!("umount {HELD}")).await;
    }

    /// Unpacking a plugin, checking or erasing one takes 20 seconds more from now on, as on a slow disk.
    pub async fn takes_long_over_plugins(&self) {
        self.run(
            "mkdir -p /run/systemd/system/wrenway-plugins.service.d\n\
             printf '[Service]\\nExecStartPre=/usr/bin/sleep 20\\n' \
               > /run/systemd/system/wrenway-plugins.service.d/slow.conf\n\
             systemctl daemon-reload\n",
        )
        .await;
    }

    /// Whether anything of the plugin `id` is left on the box: its files, or what it kept.
    pub async fn keeps_plugin(&self, id: &str) -> bool {
        let places =
            ["wrenway-plugins/", "wrenway-plugin-", "private/wrenway-plugin-"].map(|at| format!("/var/lib/{at}{id}"));
        !self.run(&format!("ls -d {} 2>/dev/null || true", places.join(" "))).await.is_empty()
    }

    /// Whether anything of any plugin is.
    pub async fn keeps_plugins(&self) -> bool {
        !self
            .run("ls -d /var/lib/wrenway-plugin* /var/lib/private/wrenway-plugin* 2>/dev/null || true")
            .await
            .is_empty()
    }
    /// Writes a systemd drop-in setting `vars` on `wrenway-hal.service` before the core's first
    /// connection starts the HAL.
    async fn hal_env(&self, name: &str, vars: &[(&str, String)]) {
        let mut lines = String::from("[Service]\\n");
        for (key, value) in vars {
            lines.push_str(&format!("Environment={key}={value}\\n"));
        }
        self.run(&format!(
            "set -e\n\
             mkdir -p /run/systemd/system/wrenway-hal.service.d\n\
             printf '{lines}' > /run/systemd/system/wrenway-hal.service.d/{name}.conf\n\
             systemctl daemon-reload\n"
        ))
        .await;
    }

    /// Has the HAL read every area back each `seconds`, not each 30 s, so a test of drift doesn't
    /// wait so long. Before the core's first connection, which starts the HAL.
    pub async fn read_back_every(&self, seconds: u64) {
        self.hal_env("read-back", &[("WRENWAY_HAL_READ_BACK_EVERY", seconds.to_string())]).await;
    }

    /// Shortens the HAL's presence timings (LAN neighbour reachable time in ms and offline grace
    /// period in seconds) so presence tests don't wait a full minute. Before the HAL starts.
    pub async fn presence_timing(&self, reachable_ms: u32, grace_seconds: u64) {
        self.hal_env(
            "presence",
            &[
                ("WRENWAY_HAL_REACHABLE_MS", reachable_ms.to_string()),
                ("WRENWAY_HAL_PRESENCE_GRACE", grace_seconds.to_string()),
            ],
        )
        .await;
    }

    /// Shortens the HAL's internet check intervals (passing and failing, in seconds) so upstream
    /// observation tests don't wait 30 s between checks. Before the HAL starts.
    pub async fn internet_check_every(&self, passing_seconds: u64, failing_seconds: u64) {
        self.hal_env(
            "internet-check",
            &[
                ("WRENWAY_HAL_INTERNET_PASSING_EVERY", passing_seconds.to_string()),
                ("WRENWAY_HAL_INTERNET_FAILING_EVERY", failing_seconds.to_string()),
            ],
        )
        .await;
    }

    /// Has the HAL's DHCP server advertise T1 renewal and T2 rebinding times (in seconds) so tests
    /// exercising real `systemd-networkd` renewal/rebinding don't wait minutes. Before the HAL starts.
    pub async fn dhcp_t1_t2(&self, t1_seconds: u32, t2_seconds: u32) {
        self.hal_env(
            "dhcp-t1-t2",
            &[("WRENWAY_HAL_DHCP_T1", t1_seconds.to_string()), ("WRENWAY_HAL_DHCP_T2", t2_seconds.to_string())],
        )
        .await;
    }

    /// Someone takes the VLAN `vlan` off `port` by hand, behind the HAL's back, as a trunk's is.
    pub async fn take_vlan_off_by_hand(&self, port: u32, vlan: u16) {
        self.run(&format!("bridge vlan del dev wp{port} vid {vlan}")).await;
    }

    /// Someone flushes the whole firewall by hand, behind the HAL's back: `nft flush ruleset`.
    pub async fn flush_firewall_by_hand(&self) {
        self.run("nft flush ruleset").await;
    }

    /// Someone empties the HAL's set of the groups whose internet is off, behind its back.
    pub async fn internet_back_on_by_hand(&self) {
        self.run("nft flush set inet wrenway internet_off").await;
    }

    /// Someone adds a routing rule by hand, behind the HAL's back, ahead of the HAL's own: to a table
    /// whose default route is a black hole, so the box routes nothing more to the internet.
    pub async fn black_hole_rule_by_hand(&self) {
        self.run(
            "set -e\n\
             ip route add blackhole default table 250\n\
             ip rule add priority 900 lookup 250\n",
        )
        .await;
    }

    /// Someone puts a networkd file of their own in networkd's runtime directory, behind the HAL's
    /// back, ahead of the HAL's: it takes port `port` out of the bridge. networkd reads it at once.
    pub async fn port_out_of_the_bridge_by_hand(&self, port: u32) {
        self.run(&format!(
            "set -e\n\
             printf '[Match]\\nName=wp{port}\\n\\n[Network]\\nLinkLocalAddressing=no\\n' \
               > /run/systemd/network/05-by-hand.network\n\
             networkctl reload\n\
             networkctl reconfigure wp{port}\n"
        ))
        .await;
    }

    /// Someone stops the DHCP server by hand, behind the HAL's back.
    pub async fn stop_dhcp_server_by_hand(&self) {
        self.run("systemctl stop wrenway-dnsmasq.service").await;
    }

    /// Someone points the resolver at `dns` by hand, behind the HAL's back, over its control socket.
    pub async fn forward_by_hand(&self, dns: &str) {
        self.run(&format!("unbound-control -c /run/wrenway-hal/unbound.conf forward {dns}")).await;
    }

    /// Someone edits the resolver's file by hand, behind the HAL's back, to forward to `dns`, and
    /// restarts it on it.
    pub async fn forward_in_resolver_file_by_hand(&self, dns: &str) {
        self.run(&format!(
            "set -e\n\
             sed -i 's/forward-addr: .*/forward-addr: {dns}/' /run/wrenway-hal/unbound.conf\n\
             systemctl restart unbound.service\n"
        ))
        .await;
    }

    /// Someone deletes every qdisc the rate limits shape with, by hand, behind the HAL's back.
    pub async fn unshape_by_hand(&self) {
        self.run("for dev in lan wp1 wp2 wp3; do tc qdisc del dev $dev root 2>/dev/null || true; done").await;
    }

    /// Kills the resolver, as a crash would.
    pub async fn crash_resolver(&self) {
        self.run("systemctl kill --signal=KILL unbound.service").await;
    }

    /// Someone stops the RADIUS server by hand, behind the HAL's back.
    pub async fn stop_radius_server_by_hand(&self) {
        self.run("systemctl stop freeradius.service").await;
    }

    /// Kills the DHCP server, as a crash would.
    pub async fn crash_dhcp_server(&self) {
        self.run("systemctl kill --signal=KILL wrenway-dnsmasq.service").await;
    }

    /// Something on the box logs `line`, as any daemon does: into the journal, on `/var`.
    pub async fn log_on_the_box(&self, line: &str) {
        self.run(&format!("echo '{line}' | systemd-cat --identifier=wrenway-behaviour\njournalctl --sync\n")).await;
    }

    /// Whether the box's logs still hold `line` ([`Testbed::log_on_the_box`]).
    pub async fn logs_hold(&self, line: &str) -> bool {
        self.journal_holds("", line).await
    }

    /// Whether the plugins' own journal holds `line`, logged there as [`Testbed::log_on_the_box`] does.
    pub async fn plugins_logs_hold(&self, line: &str) -> bool {
        self.journal_holds("--namespace=wrenway-plugins", line).await
    }

    async fn journal_holds(&self, which: &str, line: &str) -> bool {
        let found = self
            .run(&format!(
                "journalctl {which} --sync || true\n\
                 journalctl {which} --no-pager --quiet --output=cat --identifier=wrenway-behaviour || true"
            ))
            .await;
        found.lines().any(|l| l == line)
    }

    /// The box's hardware address on the LAN: its bridge's.
    pub async fn lan_hardware_address(&self) -> String {
        self.run("cat /sys/class/net/lan/address").await.trim().to_string()
    }

    /// Every hardware address of the box's own: each of its interfaces', its ports' and the bridge's
    /// among them.
    pub async fn box_hardware_addresses(&self) -> Vec<String> {
        let listed = self.run("cat /sys/class/net/*/address").await;
        listed.lines().map(str::trim).filter(|a| !a.is_empty() && *a != "00:00:00:00:00:00").map(String::from).collect()
    }
}
