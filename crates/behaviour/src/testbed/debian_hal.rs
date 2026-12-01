//! The part of the testbed that knows the Debian HAL's OS: what a test does to the box behind the
//! HAL's back (a hand edit of the firewall, a daemon killed or stopped), how the HAL is told to read
//! back sooner, what the box logs, and what the box's LAN bridge is called. Everything else in the
//! suite speaks only the contract, and checks only real traffic and what the HAL observes.
//!
//! A third-party HAL that runs this suite supplies its own version of this file, with the same
//! methods doing the same thing to its own OS: a test only says what happens ("someone flushes the
//! firewall by hand"), never how.

use super::Testbed;

impl Testbed {
    /// Has the HAL read every area back each `seconds`, not each 30 s, so a test of drift doesn't
    /// wait so long. Before the core's first connection, which starts the HAL.
    pub async fn read_back_every(&self, seconds: u64) {
        self.run(&format!(
            "set -e\n\
             mkdir -p /run/systemd/system/wrenway-hal.service.d\n\
             printf '[Service]\\nEnvironment=WRENWAY_HAL_READ_BACK_EVERY={seconds}\\n' \
               > /run/systemd/system/wrenway-hal.service.d/read-back.conf\n\
             systemctl daemon-reload\n"
        ))
        .await;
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
        let found = self.run("journalctl --no-pager --quiet --output=cat --identifier=wrenway-behaviour || true").await;
        found.lines().any(|l| l == line)
    }

    /// The box's hardware address on the LAN: its bridge's.
    pub async fn lan_hardware_address(&self) -> String {
        self.run("cat /sys/class/net/lan/address").await.trim().to_string()
    }
}
