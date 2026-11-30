# What Debian 13 offers for each area of contract v8

Findings for [Research: what Debian 13 offers for each area of contract v8](https://github.com/aquamoth/wrenway/issues/67), on the map [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65). They decide nothing. [Grilling: the Debian HAL's packages and how it converges each area](https://github.com/aquamoth/wrenway/issues/71) decides.

## How this was researched

- **Sources:** systemd at tag v257, Linux at v6.12, Kea at `Kea-3.0.3`, dnsmasq at `v2.91`, nftables 1.1.3 and iproute2 6.15.0, plus Debian's trixie and trixie-backports packaging.
- **Point releases not diffed:** trixie ships systemd 257.13. The point releases were not diffed against the tags.
- **[tested]:** a few behaviours were tested in an unprivileged user and network namespace, on a newer host kernel (7.0) with older userland (nft 1.0.9, tc from iproute2 6.1), not on trixie. Each one is marked [tested].
- **[unverified]:** anything not confirmed is marked [unverified].
- **Recommendations:** every one is the researchers'. The grilling decides.

## Versions in trixie

| Thing | trixie | trixie-backports |
|---|---|---|
| systemd (networkd, timesyncd, timedated) | 257.13-1~deb13u1 | none |
| Kea DHCPv4 (`kea-dhcp4-server`, source `isc-kea`) | 2.6.3-1+deb13u1 | 3.0.3-1~bpo13+1 |
| dnsmasq | 2.91-1+deb13u2 | none |
| dhcpcd-base | 1:10.1.0-11+deb13u5 | 1:10.5.2-6~bpo13+1 |
| nftables (built `--with-json`) | 1.1.3-1 | — |
| iproute2 | 6.15.0-1 | — |
| chrony | 4.6.1-3+deb13u2 | none (4.9 in forky) |
| kernel | 6.12 LTS | 7.x |

Sources: https://packages.debian.org/trixie-backports/kea-dhcp4-server · https://packages.debian.org/source/trixie/dnsmasq · https://packages.debian.org/trixie/systemd · https://qa.debian.org/madison.php?package=chrony · https://sources.debian.org/api/src/nftables/ · https://sources.debian.org/api/src/iproute2/

## 1. The DHCP server

### Kea 3.0 (trixie-backports)

- **Hooks:** they ship in `kea-common`. The 3.0.3 package has lease_cmds, host_cmds, run_script, ping_check, limits and more. The 2.6.3 package in trixie has **no host_cmds**. Kea 3.0 open-sourced the former premium hooks. https://packages.debian.org/trixie-backports/amd64/kea-common/filelist · https://downloads.isc.org/isc/kea/3.0.0/Kea-3.0.0-ReleaseNotes.txt
- **Ports:** `interfaces-config.interfaces` lists the ports, and each served port needs a subnet. `config-set` over the control socket replaces the configuration in memory and re-detects interfaces without a restart. Leases survive, because memfile reloads its CSV. https://kea.readthedocs.io/en/kea-3.0.3/arm/ctrl-channel.html#command-config-set · https://kea.readthedocs.io/en/kea-3.0.3/arm/dhcp4-srv.html#dhcp4-interface-configuration
- **Lease events:**
  - `libdhcp_run_script.so` on `leases4_committed` passes the address, the hardware address and the hostname in environment variables. It fires on every DHCPREQUEST, renewals included. It is a push, but it spawns one process per event. https://kea.readthedocs.io/en/kea-3.0.3/arm/hooks.html#hooks-run-script
  - lease_cmds can poll (`lease4-get-all`).
  - Tailing the lease CSV is fragile, because kea-lfc rotates it.
- **Reservations:** `reservation-add`/`-del` (host_cmds) change them at runtime. https://kea.readthedocs.io/en/kea-3.0.3/arm/hooks.html#hooks-host-cmds
- **Silencing a hardware address:** a client class named `DROP` (e.g. `pkt4.mac == 0x…`) drops the packet early. https://kea.readthedocs.io/en/kea-3.0.3/arm/classify.html
- **Packet path:**
  - The default raw socket is `AF_PACKET`/`ETH_P_ALL`. It sees frames **before** tc ingress and nftables netdev ingress, so no nftables rule can hide a device's request from Kea [tested with tcpdump, the same socket type]. https://gitlab.isc.org/isc-projects/kea/-/blob/Kea-3.0.3/src/lib/dhcp/pkt_filter_lpf.cc · https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/plain/net/core/dev.c?h=v6.12 (`__netif_receive_skb_core`, around L5512–5538)
  - Kea doesn't check `PACKET_OUTGOING`, so it would also see **the appliance's own DHCPDISCOVER** and could offer it an address. That conclusion comes from reading the source. A `DROP` class for the appliance's own hardware addresses is needed.
  - Its replies pass the netdev **egress** hook, so unicast replies can be filtered there.
- **Debian packaging:**
  - It runs as `_kea`. Its AppArmor profile allows only `/run/kea/kea4-ctrl-socket` and `/var/lib/kea/kea-leases4.csv*`, and executing no scripts. So run_script probably needs an override in `local/usr.sbin.kea-dhcp4` [inferred, untested].
  - Whether AppArmor is on by default in trixie is [unverified].
- **Maintenance:** 3.0 is ISC's first LTS, with EOL in June 2028; 3.0.5 is current. Backports get **no security-team support** (https://backports.debian.org/FAQ/). The tracker shows no open isc-kea issue in trixie. https://www.isc.org/kea/ · https://security-tracker.debian.org/tracker/source-package/isc-kea
- **Rust:** there is no crate. Use JSON over the Unix socket with `tokio` and `serde_json`. Kea ships machine-readable command specs in `src/share/api/*.json`.

### dnsmasq 2.91 (trixie)

- **Ports:**
  - `interface=`, `except-interface=`, `no-dhcp-interface=` and `bind-dynamic` choose them.
  - **SIGHUP doesn't re-read the configuration**, so changing the port list needs a restart. Leases persist in `/var/lib/misc/dnsmasq.leases`.
  - A DHCP-only instance (`port=0`, Debian's `dnsmasq@.service`) restarts without touching DNS.
  - https://manpages.debian.org/trixie/dnsmasq-base/dnsmasq.8.en.html
- **Lease events:**
  - Signals over D-Bus: `DhcpLeaseAdded`, `DhcpLeaseDeleted` and `DhcpLeaseUpdated`, each with the IP, the MAC and the hostname, when it runs with `--enable-dbus`. Debian builds it with D-Bus. This is a true push with no process spawn. https://thekelleys.org.uk/gitweb/?p=dnsmasq.git;a=blob;f=dbus/DBus-interface;hb=v2.91
  - `--dhcp-script` runs as root, one instance at a time.
- **Reservations and silencing a hardware address:** `dhcp-host=MAC,IP` and `dhcp-host=MAC,ignore`. `dhcp-hostsdir` picks up additions without a signal. Removing an entry needs SIGHUP.
- **Packet path:** it receives on a UDP socket, so nftables `inet input` applies, and it shouldn't see the appliance's own DISCOVER sent over `AF_PACKET` [inferred].
- **Security:** five DHCPv6 and DNS CVEs are open in trixie. For DHCPv4 alone, only a DHCPv6-relay bug and a DHCPv6 over-read touch DHCP at all. https://security-tracker.debian.org/tracker/source-package/dnsmasq

### networkd's own server (systemd 257)

- **Configuration:** `DHCPServer=yes` in a `.network` file. `networkctl reload` reconfigures only the ports whose files changed. Leases persist (`PersistLeases=`, since 256). https://manpages.debian.org/trixie/systemd/systemd.network.5.en.html · https://manpages.debian.org/trixie/systemd/networkd.conf.5.en.html
- **Lease events:** the D-Bus property `DHCPServer.Leases` signals each change, but carries **no hostname**; that needs `Describe`. Its Varlink interface has no lease method.
- **Gaps:** **no way to ignore or deny chosen hardware addresses**, and no reservation API. Static leases live in `.network` files.

### The trade-off as found

- **Kea:** runtime changes without restarts, `DROP` classes and a JSON API. Against it: backports with no security support, a raw socket that sees everything (its own DISCOVER included), and AppArmor in the way of lease events.
- **dnsmasq:** in main with security support, push events over D-Bus, and a UDP socket. Against it: a restart to change ports.
- **networkd's server:** already on the box, but missing the ignore list the black hole needs.

## 2. A DHCP client on every port at once

- **networkd keys** (all in systemd.network(5), https://github.com/systemd/systemd/blob/v257/man/systemd.network.xml):
  - `RouteTable=` moves a lease's routes into a table of its own. A lease on a non-WAN port then adds nothing to `main`.
  - `UseRoutes=`, `UseGateway=`, `RouteMetric=`, `UseDNS=`, `SendRelease=` and `ClientIdentifier=` cover the rest of the lease.
  - `DenyList=`/`AllowList=` filter offers by server identifier, and set `RapidCommit=` to false.
- **Carrier loss:** networkd stops the client, releases the lease and removes the address. With `IgnoreCarrierLoss=` false, a served port loses its static address too until carrier returns, so LAN ports need `IgnoreCarrierLoss=yes` or `ConfigureWithoutCarrier=yes`. https://github.com/systemd/systemd/blob/v257/src/network/networkd-link.c#L1795-L1814
- **Hand-made rules and routes:** networkd removes rules, routes and nexthops it didn't create unless `ManageForeign*=no` is set. https://github.com/systemd/systemd/blob/v257/man/networkd.conf.xml#L75-L104
- **Learning lease events:**
  - `DHCPv4Client.State` emits PropertiesChanged on D-Bus, and `Link.Describe()` returns JSON with the address (`ConfigSource` "dhcp4"), the gateway, and the lease DNS servers when `UseDNS=yes`.
  - Varlink in 257 has no Describe and no subscription.
  - The lease file in `/run/systemd/netif/leases/` says "Do not parse".
- **Renewal resets the lease timestamp:** networkd doesn't tell a renewal apart from a new lease, so **the HAL must keep the first-obtained time itself** (same address and server). https://github.com/systemd/systemd/blob/v257/src/libsystemd-network/sd-dhcp-client.c#L1706-L1729
- **Alternatives:**
  - **dhcpcd:** its hooks give reasons (BOUND, RENEW, NOCARRIER and others), and it has `--noconfigure`. But it would have to be reconciled with networkd's cleanup.
  - **mozim 0.3.4:** a tokio DHCP client crate with essentially one maintainer. The HAL would configure addresses itself, and its `ETH_P_ALL` socket risks a self-lease. https://crates.io/crates/mozim
  - **dhcproto 0.15.0:** only encodes and parses messages.
- **Leasing from itself:**
  - networkd's client (an `AF_PACKET` socket on `ETH_P_IP`) and networkd's or dnsmasq's server (UDP) can't meet on one interface. Kea's `ETH_P_ALL` socket could.
  - The realistic risk is two of the box's ports on the same switch. A `DenyList=` holding the box's own served addresses covers it [inferred].

## 3. Reachability, internet off and the black hole in nftables

- **Matching by hardware address:**
  - `ether saddr` works in inet forward and input for packets that arrived on Ethernet; nft adds a hidden `meta iiftype ether` [tested].
  - In forward, `ether daddr` is the router's own MAC, so **the return direction can't key on a device's MAC**. Carry the group with `ct mark` instead: set it on the first packet from `ether saddr`, and copy `ct mark` into `meta mark` on every packet [tested].
  - `ether saddr vmap @group` with `jump` verdicts loads and works [tested].
  - `fwd` is a keyword, so a chain can't be named that. https://manpages.debian.org/trixie/nftables/nft.8.en.html
- **Atomic replacement and counters** [tested]:
  - `flush table` plus re-adding the chains in one `nft -f` keeps named counters and set elements.
  - `flush set` plus `add element` **zeroes the re-added elements' counters**.
  - Re-adding an element that exists is a no-op.
  - So converge sets by adding what is missing and deleting what is gone, never by flushing.
- **Counters per device:**
  - The set flag `counter`, since 0.9.5, is documented only on the wiki. https://wiki.nftables.org/wiki-nftables/index.php/Sets
  - Named counters through an objref map (`map up_c { type ether_addr : counter }`) also work, and survive chain rewrites [tested].
- **Driving it from Rust:**
  - **`nftables` 0.6.3** (MIT/Apache) shells out to `nft -j` and reads the ruleset back parsed. Its `Set` type can't declare the `counter` flag, so that one definition would go as text. https://crates.io/crates/nftables · https://sources.debian.org/data/main/n/nftables/1.1.3-1/doc/libnftables-json.adoc
  - **`rustables` 0.9.0** (GPL-3.0) is pure netlink, but rough by its own account.
  - **`nftnl`/`mnl`** (MIT/Apache) build batches but can't read the ruleset back.
  - **`libnftables1-sys`** (GPL-2.0) is a thin FFI wrapper.
- **The black hole:**
  - netdev ingress `ether saddr @black drop` stops the kernel answering (ARP, IP), but `ETH_P_ALL` sockets still see the frames [tested], and so does Kea (section 1). So Kea needs its own `DROP` class, or the server must be one that receives on UDP.
  - netdev egress `ether daddr @black drop` stops unicast replies, AF_PACKET ones included, but not broadcast or multicast. https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/plain/net/packet/af_packet.c?h=v6.12 (L273–285)
  - `log group N` hands packets to nfnetlink_log, which `netlink-packet-netfilter` 0.4.0 reads. Rate-limit the log in a rule of its own, followed by a separate `drop`.

## 4. A rate limit per device

- **HTB** [tested on veth, so the numbers are indicative only]:
  - One class per throttled device, with rate equal to ceil and an fq_codel leaf, held 2000/500 kbit/s targets at about 1915/455 kbit/s.
  - **Download:** set nft `meta priority` from `ct mark` in the forward or postrouting hook. IPv4 forwarding overwrites the priority before the forward hook, so prerouting doesn't work. https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/plain/net/sched/sch_htb.c?h=v6.12 (L219) · https://git.kernel.org/pub/scm/linux/kernel/git/torvalds/linux.git/plain/net/ipv4/ip_forward.c?h=v6.12 (L160)
  - **Upload:** an nft mark plus a `fw` filter on WAN egress. The mark survives masquerade [tested]. IFB with `flower src_mac` on the LAN side also works.
  - `tc class change` changes a rate in place and keeps its statistics [tested]. https://manpages.debian.org/trixie/iproute2/tc-htb.8.en.html
- **CAKE:** it has no cap per host, only fairness between hosts, so it can't be the per-device limit. It could be a whole-link anti-bufferbloat layer. https://manpages.debian.org/trixie/iproute2/tc-cake.8.en.html · https://arxiv.org/abs/1804.07617
- **nft policing:** `limit rate over` keyed by MAC works, but it is lossy. In the test it dropped 22% of bytes and caused 2.5× the retransmits of HTB [tested].
- **CPU:**
  - HTB contends on one root lock, per kernel commit d03b195b5aa0.
  - **No primary measurement exists for a NUC-class box** [unverified]. A household WAN is probably well within budget; a measurement on the box would settle it.
- **Driving tc from Rust:**
  - `netlink-packet-route` 0.34.0 has no HTB, no CAKE and no fw filter.
  - `rtnetlink` 0.24.0 can only read classes.
  - So the practical route is `tc -batch` with `tc -j` readback on trixie's iproute2 6.15, whose JSON for classes is complete. Valid JSON for the fw filter is [unverified on 6.15].

## 5. Presence from the neighbour table

- **Messages:**
  - Every change goes to `RTNLGRP_NEIGH`. On buffer overflow the socket gets `ENOBUFS` (`NetlinkPayload::Overrun` in Rust), and the HAL must dump again.
  - **FAILED and INCOMPLETE messages carry no MAC**, so the HAL remembers the last MAC per interface and IP [tested].
  - https://elixir.bootlin.com/linux/v6.12/source/net/core/neighbour.c#L2598
- **States:**
  - REACHABLE, DELAY and PROBE mean online, and FAILED means offline.
  - **STALE proves nothing.** While the table holds fewer than `gc_thresh1` (128) entries, IPv4 and IPv6 together, garbage collection does nothing, so an idle device can stay STALE indefinitely [tested: still STALE after 160 s].
  - A broadcast from a STALE host refreshes nothing [tested].
- **When entries appear:**
  - The kernel creates an entry when the box sends to a host, or when a host ARPs for one of the box's own addresses. It doesn't for ARP between other hosts, or for gratuitous ARP by default [tested].
  - Carrier loss deletes every entry on the port [tested].
- **Managed entries** (`NTF_EXT_MANAGED`, since Linux 5.16):
  - The kernel re-probes them by itself. A present host cycles to REACHABLE about every 15–45 s, and an absent one sends FAILED about every 8 s [tested].
  - They aren't exempt from garbage collection, so `gc_thresh1` would be raised.
  - https://elixir.bootlin.com/linux/v6.12/source/include/uapi/linux/neighbour.h#L87
- **Rust:** `rtnetlink` 0.24.0 with `new_multicast_connection(&[MulticastGroup::Neigh])`, then a dump. Set the managed flag through `message_mut()` and `.replace()`. Subscribe first, then dump, then apply events. https://docs.rs/rtnetlink/0.24.0/rtnetlink/
- **The bridge forwarding table** (`AF_BRIDGE` on the same group, 300 s ageing) is a layer-2 hint for devices that never talk to the box itself.

## 6. The clock

- **Sync service:**
  - **timesyncd** (part of systemd) clears `STA_UNSYNC` and touches `/run/systemd/timesync/synchronized` on each accepted sample. https://github.com/systemd/systemd/blob/v257/src/timesync/timesyncd-manager.c#L240-L290
  - **chrony** clears `STA_UNSYNC` only with `rtcsync`, which Debian's default configuration sets.
  - timedated's `NTPSynchronized` is `maxerror < 16 s` and has no change signal. https://github.com/systemd/systemd/blob/v257/src/timedate/timedated.c#L566-L576
  - A test for "synced" that works with both services: the synchronized file exists, or `adjtimex().maxerror < 16 s`.
- **Clock jumps and alarms:**
  - One `CLOCK_REALTIME` timerfd with `TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET`, armed at the alarm, or at `TIME_T_MAX` when there is none, does both jobs.
  - A read fails with `ECANCELED` on a step, a leap second or a resume, never on a slew. On `ECANCELED`, report the jump, fire the alarm if its time has passed, and re-arm.
  - systemd uses the same mechanism. https://man7.org/linux/man-pages/man2/timerfd_create.2.html · https://github.com/systemd/systemd/blob/v257/src/basic/time-util.c#L1733
  - `rustix` 1.1.6, already in `Cargo.lock`, has `TimerfdTimerFlags::CANCEL_ON_SET`; wrap it in tokio's `AsyncFd`.
  - Avoid the `timerfd` crate, whose `read()` panics on `ECANCELED`.
  - The `ECANCELED` path was **not tested**, because setting the clock needs `CAP_SYS_TIME` outside a user namespace.
- **Time zone:**
  - A time zone change triggers no timerfd cancel. Watch the `/etc` directory with inotify for the name `localtime`, and `readlink` it.
  - timedated replaces the symlink atomically, and its `get_timezone` accepts only targets under `/usr/share/zoneinfo/`. **A read-only `/etc` needs `/etc/localtime` to stay writable.** https://github.com/systemd/systemd/blob/v257/src/basic/time-util.c#L1612-L1632
- **At boot:** PID 1 moves the clock forward to an epoch: the newest of systemd's build time, `/usr/lib/clock-epoch` and timesyncd's clock file. With a dead hardware-clock battery, expect two or three forward jumps before NTP syncs. https://github.com/systemd/systemd/blob/v257/man/systemd.xml

## 7. The internet check over one port's lease

- **SO_BINDTODEVICE:** on 6.12 the first bind needs no capability; only rebinding needs `CAP_NET_RAW`. So bind each new socket once and never rebind. https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/core/sock.c?h=v6.12#n628
- **Routing:**
  - A bound socket uses only routes through that port.
  - A port whose default route sits in its own table needs an `oif <port> lookup <table>` rule. Without one, the kernel silently treats the destination as on-link.
  - networkd's `[RoutingPolicyRule] OutgoingInterface=` matches only sockets bound to a device.
- **Pitfalls:**
  - IP_UNICAST_IF does nothing for TCP.
  - A VRF would move the port's connected routes and break serving the LAN on it.
  - Keep `rp_filter` at 0, the kernel default; Debian doesn't ship systemd's `50-default.conf`, which sets 2. Strict mode drops replies on non-WAN ports.
- **Rust:**
  - reqwest 0.13.5's `ClientBuilder::interface()` binds HTTPS to the port. Feed it the per-port DNS answer through `resolve()`.
  - hickory-resolver 0.26.4 needs a `RuntimeProvider` that binds to the device. Alternatively, send a hand-built query on a bound tokio `UdpSocket`.
  - https://docs.rs/reqwest/0.13.5/reqwest/struct.ClientBuilder.html#method.interface
- **DNS servers and time:** the lease's DNS servers come from networkd's JSON when `UseDNS=yes`. NTP uses `main`, so it waits for a chosen WAN. Before NTP syncs, certificate time errors are possible; report "clock unsynced" apart from a failed check, or classify those errors in a wrapping rustls verifier.

## What the researchers recommend, for the grilling to weigh

1. **DHCP server:** Kea 3.0 or dnsmasq. They pull opposite ways on security support and runtime changes, and the black hole works differently with each (section 1). networkd's server lacks an ignore list.
2. **DHCP client:** networkd on every port. Each lease goes in its own table, and the WAN is picked by one rule the HAL owns. Every non-WAN lease gets `DenyList=` with the box's own served addresses. The HAL keeps the first-obtained time.
3. **nftables:**
   - One inet table with static chains, driven through `nft -j` (the `nftables` crate).
   - Groups through `ether saddr vmap`, carried back by `ct mark`.
   - Sets converged by element add and delete, with named per-device counters.
   - A netdev table for the black hole.
4. **Rate limits:** HTB through `tc -batch`/`tc -j`, classified from nft (`meta priority` down, mark plus `fw` up), changed in place.
5. **Presence:** the neighbour table, with managed entries, a short grace period before offline, and a carrier-loss flush counted as unknown.
6. **Clock:** timesyncd, one cancel-on-set timerfd, and inotify on `/etc/localtime`.
7. **Internet check:** sockets bound to the port, plus an `oif` rule per port.

## Still unverified

- That Kea's `DROP` class keyed on `pkt4.mac` works end to end, and that Debian's AppArmor profile blocks run_script.
- `CONFIG_NETFILTER_EGRESS` in Debian's kernel.
- Whether rewriting a port's `.network` file to move the WAN restarts its DHCP client and sends a RELEASE.
- The CPU cost of HTB on a NUC-class box.
- The timerfd `ECANCELED` path on a real clock step.
- Every [tested] item on trixie's own kernel 6.12 and userland, not only on a newer kernel.
