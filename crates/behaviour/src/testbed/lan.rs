//! What is plugged into the box's ports on the LAN side: clients with a fixed address or asking by
//! DHCP, unmanaged switches with clients behind them, another router, and a port's NIC pulled out
//! and plugged back in.

use super::{TESTBED, Testbed, UDHCPC_SCRIPT};

/// Another router, such as an old one left on the LAN side: its own address, which it names the
/// router in the offers its DHCP server makes, from `192.0.2.100` up.
pub const FOREIGN_ROUTER: &str = "192.0.2.1";

/// The foreign router's hardware address.
pub const FOREIGN_ROUTER_HARDWARE: &str = "02:00:00:00:01:01";

/// An access point at its factory settings, as OpenWrt's: its own address, which it names the
/// router in the offers its DHCP server makes, from `192.168.1.100` up, in private space (#318).
pub const FACTORY_ROUTER: &str = "192.168.1.1";

/// The leases the foreign router's DHCP server has handed out, inside the container.
pub(super) const FOREIGN_LEASES: &str = "/run/wrenway-testbed/old-router.leases";

impl Testbed {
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
    /// [`Testbed::plug_dhcp_client_that_follows_its_link`], or since it started to keep its lease
    /// ([`Testbed::keep_lease`]).
    pub async fn link_drops(&self, client: &Client) -> usize {
        self.run(&format!("cat {TESTBED}/{}.drops 2> /dev/null || true\n", client.name)).await.lines().count()
    }

    /// `client` asks for an address by DHCP and keeps it, as most devices do: busybox's `udhcpc`
    /// runs on, renews its lease halfway through it, and asks again from scratch when the DHCP
    /// server tells it no. [`Testbed::lease`] is the lease it holds now, [`Testbed::renew`] has it
    /// renew at once, as when its renewal time comes, and [`Testbed::link_drops`] says how often its
    /// link went down meanwhile.
    ///
    /// When three discovers go unanswered, as while a box busy beside a whole suite starts serving, it
    /// asks again 3 seconds later (`-A 3`), not busybox's 20, which would outlast a test's wait.
    pub async fn keep_lease(&self, client: &Client) {
        let name = &client.name;
        self.run(&format!(
            "set -e\n\
             cat > {TESTBED}/lease-{name} <<'EOF'\n\
             #!/bin/sh\n\
             {UDHCPC_SCRIPT} \"$@\"\n\
             case \"$1\" in bound|renew) echo \"$ip $lease\" >> {TESTBED}/{name}.leases ;; esac\n\
             EOF\n\
             chmod +x {TESTBED}/lease-{name}\n\
             systemd-run --quiet --unit=wrenway-testbed-lease-{name} \
               nsenter --net=/run/netns/{name} busybox udhcpc -i eth0 -f -A 3 -x hostname:{name} -s {TESTBED}/lease-{name}\n\
             {}",
            watch_link(name, "eth0", &format!("{TESTBED}/{name}.drops"))
        ))
        .await;
    }

    /// `client` asks for an address by DHCP and keeps it with systemd-networkd's DHCP client, as a
    /// Linux computer does (trixie's networkd): a networkd of its own in `client`'s namespace, which
    /// sees only its own file, managing `eth0` with DHCPv4 alone, and never reaches the system bus,
    /// where the box's networkd is. It renews halfway through its lease on a socket bound to its own
    /// address, which no broadcast reaches, rebinds at seven eighths on a raw one, and heeds a
    /// refusal only from the server its lease came from. [`Testbed::address`] is its address now.
    pub async fn keep_lease_with_networkd(&self, client: &Client) {
        let name = &client.name;
        let files = format!("{TESTBED}/networkd-{name}");
        let caps = "+net_admin,+net_raw,+net_bind_service";
        self.run(&format!(
            "set -e\n\
             mkdir -p {files} /run/systemd/netif /run/systemd/network /run/dbus\n\
             printf '[Match]\\nName=eth0\\n[Network]\\nDHCP=ipv4\\nLinkLocalAddressing=no\\nIPv6AcceptRA=no\\n\
               [DHCPv4]\\nHostname={name}\\n' > {files}/50-eth0.network\n\
             cat > {files}.sh <<'EOF'\n\
             set -e\n\
             for d in /run/systemd/netif /etc/systemd/network /usr/lib/systemd/network /run/dbus; do\n\
               mount -t tmpfs -o mode=0755 tmpfs $d\n\
             done\n\
             chown systemd-network:systemd-network /run/systemd/netif\n\
             mount --bind {files} /run/systemd/network\n\
             exec nsenter --net=/run/netns/{name} setpriv --reuid=systemd-network --regid=systemd-network \
               --init-groups --inh-caps={caps} --ambient-caps={caps} \
               env SYSTEMD_LOG_LEVEL=debug /usr/lib/systemd/systemd-networkd\n\
             EOF\n\
             systemd-run --quiet --unit=wrenway-testbed-networkd-{name} \
               unshare --mount --propagation private sh {files}.sh\n"
        ))
        .await;
    }

    /// The lease `client` holds now, as it keeps it ([`Testbed::keep_lease`]): its address, and how
    /// many seconds the lease lasts.
    pub async fn lease(&self, client: &Client) -> Option<(String, u32)> {
        let out = self.run(&format!("tail -n 1 {TESTBED}/{}.leases 2> /dev/null || true\n", client.name)).await;
        let (address, seconds) = out.trim().split_once(' ')?;
        Some((address.to_string(), seconds.parse().ok()?))
    }

    /// `client`, keeping its lease ([`Testbed::keep_lease`]), renews it now, as it does halfway
    /// through it: it asks the DHCP server that gave it to let it keep its address.
    pub async fn renew(&self, client: &Client) {
        self.run(&format!("systemctl kill --signal=SIGUSR1 wrenway-testbed-lease-{}\n", client.name)).await;
    }

    /// Starts counting how often the cable from `switch` to the box loses its link, at the switch's
    /// end ([`Testbed::uplink_drops`]).
    pub async fn watch_uplink(&self, switch: &Switch) {
        let Switch { name, port } = switch;
        self.run(&watch_link(name, &format!("cable{port}"), &format!("{TESTBED}/{name}.drops"))).await;
    }

    /// How often the cable from `switch` to the box lost its link since [`Testbed::watch_uplink`].
    pub async fn uplink_drops(&self, switch: &Switch) -> usize {
        self.run(&format!("cat {TESTBED}/{}.drops 2> /dev/null || true\n", switch.name)).await.lines().count()
    }

    /// `client` asks for an address by DHCP (busybox's `udhcpc`), giving its name as its host name,
    /// and takes the one it gets, with the router it names: that address, or `None` when no DHCP server answered within nine
    /// seconds. (Before it offers an address for the first time, dnsmasq pings it and waits three
    /// seconds for an answer.) It doesn't release the lease.
    pub async fn ask_for_address(&self, client: &Client) -> Option<String> {
        self.ask_for_address_with(client, "").await
    }

    /// The same, but sending `vendor_class` as its DHCP vendor class (option 60) in place of busybox's
    /// own (`udhcp <version>`), as another system's client does, such as Windows' `MSFT 5.0` (#224).
    /// `vendor_class` has no single quote in it.
    pub async fn ask_for_address_as(&self, client: &Client, vendor_class: &str) -> Option<String> {
        self.ask_for_address_with(client, &format!("-V '{vendor_class}'")).await
    }

    async fn ask_for_address_with(&self, client: &Client, options: &str) -> Option<String> {
        let name = &client.name;
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{name} busybox udhcpc -i eth0 -f -q -n -t 3 -T 3 \
                   -x hostname:{name} {options} -s {UDHCPC_SCRIPT} || true\n"
            ))
            .await;
        out.lines().find_map(|line| line.strip_prefix("leased ")).map(String::from)
    }

    /// Plugs a managed switch into `port` that the box can't reach (#207), as one still set up for
    /// someone else's network: a namespace of its own (`name`), its management `hardware_address` on
    /// `eth0`, up, with no address, and saying nothing on the LAN untagged, IPv6 off as in
    /// [`Testbed::plug_switch`]. It says only what [`Testbed::speak_lldp`] and
    /// [`Testbed::keep_asking_on_vlan`] have it say. `name` has at most 12 characters.
    pub async fn plug_unreachable_switch(&self, port: u32, name: &str, hardware_address: &str) -> Client {
        self.run(&format!(
            "set -e\n\
             ip netns add {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               echo 1 > /proc/sys/net/ipv6/conf/all/disable_ipv6\n\
               echo 1 > /proc/sys/net/ipv6/conf/default/disable_ipv6'\n\
             nsenter --net=/run/netns/unplugged ip link set cable{port} netns {name}\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link set cable{port} name eth0\n\
               ip link set eth0 address {hardware_address}\n\
               ip link set eth0 multicast off\n\
               ip link set eth0 up'\n\
             {}",
            until_forwarding(None, &format!("wp{port}"))
        ))
        .await;
        Client { name: name.into() }
    }

    /// `client` ([`Testbed::plug_unreachable_switch`]) speaks LLDP, every two seconds, untagged, to
    /// the nearest bridges, as a switch does every thirty: its chassis ID its hardware address, its
    /// port ID `10` (locally assigned), a time to live of 120 seconds, `system_name` and the enabled
    /// `capabilities` when given, and 802.3's MAC/PHY, as a GS1900 not at its factory settings was
    /// heard sending it.
    pub async fn speak_lldp(
        &self,
        client: &Client,
        hardware_address: &str,
        system_name: Option<&str>,
        capabilities: Option<&[wrenway_hal::LldpCapability]>,
    ) {
        let frame = lldp_frame(hardware_address, system_name, capabilities);
        let octal: String = frame.iter().map(|b| format!("\\{b:03o}")).collect();
        let name = &client.name;
        self.run(&format!(
            "set -e\n\
             printf '{octal}' > {TESTBED}/lldp-{name}\n\
             systemd-run --quiet --unit=wrenway-testbed-lldp-{name} \
               nsenter --net=/run/netns/{name} sh -c \
               'while :; do socat -u OPEN:{TESTBED}/lldp-{name} INTERFACE:eth0; sleep 2; done'\n"
        ))
        .await;
    }

    /// `client`, which has `hardware_address`, says it is an IPv6 router, as an OpenWrt router at its
    /// factory settings does: a router advertisement every second, untagged, from its link-local
    /// address to every node (`ff02::1`), with nothing else in it.
    pub async fn advertise_ipv6_router(&self, client: &Client, hardware_address: &str) {
        let octal: String = router_advertisement(hardware_address).iter().map(|b| format!("\\{b:03o}")).collect();
        let name = &client.name;
        self.run(&format!(
            "set -e\n\
             printf '{octal}' > {TESTBED}/ra-{name}\n\
             systemd-run --quiet --unit=wrenway-testbed-ra-{name} \
               nsenter --net=/run/netns/{name} sh -c \
               'while :; do socat -u OPEN:{TESTBED}/ra-{name} INTERFACE:eth0; sleep 1; done'\n"
        ))
        .await;
    }

    /// `client` ([`Testbed::plug_unreachable_switch`]) asks for an address by DHCP on `vlan`, tagged,
    /// again and again, as a switch whose management is on that VLAN does: from `eth0.<vlan>`, which
    /// has its hardware address. Nothing answers where the box's port doesn't carry `vlan`.
    pub async fn keep_asking_on_vlan(&self, client: &Client, vlan: u16) {
        let name = &client.name;
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/{name} sh -ec '\
               ip link add link eth0 name eth0.{vlan} type vlan id {vlan}\n\
               ip link set eth0.{vlan} up'\n\
             systemd-run --quiet --unit=wrenway-testbed-tagged-{name} \
               nsenter --net=/run/netns/{name} sh -c \
               'while :; do busybox udhcpc -i eth0.{vlan} -f -q -n -t 2 -T 2 -s /bin/true; done'\n"
        ))
        .await;
    }

    /// `client` leaves the network, as a phone that walks out of an access point's range: its
    /// cable stays in, but nothing answers at its address any more.
    pub async fn leave(&self, client: &Client) {
        self.run(&format!("nsenter --net=/run/netns/{} ip address flush dev eth0\n", client.name)).await;
    }

    /// `client`'s cable is pulled out: its link goes down, and the box's port loses its carrier.
    pub async fn unplug(&self, client: &Client) {
        self.run(&format!("nsenter --net=/run/netns/{} ip link set eth0 down\n", client.name)).await;
    }

    /// `client`, plugged straight into a trunk port, moves its management onto `vlan`, tagged, as an
    /// access point told to does: its address on the LAN untagged goes, and it asks for one by DHCP
    /// from `eth0.<vlan>`, which has its hardware address. The address it got, if any.
    pub async fn tag_management(&self, client: &Client, vlan: u16) -> Option<String> {
        let name = &client.name;
        let out = self
            .run(&format!(
                "nsenter --net=/run/netns/{name} sh -ec '\
                   ip -4 address flush dev eth0\n\
                   ip link add link eth0 name eth0.{vlan} type vlan id {vlan}\n\
                   ip link set eth0.{vlan} up'\n\
                 nsenter --net=/run/netns/{name} busybox udhcpc -i eth0.{vlan} -f -q -n -t 3 -T 3 \
                   -x hostname:{name} -s {UDHCPC_SCRIPT} || true\n"
            ))
            .await;
        out.lines().find_map(|line| line.strip_prefix("leased ")).map(String::from)
    }

    /// A device of its own, a network namespace named `name`, plugged into `port`, with
    /// `hardware_address` on `eth0`, up, and no address yet.
    pub(super) async fn plug_device(&self, port: u32, name: &str, hardware_address: &str) -> Client {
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

    /// Plugs a VLAN-aware switch into `port`, as the owner sets a reported one up by hand: a
    /// namespace of its own (`switchN`) holding a bridge that filters by VLAN, whose cable to the box
    /// is a trunk carrying the LAN untagged (VLAN 1) and each of `vlans` tagged. Clients are plugged
    /// into its access ports, each of one VLAN ([`Testbed::plug_dhcp_client_on_vlan`],
    /// [`Testbed::plug_client_on_vlan`]), untagged, and the switch tags their frames on the trunk; or
    /// into VLAN 1, as into any switch ([`Testbed::plug_client_into`]). It says nothing itself, as
    /// [`Testbed::plug_switch`]'s doesn't.
    pub async fn plug_vlan_switch(&self, port: u32, vlans: &[u16]) -> Switch {
        let switch = self.plug_switch(port).await;
        let tagged: String = vlans.iter().map(|vlan| format!("bridge vlan add dev cable{port} vid {vlan}\n")).collect();
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/{} sh -ec '\
               ip link set br0 type bridge vlan_filtering 1\n\
               {tagged}'\n",
            switch.name
        ))
        .await;
        switch
    }

    /// Plugs a client into an access port of `vlan` on `switch` ([`Testbed::plug_vlan_switch`]),
    /// that gets its address by DHCP: no address until it asks for one ([`Testbed::ask_for_address`]).
    /// The client sends untagged; the switch tags its frames with `vlan` towards the box. `name` has
    /// at most 12 characters.
    pub async fn plug_dhcp_client_on_vlan(
        &self,
        switch: &Switch,
        name: &str,
        hardware_address: &str,
        vlan: u16,
    ) -> Client {
        let client = self.plug_dhcp_client_into(switch, name, hardware_address).await;
        self.on_vlan(switch, name, vlan).await;
        client
    }

    /// Plugs a client into an access port of `vlan` on `switch`, at the fixed `address` (with its
    /// prefix), routing through `router`, as [`Testbed::plug_client_into`] plugs one into VLAN 1.
    /// `name` has at most 12 characters.
    pub async fn plug_client_on_vlan(
        &self,
        switch: &Switch,
        name: &str,
        hardware_address: &str,
        address: &str,
        router: &str,
        vlan: u16,
    ) -> Client {
        let client = self.plug_client_into(switch, name, hardware_address, address, router).await;
        self.on_vlan(switch, name, vlan).await;
        client
    }

    /// Moves `client`, plugged into VLAN 1 of `switch` ([`Testbed::plug_dhcp_client_into`]), onto
    /// `vlan`, as the owner moves a switch's management onto a VLAN: its port becomes an access port
    /// of `vlan`, so its frames go in `vlan` alone from now on, which the switch tags towards the box.
    pub async fn move_to_vlan(&self, switch: &Switch, client: &Client, vlan: u16) {
        self.on_vlan(switch, &client.name, vlan).await;
    }

    /// Moves `client`, on an access port of `vlan` of `switch`, back onto VLAN 1, untagged towards the
    /// box: as a device roams from an access point that puts it on its group's VLAN to one that
    /// bridges its Wi-Fi onto the LAN untagged.
    pub async fn move_off_vlan(&self, switch: &Switch, client: &Client, vlan: u16) {
        self.run(&format!(
            "nsenter --net=/run/netns/{} sh -ec '\
               bridge vlan add dev sw-{name} vid 1 pvid untagged\n\
               bridge vlan del dev sw-{name} vid {vlan}'\n",
            switch.name,
            name = client.name,
        ))
        .await;
    }

    /// Makes the switch port `name`'s client is on an access port of `vlan`: its untagged frames go
    /// in `vlan`, and leave nothing of VLAN 1.
    async fn on_vlan(&self, switch: &Switch, name: &str, vlan: u16) {
        self.run(&format!(
            "nsenter --net=/run/netns/{} sh -ec '\
               bridge vlan add dev sw-{name} vid {vlan} pvid untagged\n\
               bridge vlan del dev sw-{name} vid 1'\n",
            switch.name
        ))
        .await;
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
        self.record_answers(port, &format!("switch{port}"), &format!("cable{port}")).await;
    }

    async fn record_answers(&self, port: u32, namespace: &str, interface: &str) {
        self.record(&format!("answers-{port}"), namespace, interface, "udp src port 67").await;
    }

    /// Starts recording what comes in on `interface` in the namespace `namespace` that `filter`
    /// (tcpdump's) lets through, by a unit of its own, into a file of its own, so a recording of the
    /// same can start again once read ([`read_recording`]): the host's AppArmor profile for tcpdump
    /// confines the container's too, so tcpdump takes no signal from the container's systemd, and a
    /// recording stopped goes on writing to its file.
    async fn record(&self, what: &str, namespace: &str, interface: &str, filter: &str) {
        self.run(&format!(
            "set -e\n\
             mkdir -p {TESTBED}\n\
             unit=wrenway-{what}-$(date +%s%N)\n\
             echo $unit > {TESTBED}/{what}.unit\n\
             systemd-run --quiet --unit=$unit nsenter --net=/run/netns/{namespace} \
               tcpdump -Z root -U -n -Q in -i {interface} -w {TESTBED}/$unit.pcap '{filter}'\n\
             for i in $(seq 50); do \
               journalctl -q -o cat -u $unit | grep -q 'listening on' && exit 0; sleep 0.1; \
             done\n\
             echo the recording never started; exit 1\n"
        ))
        .await;
    }

    /// Starts recording every DHCP answer (a datagram from port 67) and every IPv6 router
    /// advertisement that reaches `client`, from the box or from anyone else.
    /// [`Self::what_reached`] says what it recorded.
    pub async fn record_what_reaches(&self, client: &Client) {
        let name = &client.name;
        self.record(&format!("reaching-{name}"), name, "eth0", "udp src port 67 or (icmp6 and ip6[40] == 134)").await;
    }

    /// Starts recording every mDNS and SSDP message that reaches `client`. [`Self::what_reached`] says what
    /// it recorded.
    pub async fn record_searches(&self, client: &Client) {
        let name = &client.name;
        self.record(&format!("reaching-{name}"), name, "eth0", "udp port 5353 or udp port 1900").await;
    }

    /// What reached `client` since [`Self::record_searches`] started, or the DHCP answers and router
    /// advertisements that did since [`Self::record_what_reaches`] started, one line each, as `tcpdump` prints them: such as
    /// `192.0.2.1.67 > 192.0.2.100.68: BOOTP/DHCP, Reply, length 300` and `fe80::ff:fe00:101 >
    /// ff02::1: ICMP6, router advertisement, length 16`.
    pub async fn what_reached(&self, client: &Client) -> String {
        let name = &client.name;
        self.run(&read_recording(&format!("reaching-{name}"), "")).await
    }

    /// The DHCP answers the box sent out of `port` since [`Self::record_dhcp_answers_from`] started,
    /// one line each, as `tcpdump` prints them: none, when it sent none.
    pub async fn dhcp_answers_from(&self, port: u32) -> String {
        self.run(&read_recording(&format!("answers-{port}"), "")).await
    }

    /// The refusals (DHCPNAKs) among the DHCP answers the box sent out of `port` since
    /// [`Self::record_dhcp_answers_from`] started, in order: for each, the address it came from and
    /// the server it names.
    pub async fn dhcp_refusals_from(&self, port: u32) -> Vec<Refusal> {
        let printed = self.run(&read_recording(&format!("answers-{port}"), "-v")).await;
        refusals(&printed)
    }

    /// Pulls `port`'s NIC out of the box, as a USB NIC unplugged: its interface, `wpN`, is gone, and
    /// the far end of its cable with it. Whatever the cable led to keeps its place.
    pub async fn unplug_nic(&self, port: u32) {
        self.run(&self.os.port_taken_out(port)).await;
    }

    /// Plugs `port`'s NIC back in, after [`Self::unplug_nic`], its cable leading to `switch` again:
    /// the kernel makes a new interface with the same name, `wpN`, with nothing of the old one's.
    pub async fn plug_nic_back(&self, port: u32, switch: &Switch) {
        let switch = &switch.name;
        self.run(&format!(
            "set -e\n\
             {}\
             nsenter --net=/run/netns/{switch} sh -ec '\
               ip link set cable{port} master br0\n\
               ip link set cable{port} up'\n\
             {}",
            self.os.port_made(port, switch),
            until_forwarding(Some(switch), &format!("cable{port}"))
        ))
        .await;
    }

    /// Plugs another router into `port`, as an owner who leaves an old router on the LAN side does:
    /// a namespace, `old-router`, at [`FOREIGN_ROUTER`], whose DHCP server hands out addresses from
    /// `192.0.2.100` up, naming itself the router, and keeps the leases it handed out
    /// ([`Self::foreign_router_leases`]).
    pub async fn plug_foreign_router(&self, port: u32) -> Client {
        let router = self.plug_device(port, "old-router", FOREIGN_ROUTER_HARDWARE).await;
        self.serve_as_foreign_router(FOREIGN_ROUTER, 600, None).await;
        router
    }

    /// Starts the old router on the OpenWrt switch, beside another client (#313).
    pub async fn old_router_on_openwrt(&self, switch: &super::OpenWrtSwitch, port: u32, vlan: Option<u16>) -> Client {
        let router = match vlan {
            Some(v) => {
                self.plug_dhcp_client_into_openwrt_on_vlan(switch, port, "old-router", FOREIGN_ROUTER_HARDWARE, v).await
            }
            None => self.plug_dhcp_client_into_openwrt(switch, port, "old-router", FOREIGN_ROUTER_HARDWARE).await,
        };
        self.serve_as_foreign_router(FOREIGN_ROUTER, 600, None).await;
        self.advertise_ipv6_router(&router, FOREIGN_ROUTER_HARDWARE).await;
        router
    }

    /// Plugs another router into `switch`, as [`Self::plug_foreign_router`] plugs one into a port,
    /// its leases lasting `lease_seconds` (two minutes at least): the household's old router, which
    /// devices behind the switch get their addresses from until it goes
    /// ([`Self::unplug_foreign_router`]).
    pub async fn plug_foreign_router_into(&self, switch: &Switch, lease_seconds: u32) -> Client {
        self.plug_foreign_router_into_with_t1_t2(switch, lease_seconds, None).await
    }

    /// As [`Self::plug_foreign_router_into`], optionally advertising DHCP T1 renewal and T2
    /// rebinding times (in seconds) so tests don't wait minutes for renewal.
    pub async fn plug_foreign_router_into_with_t1_t2(
        &self,
        switch: &Switch,
        lease_seconds: u32,
        t1_t2: Option<(u32, u32)>,
    ) -> Client {
        let router = self.plug_dhcp_client_into(switch, "old-router", FOREIGN_ROUTER_HARDWARE).await;
        self.serve_as_foreign_router(FOREIGN_ROUTER, lease_seconds, t1_t2).await;
        router
    }

    /// Plugs an access point at its factory settings into `switch`, as
    /// [`Self::plug_foreign_router_into`] plugs the old router, with [`FOREIGN_ROUTER_HARDWARE`]:
    /// its DHCP server at [`FACTORY_ROUTER`] hands out addresses in `192.168.1.0/24`, private space,
    /// its leases lasting `lease_seconds` (two minutes at least). It goes as the old router does
    /// ([`Self::unplug_foreign_router`]).
    pub async fn plug_factory_router_into(&self, switch: &Switch, lease_seconds: u32) -> Client {
        let router = self.plug_dhcp_client_into(switch, "old-router", FOREIGN_ROUTER_HARDWARE).await;
        self.serve_as_foreign_router(FACTORY_ROUTER, lease_seconds, None).await;
        router
    }

    /// Plugs another router into an access port of `vlan` on `switch` ([`Self::plug_vlan_switch`]), as
    /// someone else's network that runs that VLAN already (#319): [`Self::plug_foreign_router_into`]'s
    /// old router, its DHCP server at [`FOREIGN_ROUTER`] answering only on `vlan`, tagged towards the
    /// box. It goes as the old router does ([`Self::unplug_foreign_router`]).
    pub async fn plug_foreign_router_on_vlan(&self, switch: &Switch, vlan: u16) -> Client {
        let router = self.plug_dhcp_client_on_vlan(switch, "old-router", FOREIGN_ROUTER_HARDWARE, vlan).await;
        self.serve_as_foreign_router(FOREIGN_ROUTER, 600, None).await;
        router
    }

    /// Takes the foreign router away, cable and all: devices that hold its leases keep them, and
    /// nothing answers at its address any more.
    pub async fn unplug_foreign_router(&self) {
        self.run("systemctl stop wrenway-old-router-dhcp\nip netns del old-router\n").await;
    }

    /// Starts the foreign router's DHCP server in `old-router`, at `address` (`x.y.z.1`), handing out
    /// `x.y.z.100` to `x.y.z.199`, its leases lasting `lease_seconds` and optionally advertising
    /// `t1_t2` (T1 renewal, T2 rebinding).
    async fn serve_as_foreign_router(&self, address: &str, lease_seconds: u32, t1_t2: Option<(u32, u32)>) {
        let timers = t1_t2
            .map(|(t1, t2)| format!(" --dhcp-option=option:T1,{t1} --dhcp-option=option:T2,{t2}"))
            .unwrap_or_default();
        let network = address.rsplit_once('.').map_or(address, |(network, _)| network);
        self.run(&format!(
            "set -e\n\
             nsenter --net=/run/netns/old-router ip address add {address}/24 dev eth0\n\
             touch {FOREIGN_LEASES}\n\
             systemd-run --quiet --unit=wrenway-old-router-dhcp nsenter --net=/run/netns/old-router \
               dnsmasq --keep-in-foreground --user=root --port=0 --interface=eth0 \
                 --dhcp-range={network}.100,{network}.199,{lease_seconds} --dhcp-option=option:router,{address}{timers} \
                 --dhcp-leasefile={FOREIGN_LEASES} --pid-file= --log-dhcp\n"
        ))
        .await;
    }

    /// The leases the foreign router's DHCP server has handed out, one line each, as its lease file
    /// has them: an offer it made is no lease until the device asks for it.
    pub async fn foreign_router_leases(&self) -> String {
        self.run(&format!("cat {FOREIGN_LEASES}")).await
    }
}

/// A client: a device of its own, plugged into a port or a switch.
#[derive(Debug, Clone)]
pub struct Client {
    pub(super) name: String,
}

/// An unmanaged switch, plugged into a port.
#[derive(Debug, Clone)]
pub struct Switch {
    pub(super) name: String,
    /// The box's port its cable leads to.
    port: u32,
}

/// A DHCP server's refusal (a DHCPNAK), as a device behind the box's port saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The address it came from.
    pub source: String,
    /// The server it names: its server identifier (option 54), if it has one.
    pub server: Option<String>,
}

/// The refusals in DHCP answers as `tcpdump -n -v` prints them: a packet's first line starts at
/// the line's start, the rest are indented.
fn refusals(printed: &str) -> Vec<Refusal> {
    let mut packets: Vec<Vec<&str>> = Vec::new();
    for line in printed.lines() {
        match (line.starts_with(char::is_whitespace), packets.last_mut()) {
            (true, Some(packet)) => packet.push(line.trim()),
            _ => packets.push(vec![line.trim()]),
        }
    }
    packets
        .iter()
        .filter(|packet| packet.iter().any(|line| line.starts_with("DHCP-Message (53)") && line.ends_with(": NACK")))
        .filter_map(|packet| {
            // `192.0.2.1.67 > 255.255.255.255.68: BOOTP/DHCP, Reply, …`
            let from = packet.iter().find_map(|line| line.split_once(" > ").map(|(from, _)| from))?;
            let source = from.rsplit_once('.').map_or(from, |(address, _port)| address).to_string();
            let server = packet
                .iter()
                .find_map(|line| line.strip_prefix("Server-ID (54), length 4: "))
                .map(|server| server.trim().to_string());
            Some(Refusal { source, server })
        })
        .collect()
}

/// Shell lines that stop the latest recording of `what` ([`Testbed::record`]) and print what it
/// recorded, as `tcpdump -n` with `options` prints it.
fn read_recording(what: &str, options: &str) -> String {
    format!(
        "unit=$(cat {TESTBED}/{what}.unit)\n\
         systemctl stop $unit\n\
         tcpdump -n {options} -r {TESTBED}/$unit.pcap 2>/dev/null\n"
    )
}

/// Shell lines that start a unit of its own following `interface` in the namespace `namespace`,
/// adding a line to `file` each time its link goes down.
fn watch_link(namespace: &str, interface: &str, file: &str) -> String {
    let script = format!("{TESTBED}/watch-{namespace}-{interface}");
    format!(
        "cat > {script} <<'EOF'\n\
         up=yes\n\
         while :; do\n\
           if ip -o link show {interface} | grep -q LOWER_UP; then up=yes\n\
           else [ $up = no ] || echo down >> {file}; up=no; fi\n\
           sleep 0.1\n\
         done\n\
         EOF\n\
         systemd-run --quiet --unit=wrenway-testbed-watch-{namespace}-{interface} \
           nsenter --net=/run/netns/{namespace} sh {script}\n"
    )
}

/// An LLDP frame from `hardware_address` to the nearest bridges, as [`Testbed::speak_lldp`] sends
/// it.
fn lldp_frame(
    hardware_address: &str,
    system_name: Option<&str>,
    capabilities: Option<&[wrenway_hal::LldpCapability]>,
) -> Vec<u8> {
    let mac: Vec<u8> =
        hardware_address.split(':').map(|o| u8::from_str_radix(o, 16).expect("a hardware address")).collect();
    let tlv = |kind: u16, value: &[u8]| [&((kind << 9) | value.len() as u16).to_be_bytes()[..], value].concat();
    let mut frame = [&[0x01, 0x80, 0xc2, 0x00, 0x00, 0x0e][..], &mac, &[0x88, 0xcc]].concat();
    frame.extend(tlv(1, &[&[4][..], &mac].concat()));
    frame.extend(tlv(2, &[&[7][..], b"10"].concat()));
    frame.extend(tlv(3, &120u16.to_be_bytes()));
    if let Some(name) = system_name {
        frame.extend(tlv(5, name.as_bytes()));
    }
    if let Some(capabilities) = capabilities {
        let bits = wrenway_hal::LldpCapability::BY_BIT
            .iter()
            .enumerate()
            .filter(|(_, c)| capabilities.contains(c))
            .fold(0u16, |bits, (bit, _)| bits | (1 << bit));
        frame.extend(tlv(7, &[bits.to_be_bytes(), bits.to_be_bytes()].concat()));
    }
    frame.extend(tlv(127, &[0x00, 0x12, 0x0f, 0x01, 0x03, 0x6c, 0x00, 0x00, 0x1e]));
    frame.extend(tlv(0, &[]));
    frame
}

/// An IPv6 router advertisement from `hardware_address`, as [`Testbed::advertise_ipv6_router`]
/// sends it: from its link-local address (EUI-64) to every node, a router lifetime of 30 minutes,
/// and no options.
fn router_advertisement(hardware_address: &str) -> Vec<u8> {
    let mac: Vec<u8> =
        hardware_address.split(':').map(|o| u8::from_str_radix(o, 16).expect("a hardware address")).collect();
    let source =
        [&[0xfe, 0x80, 0, 0, 0, 0, 0, 0][..], &[mac[0] ^ 0x02, mac[1], mac[2], 0xff, 0xfe, mac[3], mac[4], mac[5]]]
            .concat();
    let destination = [&[0xff, 0x02][..], &[0; 13], &[1]].concat();
    // Type 134, code 0, the checksum, a hop limit of 64, no flags, the router lifetime, and the
    // reachable time and the retransmission timer left unspecified.
    let mut message = vec![134, 0, 0, 0, 64, 0, 0x07, 0x08, 0, 0, 0, 0, 0, 0, 0, 0];
    let pseudo = [&source[..], &destination, &(message.len() as u32).to_be_bytes(), &[0, 0, 0, 58], &message].concat();
    let sum = pseudo.chunks(2).fold(0u32, |sum, pair| sum + u32::from(u16::from_be_bytes([pair[0], pair[1]])));
    let folded = (sum & 0xffff) + (sum >> 16);
    let checksum = !(((folded & 0xffff) + (folded >> 16)) as u16);
    message[2..4].copy_from_slice(&checksum.to_be_bytes());
    let ipv6 =
        [&[0x60, 0, 0, 0][..], &(message.len() as u16).to_be_bytes(), &[58, 255], &source, &destination].concat();
    [&[0x33, 0x33, 0, 0, 0, 1][..], &mac, &[0x86, 0xdd], &ipv6, &message].concat()
}

/// A shell line that waits, for up to two seconds, until `interface` (in the namespace `namespace`,
/// or the box's own with `None`) forwards, when it is a bridge's port. A port whose carrier just
/// came on forwards only once the kernel's link watch has seen the carrier, which may take up to a
/// second; until then the bridge drops what it would send there, such as a client's first ARP.
pub(super) fn until_forwarding(namespace: Option<&str>, interface: &str) -> String {
    let enter = namespace.map(|n| format!("nsenter --net=/run/netns/{n} ")).unwrap_or_default();
    format!(
        "for i in $(seq 100); do l=$({enter}bridge link show dev {interface}); \
           case \"$l\" in *'state forwarding'*|'') break ;; esac; \
           sleep 0.02; done\n"
    )
}

impl Testbed {
    /// A profiled switch holding its old lease, with a stale neighbour entry (#188).
    pub async fn plug_profile_switch(&self, port: u32, player: &str) {
        self.plug_unreachable_switch(port, "profile", "02:00:00:00:00:21").await;
        self.record_answers(port, "profile", "eth0").await;
        std::fs::copy(player, super::socket_dir(&self.container).join("profile-switch")).unwrap();
        self.run(&format!("set -e
            nsenter --net=/run/netns/profile ip address add 192.0.2.100/24 dev eth0
            nsenter --net=/run/netns/profile ip neigh replace {FOREIGN_ROUTER} lladdr {FOREIGN_ROUTER_HARDWARE} nud permanent dev eth0
            systemd-run --quiet --unit=profile-switch --setenv=LEASE_SCRIPT={UDHCPC_SCRIPT} nsenter --net=/run/netns/profile /run/wrenway/profile-switch")).await;
    }

    /// Walk the switch over the box's LAN once it has applied its lease.
    pub async fn walk_profile_switch(&self, address: std::net::Ipv4Addr) {
        self.run(&format!("/run/wrenway/profile-switch {address}")).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_is_read_with_its_source_and_server_and_every_other_answer_left_out() {
        let printed = "\
11:32:10.208153 IP (tos 0xc0, ttl 64, id 26862, offset 0, flags [none], proto UDP (17), length 328)
    192.0.2.1.67 > 255.255.255.255.68: BOOTP/DHCP, Reply, length 300, xid 0x4b25f1, secs 63, Flags [Broadcast]
\t  Client-Ethernet-Address 02:00:00:00:00:02
\t  Vendor-rfc1048 Extensions
\t    Magic Cookie 0x63825363
\t    DHCP-Message (53), length 1: NACK
\t    Server-ID (54), length 4: 198.51.100.1
\t    MSG (56), length 21: \"address not available\"
11:32:58.403706 IP (tos 0xc0, ttl 64, id 51098, offset 0, flags [none], proto UDP (17), length 334)
    203.0.113.1.67 > 203.0.113.162.68: BOOTP/DHCP, Reply, length 306, xid 0x77840d0e, secs 1, Flags [none]
\t    DHCP-Message (53), length 1: ACK
\t    Server-ID (54), length 4: 203.0.113.1
11:33:01.000000 IP (tos 0xc0, ttl 64, id 1, offset 0, flags [none], proto UDP (17), length 300)
    192.0.2.1.67 > 255.255.255.255.68: BOOTP/DHCP, Reply, length 280, xid 0x1, Flags [Broadcast]
\t    DHCP-Message (53), length 1: NACK
";

        assert_eq!(
            refusals(printed),
            [
                Refusal { source: "192.0.2.1".into(), server: Some("198.51.100.1".into()) },
                Refusal { source: "192.0.2.1".into(), server: None },
            ]
        );
        assert_eq!(refusals(""), []);
    }
}
