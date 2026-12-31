//! A phone plugged into the box over USB, sharing its mobile internet (#507). A container has no USB, so
//! the HAL is told which interface to take for a phone's: one more veth, to a namespace with a DHCP
//! server and an internet of its own.

use super::{Testbed, lan::Client, upstream::INTERNET};
use crate::certificates::CHECK_HOST;

/// What the phone calls itself: one word, as the HAL is told it in its environment.
pub const PHONE: &str = "Pixel";

/// The phone's own address towards the box: its router and DHCP and DNS server.
const PHONE_ROUTER: &str = "10.137.0.1";

/// Where the phone's leases start.
pub const PHONE_LEASES: &str = "10.137.0.";

/// The interface the box has for the phone while it shares its internet.
const INTERFACE: &str = "usb0";

impl Testbed {
    /// Tells the HAL to take a phone's interface for one. Before the core's first connection, which starts
    /// the HAL.
    pub async fn expects_a_phone(&self) {
        self.hal_env("phone", &[("WRENWAY_HAL_PHONE", format!("{INTERFACE}={PHONE}"))]).await;
    }

    /// Plugs in a phone that shares its mobile internet: a DHCP server, and the same internet the ISP
    /// leads to ([`INTERNET`], port 7 and HTTPS), reached another way.
    pub async fn plug_phone(&self) {
        self.run("ip netns add phone\nnsenter --net=/run/netns/phone ip link set lo up\n").await;
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/phone ip address add {INTERNET}/32 dev lo\n\
             systemd-run --quiet --unit=wrenway-mobile-internet nsenter --net=/run/netns/phone \
               socat TCP-LISTEN:7,bind={INTERNET},reuseaddr,fork \
               'SYSTEM:while read line; do echo \"$line from $SOCAT_PEERADDR\"; done'\n\
             systemd-run --quiet --unit=wrenway-mobile-https nsenter --net=/run/netns/phone \
               socat OPENSSL-LISTEN:443,bind={INTERNET},reuseaddr,fork,cert={}/trusted.pem,verify=0 EXEC:cat\n",
            super::upstream::INTERNET_FILES
        ))
        .await;
        self.shares_its_internet("phone").await;
    }

    /// Plugs `client`, a phone on the home's own network, into the box's USB as well: it shares the
    /// internet it has, the home's own.
    pub async fn plug_phone_that_is_at_home(&self, client: &Client) {
        let name = &client.name;
        self.run(&format!(
            "nsenter --net=/run/netns/{name} sh -ec '\
               echo 1 > /proc/sys/net/ipv4/ip_forward\n\
               nft add table ip share\n\
               nft \"add chain ip share out {{ type nat hook postrouting priority 100; }}\"\n\
               nft add rule ip share out oifname eth0 masquerade'\n"
        ))
        .await;
        self.shares_its_internet(name).await;
    }

    /// The cable from the namespace `phone` to the box, and the DHCP server on it.
    async fn shares_its_internet(&self, phone: &str) {
        self.run(&format!(
            "set -e\n\
             ip link add {INTERFACE} type veth peer name rndis0 netns {phone}\n\
             nsenter --net=/run/netns/{phone} sh -ec '\
               ip address add {PHONE_ROUTER}/24 dev rndis0\n\
               ip link set rndis0 up'\n\
             systemd-run --quiet --collect --unit=wrenway-phone-dhcp nsenter --net=/run/netns/{phone} \
               dnsmasq --keep-in-foreground --user=root --interface=rndis0 --bind-dynamic --no-resolv --no-hosts \
                 --address=/{CHECK_HOST}/{INTERNET} --dhcp-range=10.137.0.100,10.137.0.199,1h \
                 --dhcp-option=option:router,{PHONE_ROUTER} --dhcp-option=option:dns-server,{PHONE_ROUTER} \
                 --dhcp-authoritative --leasefile-ro --pid-file= --log-dhcp\n"
        ))
        .await;
    }

    /// Someone turns the phone's sharing off, or pulls its cable.
    pub async fn unplug_phone(&self) {
        self.run(&format!("systemctl stop wrenway-phone-dhcp\nip link del {INTERFACE}\n")).await;
    }
}
