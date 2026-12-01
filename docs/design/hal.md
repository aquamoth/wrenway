# The HAL

The contract between the core and the hardware access layer, as settled by [Grilling: the HAL contract](https://github.com/aquamoth/wrenway/issues/16) and [Prototype: how plugins, the core, the HAL and the OS fit together](https://github.com/aquamoth/wrenway/issues/33). Why only the HAL is privileged is in [ADR 0002](../adr/0002-only-the-hal-is-privileged.md). Vocabulary is in [`CONTEXT.md`](../../CONTEXT.md).

## Principles

- **The core decides, the HAL carries it out.** The HAL holds no business logic. Schedules, separation, the lockout rules and first-boot policy are all worked out in the core. The HAL does what it is told as simply as it can, with the tools its platform already has (nftables, networkd, the DHCP and DNS daemons).
- **Only the HAL is privileged.** The core, the web server and every plugin service run unprivileged. Nothing but the core talks to the HAL.
- **Declarative, whole state per area.** Each hook takes the whole desired state of one area, never a list of changes. A rollback simply hands each area its old state.
- **Converge, don't reload.** The HAL brings the OS to the desired state with the smallest change it can, so counters, leases and the DNS cache survive.
- **The store is the only source of truth.** The HAL keeps nothing between boots. Within a run it may remember what one area told it when another needs it, such as the interface names that the firewall area needs from the networks area.

## How it runs

- **One HAL per platform**, and in practice one per hardware model, shipped in that model's image with the core and updated with it.
- **A process of its own**, started by systemd on the core's first connection to its socket, which systemd holds while the HAL restarts. The core talks to it over **one Varlink socket** (`zlink` in Rust). The Debian HAL runs as root with only `CAP_NET_ADMIN` and `CAP_NET_RAW`, in a sandbox (`wrenway-hal.service` in `image/mkosi.extra/`) that lets it write only its own runtime directory, networkd's, and the network sysctls: root on the system bus lets it manage networkd and its daemons through PID 1 without polkit ([Research: the HAL and the core as processes](https://github.com/aquamoth/wrenway/issues/77)). It tells systemd it is ready once it holds its socket and knows its ports, and that it is alive every 10 seconds, so a hung HAL is restarted.
- **It changes nothing when it starts.** It waits for the core. After a restart the kernel still holds what it last converged, and the core hands every area over again. The Debian HAL keeps four things across its own restarts, in `/run`, which a boot empties: when it first got each upstream lease, whether the internet check passes over it and when it first did (so a core that connects again hears the same times), networkd's files, whose bridge it keeps until the core hands the DHCP area again, dnsmasq's configuration, and Unbound's, which Unbound restarts from after a crash.
- **Standing rules on the Debian HAL.** They are no area: the HAL keeps them whatever the core hands. **The resolver** is Unbound in Debian's unit, with a drop-in pointing it at the file the HAL writes into its runtime directory (`/run/wrenway-hal/unbound.conf`). It is iterator only: it forwards to the DNS servers the WAN lease names, and with none it resolves from the root itself. It listens on the LAN address, for every client on the LAN, and on the loopback, for the box's own lookups (the image's `/etc/resolv.conf` names `127.0.0.1`), and answers `router.home.arpa` with the LAN address. The HAL converges it with the networks area, and again whenever the WAN lease names other DNS servers: it writes the file (forwarders included, so a crash restart comes back with them), starts Unbound through PID 1 when it isn't running, restarts it only when the rest of the file changes (a new LAN subnet), and changes the forwarders with `unbound-control forward`, so the cache survives. Then it reads back `forward` and `list_local_data`. Unbound isn't tied to the HAL, so a HAL restart keeps DNS up, and its unit restarts it after a crash. **`router.local`** is avahi-daemon's, configured by the image alone (`/etc/avahi/avahi-daemon.conf`): only on the LAN bridge, so never on the WAN, and publishing nothing else. **A captive listener** on the LAN address's port 5053 has a view that answers every name with the appliance at a TTL of 0, `router.home.arpa` included; the firewall redirects a captive group's DNS there. It is always there, so Activate doesn't restart Unbound, and the HAL reads its view back too (`view_list_local_data captive`).
- **The Debian HAL's DHCP server** is dnsmasq, DHCPv4 only and with its DNS off (`port=0`), serving the LAN bridge from the rest of the LAN subnet with dnsmasq's normal lease time. It runs as `wrenway-dnsmasq.service` (in `image/mkosi.extra/`), which the HAL starts through PID 1 once it has written the configuration. It isn't tied to the HAL, so a HAL restart leaves DHCP up, and systemd starts it again after a crash. The HAL restarts it only when the LAN subnet changes. Leases reach the HAL as dnsmasq's D-Bus lease signals, plus a read of its lease file when the HAL starts and each time dnsmasq comes onto the bus. The lease file stays at Debian's path on `/var`, so leases outlive a reboot.
- **What each port sees upstream, on the Debian HAL.** A port outside the LAN bridge runs networkd's DHCP client, its lease in a routing table of its own. A served port, in the bridge, runs none, so the HAL **probes** it: every 10 seconds, and at once when the bridge changes, it sends a DHCPDISCOVER out of each served port as that port's hardware address, and reads the offers on an `AF_PACKET` socket on `ETH_P_ALL` (one of a single protocol never sees a frame the bridge takes). It never sends a DHCPREQUEST, so it takes no lease, and nothing of an offer is configured: no address, no route. An offer counts when it came in on a served port, answers the probe, and comes from neither the box's hardware addresses nor its addresses, since the box's own dnsmasq sends offers on the bridge too. It is reported as that port's `upstream` lease (the offered address, the router it names, never internet), as the simulator's `upstream PORT` is, so the core names another router on the check page and serves that port no more. An offer stands for 35 seconds without another.
- **Presence on the Debian HAL** comes from the kernel's neighbour table on the LAN bridge, followed over rtnetlink. A hardware address is online once one of its entries is `REACHABLE`, so an address that was only asked for (a sweep of the subnet) never counts. Each entry that came from a device is made managed, so the kernel probes it again by itself: a silent device that still answers stays online. One whose every entry failed or went is offline after 15 s of grace, and its entries are deleted, so the kernel stops probing it. The bridge's entries stay `REACHABLE` for about 10 s (`base_reachable_time_ms`, 30 s by default), so a device that left is offline within a minute. The HAL keeps nothing of it across a restart: it lists the table again, and a core that connects hears every address online now first.
- **Its ports come from the port table**, which the handshake names: one general rule (PCI NICs in PCI order, then USB NICs by USB path; a VM's virtio-net NIC counts as the PCI device it sits on), or a table of the model's own. A port stays in the handshake while its NIC is unplugged. By the general rule the HAL numbers the NICs it finds when it starts, so a USB NIC unplugged at that moment is no port until the HAL starts again; a model whose USB NIC must always be port 2 names it in its table.
- **One contract, one version.** The core and the HAL ship together, so the contract has one version number, checked at a handshake when the core connects. A core refuses a HAL whose version it doesn't support.
- **Capabilities are live, named facts.** The HAL reports what it can do (VLANs on a port, Wi-Fi radios, taking over schedules). A capability it doesn't name counts as unsupported, and the UI hides that feature.
- **Every call is asynchronous and can fail on its own.** The core puts a time limit of 10 seconds on each call, the handshake included. It covers the HAL's start, since the core's first call waits while systemd starts the HAL. A HAL that dies or hangs is restarted by systemd. The core reconnects and re-applies every area from the running revision, and a confirm window keeps running, since its timer is the core's.
- **Long hooks stream.** A speed test streams its progress, and the observation stream is a long-lived call of its own.

## The hooks

**Primitive hooks**, one per area. Every HAL has all of them:

| Area | What the core hands over or asks |
| --- | --- |
| Networks | the WAN port, and the LAN subnet the core picked (the appliance's address and the prefix); later interfaces, VLANs and subnets per access group |
| Reachability | which groups reach which other groups and the appliance's management; which groups are captive; the default group for an address in no list; pauses of groups and devices; the black hole |
| Internet off | the groups and devices whose internet is off, each with an optional end time the HAL keeps by itself |
| Rate limits | speed per access group, for each of its devices on its own, including Untrusted's throttle |
| DNS | filtering per access group, and logging the lookups of devices in Untrusted |
| DHCP | leases and reservations per subnet |
| RADIUS | the VLAN for each hardware address, answered to switches and access points |
| Counters | traffic per device and per access group |
| WAN | the DHCPv4 lease, internet reachability, the speed test |
| Clock | the time now, in UTC (the box has no time zone), whether it is synced, an event when it jumps, and timers that wake the core at a time or after a duration |
| Plugin installer | install, remove and mark broken a plugin's OS component; start and stop its daemons; give it a network namespace |
| Observations | a stream of what the HAL sees: links up and down, new hardware addresses, leases, drift |

**Before Activate** the box is closed but usable. The core hands the reachability area a built-in **setup group**, with every device, switch and access point in it but the device driving setup (in Home, with the internet, once the admin password is saved). The setup group is captive (the appliance's DNS answers every name with the appliance at a TTL of 0, and plain HTTP to any address lands on the doorway), has management access, no internet and reaches no group. It is the **default group**: a hardware address in no list, such as a new device whose lease the core hasn't heard yet, gets its rules. The black hole is empty until Activate. Activate hands a reachability area with no setup group, at once, and Untrusted as the default group. This is contract version 9.

**Reachability on the Debian HAL** ([#93](https://github.com/aquamoth/wrenway/issues/93)) is nftables, converged through `nft -j`, and the HAL owns the whole ruleset: any other table is removed.

- **One `inet` table** for what reaches the box and what it routes. The first packet of each connection from the LAN is sent by its hardware address to its group's chain (`ether saddr vmap @groups`), which marks the connection with the group (`ct mark`, a hash of the group's id). Every later check keys on that mark, so replies keep the group the connection was opened in, and a device moved to another group takes it to its new connections only. An address in no list gets the default group's mark.
- **The standing rules:** the box's own traffic and the replies to it always pass. From the LAN, DNS, DHCP, mDNS and ping always reach the box; management (ports 80 and 443) only from a group that has it. Only the debug profile's HAL, started with `--ssh`, also lets every device on the LAN reach sshd (port 22). Nothing from the WAN side, or any other port outside the bridge, reaches the box but the replies to its own DHCP client there. NAT goes out of the WAN port, and only groups with the internet are routed there. Ports are matched by name.
- **One `bridge` table** for what passes between the served ports, which the inet table never sees: the same marking, then the destination's group by its hardware address (`ether daddr vmap @destinations`), which lets the connection through when its mark is a group that reaches it. Broadcast and multicast stay within a group that reaches itself.
- **Captive groups** ([#94](https://github.com/aquamoth/wrenway/issues/94)), the setup group before Activate: a `nat` prerouting chain in the inet table, there only while a group is captive, redirects their DNS to any address (UDP and TCP 53) to Unbound's captive listener and their plain HTTP to any address routed through the box to port 80, the doorway. It keys on the connection's mark, so an address in no list is captive while the default group is, from its first DHCP request and captive-portal probe on. HTTP to another device on the LAN is bridged, never routed, so it is dropped rather than redirected.
- **Dropped traffic of a captive group is logged**: an nftables `log` rule before each drop it can meet (input, forward, and each group's chain in the bridge table), at most 10 packets a second per rule after a burst of 20, to the kernel's log and so the journal, with the prefix `wrenway <group> dropped: `. Nothing of it crosses the contract.
- **The pause** is a set in the bridge table, by hardware address both ways: a paused device gets only ARP and DHCP from the box, and reaches nobody, open connections included.
- **Membership and pauses are set elements**, added and deleted one by one, never flushed, so a pause, a resume or a move changes nothing else. The rules are loaded again (the tables flushed and refilled in the same transaction, which keeps every element and connection) only when a group's rules, the default group or the WAN change, or someone changed them by hand. After each convergence the HAL reads the ruleset back: rules against nft's own listing of them right after it last loaded them (the baseline), elements against the desired state.
- **The firewall waits for both areas**: it is converged once the networks and reachability areas have both been handed in the HAL's run. Until then it stays as it is, closed at boot, or as the HAL left it before a restart, so a restarted HAL handed the networks area first moves nothing.
- **The black hole** ([#95](https://github.com/aquamoth/wrenway/issues/95)) is a `netdev` table, by hardware address, so a black-holed device gets no answer of any kind, not even ARP. Each served port has two chains of its own, hooked on its interface alone: on ingress, a frame from a black-holed address is logged (rate-limited, to the journal, with the prefix `wrenway black_hole: `) and dropped before the bridge, ARP or IP see it; on egress, a frame to one is dropped, from the box or from another device. Broadcast still reaches it, but it can't answer. It outranks every other rule. Who is black-holed is a set's elements, added and deleted like the groups'. On kernel 6.12 a chain hooked on an interface that goes away (a replugged USB NIC) goes with it; the readback then misses the chain, and the converger adds it again.
- **Activate** is one `apply_reachability`: the setup group and the captive chain go, in the one transaction that loads the rules again, with no restart of anything. Connections opened before it keep their group's mark, as after any move.
- **Still to come**, each in the same ruleset: internet off (keyed on the connection's mark).

**Rate limits on the Debian HAL** ([#97](https://github.com/aquamoth/wrenway/issues/97)) are HTB, driven with `tc -batch` and read back with `tc -j`, and sorted into classes by nftables.

- **One class per throttled device in each direction**, with its rate equal to its ceiling and an fq_codel leaf, so each device is held to its own limit whatever the others do. A device's class is worked out from its hardware address (a hash, and the next free class when two collide), so it is the same in every run.
- **Download** is shaped by an HTB on the LAN bridge. The `netdev` table's `throttle_down` chain, hooked on the bridge's egress, sets each packet's `meta priority` to its device's class, by its destination hardware address (`ether daddr map @throttled_down`); the `inet` table can't, since the hardware address isn't known in its forward or postrouting hook yet, and `ct mark` already holds the group. Only what the bridge itself sends passes there, so traffic between served ports is never shaped; the box's own answers to a throttled device are.
- **Upload** is shaped by an HTB on the WAN port. The `inet` table's `throttle_up` chain marks each packet from the LAN with its device's mark (`meta mark`, by `ether saddr map @throttled_up`), which survives NAT, and an `fw` filter per device sends that mark to its class.
- **A device in no map is in no class**: HTB sends its packets straight on, unshaped. Who is throttled is map elements and classes, so a promotion out of Untrusted deletes an element from each map and a class (with its filter) from each HTB; a new limit is a `tc class change`, which keeps the class's queue. The chains and maps are there from the first rate limits area on, whoever is in them. An HTB left on a port that is no longer the WAN is deleted.
- **It waits for the networks area**, and its maps for the firewall's two areas, changing nothing before them. After a HAL restart the maps are empty from the reachability area's convergence until the rate limits area comes again, a moment as the core hands the areas in a row; the HTBs stay as they were.
- **Read back after each convergence**: the root (an HTB at `1:`, which sends what no class takes straight on), each class's rate and ceiling, its fq_codel leaf, and the `fw` filters; bursts, quantums, fq_codel's own settings and every statistic never count. This needs trixie's iproute2 6.15, whose `-j` lists classes and `fw` filters as JSON.

**Feature hooks** are optional. Schedules are the first: the core has a **base implementation** built from primitive hooks (it works out the blocks and calls Internet off). A HAL that can do better, for example with nftables time matching, may take the feature over. It then only enforces, and the core still computes everything derived, such as the next block. This is how a better HAL adds progressive enhancement.

**The clock** is a hook so that the core never reads time from the OS directly. The mock HAL drives time in unit tests: a dead clock battery at boot, an NTP jump. The box runs on UTC, and a reading is a moment only. The time zone is intent in the core's store: the web UI sends the browser's with the admin password, without asking, and until then the core uses UTC. The core works out schedules and the daily view in it, DST changes included. Changing it later waits for the owner's configuration UI (map 4). On the Debian HAL, systemd-timesyncd keeps the clock, and one `CLOCK_REALTIME` timerfd with cancel-on-set serves the alarm and notices a jump. A jump sends one reading; a jump past the alarm makes that same reading the alarm's, so it goes off once.

**The internet check** is the HAL's, over every port with a lease. It passes when the check host (a constant in the HAL: `github.com` for the alpha) resolves and HTTPS opens to it with a certificate the OS trust store verifies, so a captive upstream or a dead modem is no internet. On the Debian HAL it goes out over sockets bound to the port, never through the default route, and asks the DNS servers that port's lease named, so it needs no resolver on the box. Each port with a DHCP client has a routing rule for sockets bound to it (`oif`, priority 1100 + the port) that looks up the port's own table; without it the kernel would take every address as on the port's link. A port is checked at once on a new lease, then every 30 seconds while the check passes and every 5 while it fails. A clock far off (a dead battery) fails the certificate's verification: the first port with a lease still becomes the WAN, timesyncd syncs over it, and the next check passes.

## OS components

- **The HAL installs them** through the plugin-installer hook, when the core tells it to. An OS component is a signed system extension (sysext), kept in a store in the writable plugin area on `/var` and matched by our own `SYSEXT_LEVEL`, from [Research: plugin OS components on a read-only appliance image](https://github.com/aquamoth/wrenway/issues/29).
- **At boot**, a unit in the image links each verified version that isn't marked broken into `/run/extensions/`. A version that fails to load is marked broken for the next boot.
- **The HAL starts and stops their daemons**, as the plugin's manifest declares them, on the core's instruction. The plugin service only talks to their APIs, such as Tailscale's local API. A new version gets a one-boot trial.
- **A daemon that needs network powers runs in its own network namespace.** It may be root there, but it can't touch the box's own firewall. The HAL connects the namespace to the box like any other network, in the access group the core says. Tailscale runs this way, with `--netfilter-mode=off`.
- **A plugin service never talks to the HAL** and is never privileged. Whatever a plugin needs from the firewall or the network, it asks of the core, and the core hands the HAL the new desired state.

## Boot

1. The image boots closed, as at first boot: a static ruleset in the image is loaded before any interface comes up, so nothing is routed.
2. systemd starts the core, and passes it ports 443 and 80. The core's first connection to the HAL's socket starts the HAL.
3. The core reads the last confirmed revision from the store and hands every area to the HAL. The revisions still pending when the appliance stopped are reverted, together.
4. The HAL converges the OS and starts the OS components the core names.

An update's health check counts a boot as good only once the core has converged, so an update whose core won't start falls back by itself.

**The core crashing is fatal:** the appliance restarts. So does any other exit but 0: a store or certificate it can't open, or a HAL it refuses (`FailureAction=reboot` on its unit). A HAL may later offer a hardware watchdog with a continuous health check into the core, but that isn't part of the first version.

## Revisions, confirm and drift

- **The confirm window lives in the core.** A risky change is applied to the HAL at once and stays pending for 90 seconds. Every change made while the window is open joins it, whoever makes it, and each one restarts the 90 seconds. They are confirmed or reverted together, all or none, and a warning banner shows on every client meanwhile.
- **Drift on the box:** the HAL reads the real state back, compares it parsed (never as text), converges it back and reports it on the observation stream: one `drift` observation per area per readback that found a difference, with the `area` (a hook's name, or `standing` for the standing rules), the HAL's `detail` for the log, when it was `seen`, and whether it was `repaired`. A drift is about its moment, so a core that subscribes later doesn't hear it. The core only logs it, a warning when repaired and an error when not; it keeps nothing of it and shows the owner nothing.
- **Drift on switches and access points** isn't the HAL's: an adoption plugin reverts a hand edit on an adopted one and tells the owner, and a reported one only gets the owner told.

## Plugin settings

A plugin's settings are an opaque blob. The core keeps it in the store and in each revision, together with the plugin and the plugin version that wrote it. Reading an old version and migrating it is the plugin's job.

## HALs in development and testing

- **The mock HAL** runs inside the core's unit tests and records each hook call.
- **One HAL per hardware model** in production.
- **Every HAL passes one behaviour suite**, run in containers of its platform's OS with no core (see [`testing.md`](testing.md)).
- **The hardware simulator** stands in for the HAL over the same socket, so the real core, REST API and web UI run on top of it. An agent drives it to develop complex workflows (the agent-driven HAL), and a person drives it from its command line. See [`testing.md`](testing.md).

The prototype is on `prototype/hal-hooks` ([Prototype: the HAL's hooks in Rust](https://github.com/aquamoth/wrenway/issues/30)); the walkthrough of the parts is on `prototype/plugin-parts`.

## Room to grow

None of this is needed in the first version, but the hooks must leave room for it, from [Research: OPNsense and pfSense plugins against the proposed plugin architecture](https://github.com/aquamoth/wrenway/issues/32):

- sets the HAL owns and fills at runtime, such as addresses learnt from DNS answers;
- ways in from the internet (port forwards, exposed services) with a registry of who uses which port;
- an inspect hook for intrusion prevention, which lets traffic through when the inspector fails;
- block lists handed over as DNS data;
- discovery (mDNS and the like) between access groups in the reachability matrix;
- plugins that truly need privileges, with extra warnings for the owner at install time;
- a hardware watchdog.

## Left open elsewhere

- What a plugin is, when the first one arrives and how plugins are released: [`plugins.md`](plugins.md), from [Grilling: the plugin architecture](https://github.com/aquamoth/wrenway/issues/31). How plugins are updated, trusted and shown in the web UI, and what a rollback does across a plugin upgrade, wait for the first plugin.
- The Debian HAL's packages were decided in [Grilling: the Debian HAL's packages and how it converges each area](https://github.com/aquamoth/wrenway/issues/71): dnsmasq as a DHCPv4-only server, Unbound as the resolver, networkd, nftables and tc with HTB.
- The exact systemd confinement of an OS component in its own namespace: to be checked in the hands-on lab.
- Checking the Varlink interface description against the Rust types in CI.
