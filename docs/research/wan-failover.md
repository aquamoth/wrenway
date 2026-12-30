# Research: failing over to a second internet line, and back

Research date: 2026-12-31. Ticket: #507.

**Question.** A home router (Debian 13, kernel 6.12, nftables masquerade, systemd-networkd, one routing table per port and a policy rule that picks the table; IPv4 only) gets a fallback internet over a USB phone or 4G modem. The primary is a cable line. Proposed:

- (a) cable or lease lost: switch in a few seconds;
- (b) connected but no internet: switch after three failed checks in a row (DNS plus verified HTTPS to one host; every 30 s while fine, every 5 s after a failure, up to about 8 s timeout);
- (c) go back once the primary has worked for a full minute, moving everything at once.

What is best practice, does swapping back break open connections, and is moving everything back the normal way?

**Markers.** [weak signal] = secondary source, or a first-party page seen only as a search excerpt. [unverified] = no source found. [inference] = our reasoning from the sources. [tested] = seen in the experiment in section 3. Everything else is from the linked first-party source.

## TL;DR

- **Yes, swapping back breaks open TCP connections.** They are tied to the public address. Most QUIC (HTTP/3) and WireGuard traffic carries on by itself. Calls usually recover after a gap, or reconnect.
- **Going back automatically is normal. Cutting open connections at that moment is usually not the default.** Meraki, Fortinet, Peplink, GL.iNet and OpenWrt's mwan3 leave them on the backup until they end. pfSense kills them by default in failover groups. OPNsense recommends killing them when the backup is metered, which is this case.
- **The weakest point in the proposal is not "at once" but how.** Changing the policy rule alone leaves many connections *hanging* rather than ended: in our test, downloads and push connections were still open and silent when we stopped watching at 30 s. `conntrack -D` did not fix that.
- **What works on the way back:** let the server's packets in, and answer the client's next TCP packet with a reset. All four test connections ended, three within 0.2 s and the quiet one at its next message (2.8 s) [tested].
- **On the way out**, when the old line is dead, a client that is only waiting to receive cannot be told. It hangs until its own timeout.
- **Recommendation:** on failback, send new connections to the cable at once, let existing ones finish on the phone for at most 5 minutes, then reset the rest. "At once, with resets" is a sound simpler version. "At once, by route change only" is not.
- **Check at least two independent hosts**; the line is up if either answers. One host makes that host's outage a failover onto paid data.
- A 60 s wait before going back is reasonable, and longer than the 15-20 s Meraki, ASUS and Peplink use. Add a longer wait for a line that keeps failing.

## 1. What happens to open connections

### 1.1 Why TCP cannot survive

"A connection is defined by a pair of sockets", that is, both ends' address and port ([RFC 9293 §3.4.1](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.4.1)). Behind NAT, the server sees the router's public address. When traffic leaves by another line, that address changes, and the server has no such connection. Nothing on the router can repair this unless both lines share one public address, or traffic runs through a tunnel to a fixed point [inference].

How the client learns of it decides what the user sees:

- **Reset (RST):** the app gets an error at once and can reconnect.
- **Silence while sending:** Linux retries for a "hypothetical timeout of 924.6 seconds" by default ([ip-sysctl, `tcp_retries2`](https://github.com/torvalds/linux/blob/v6.12/Documentation/networking/ip-sysctl.rst)). RFC 9293 asks for at least 100 s ([§3.8.3](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.8.3)). Many apps have shorter timeouts of their own.
- **Silence while only receiving:** TCP itself never notices. Keep-alives "MUST default to off", and their interval to no less than two hours ([RFC 9293 §3.8.4](https://www.rfc-editor.org/rfc/rfc9293.html#section-3.8.4)).

### 1.2 By kind of traffic

| Traffic | When the public address changes | What the user notices [inference] |
|---|---|---|
| Web pages, apps over TCP | Connection lost; the app opens a new one | Nothing, or one reload, if reset. A spinner if silent |
| QUIC / HTTP/3 | Designed to continue: connection IDs let connections "survive changes to endpoint addresses", NAT rebinding included ([RFC 9000 §9](https://www.rfc-editor.org/rfc/rfc9000.html#section-9)). Can fail where a load balancer routes by address and port ([RFC 9308 §3.2 on](https://www.rfc-editor.org/rfc/rfc9308.html)) | Usually nothing |
| Video streaming | TCP or QUIC, fetched in pieces with a buffer | Usually nothing |
| Large download over TCP | Lost; continues only if app and server support resuming | A failed or restarted download |
| Calls (WebRTC) | ICE consent expires after 30 s without a valid answer, and then a new session or an ICE restart is needed ([RFC 7675 §5.1](https://www.rfc-editor.org/rfc/rfc7675.html#section-5.1)) | A gap of a second to tens of seconds, sometimes "reconnecting" |
| WireGuard on a device | The peer's endpoint is "updated automatically to the most recent source IP address and port of correctly authenticated packets" ([wg(8)](https://man7.org/linux/man-pages/man8/wg.8.html)) | A short pause; connections inside the tunnel survive |
| SSH, remote desktop, TCP VPNs | Lost | Disconnected |
| Games | Depends on the game: UDP with its own session token may survive, others drop | From a hiccup to being thrown out of the match [unverified] |

QUIC detail: here the device's own network does not change, so the browser does not know anything happened. This is passive NAT rebinding, handled by the server, so browsers' settings for active migration do not matter. But "clients are responsible for initiating all migrations" ([RFC 9000 §9](https://www.rfc-editor.org/rfc/rfc9000.html#section-9)): the server keeps sending to the old address until the client next sends.

### 1.3 Failing over is not the same as failing back

- **Failing over:** the old path is dead, so its connections are already lost. Moving everything at once costs nothing; the only question is how fast apps find out.
- **Failing back:** the backup still works, so every connection on it is healthy. Breaking them is a choice. It is also the household's *second* interruption from one outage, at a moment the router picks.

## 2. What Linux does (source, v6.12)

1. **Masquerade remembers the port.** On a connection's first packet it picks the address of the outgoing interface and stores `masq_index` ([nf_nat_masquerade.c](https://github.com/torvalds/linux/blob/v6.12/net/netfilter/nf_nat_masquerade.c)).
2. **A changed route kills the entry and drops that packet.** For each packet in the *original* direction (from the LAN), `nf_nat_oif_changed()` compares the outgoing interface with `masq_index` ([nf_nat.h L57](https://github.com/torvalds/linux/blob/v6.12/include/net/netfilter/nf_nat.h#L57)). If they differ, the kernel runs `nf_ct_kill_acct()` and returns `NF_DROP` ([nf_nat_core.c L969-986](https://github.com/torvalds/linux/blob/v6.12/net/netfilter/nf_nat_core.c#L969-L986)). No reset is sent to either side.
3. **The next client packet starts a new entry in mid-stream.** `nf_conntrack_tcp_loose` is on by default ([nf_conntrack-sysctl](https://github.com/torvalds/linux/blob/v6.12/Documentation/networking/nf_conntrack-sysctl.rst)), so conntrack picks the connection up as new and masquerades it with the new address. The server does not know it and normally sends a reset, which reaches the client. If a firewall on the way drops it instead, the client hears nothing.
4. **The server's packets go nowhere.** Once the entry is gone, they arrive at the router's old address as unknown traffic, and the input chain drops them.
5. **So a client that is waiting for data hangs.** It sends only when it receives. Its one acknowledgement is dropped with the entry, the server's packets stop getting in, and nothing prompts another.
6. **Clean-up on loss.** The kernel removes a port's masqueraded entries when the device goes down (`masq_device_event`) or when that address is removed (`masq_inet_event`), both on `NETDEV_DOWN` ([nf_nat_masquerade.c L149-205](https://github.com/torvalds/linux/blob/v6.12/net/netfilter/nf_nat_masquerade.c#L149-L205)). Consequences:
   - Pulling the cable alone is *not* enough: carrier loss kept every entry [tested]. systemd-networkd then removes the address if `IgnoreCarrierLoss=` is false, which is the default unless `ConfigureWithoutCarrier=` is set ([systemd.network](https://www.freedesktop.org/software/systemd/man/latest/systemd.network.html)), and that does trigger the clean-up.
   - "Connected but no internet" triggers nothing. Failing back triggers nothing either, since the phone stays up.
   - The clean-up is silent: no reset is sent.

**Making clients notice.** RFC 5382 lets a NAT send resets or stay silent when it abandons a live connection, and notes a reset "allows endpoint applications to recover more quickly" ([§5](https://www.rfc-editor.org/rfc/rfc5382.html#section-5)). In nftables, `reject with tcp reset` answers the packet's *sender* and takes the sequence number from its ACK field, so the client accepts it ([nf_reject_ipv4.c](https://github.com/torvalds/linux/blob/v6.12/net/ipv4/netfilter/nf_reject_ipv4.c)). So:

- **`conntrack -D` alone** ends nothing at the client. It also shuts out the server's packets, which would have prompted the client to send.
- **Reset for mid-stream packets without an entry** (`ct state new` and not SYN) works whenever the client sends.
- **Reset by connection mark, keeping the entries**, is best while the old line works: the server's data still comes in, the client acknowledges it, and that packet gets the reset.
- **Do not reset everything `ct state invalid`.** The netfilter manual warns it can "terminate the healthy connection"; drop those ([iptables-extensions, REJECT](https://man7.org/linux/man-pages/man8/iptables-extensions.8.html)). For the same reason leave `tcp_loose` on, or mid-stream packets become invalid instead of new [inference from `tcp_new()`].

**Flow offload.** If the router uses nftables flowtables, offloaded packets skip the forward chain and any reset rule in it. A policy rule change flushes the route cache and sends ordinary flows back to the normal path, but flows sent straight to a device (for example through a bridge) are not re-checked ([nf_flow_table_ip.c L257](https://github.com/torvalds/linux/blob/v6.12/net/netfilter/nf_flow_table_ip.c#L257)), and the kernel documents that entries "might get stale" in that setup ([nf_flowtable](https://github.com/torvalds/linux/blob/v6.12/Documentation/networking/nf_flowtable.rst)). Not tested; test it if flowtables are on.

## 3. Experiment

**Tested**, in a throwaway privileged container (`debian:stable-slim`, Debian 13.7, nftables 1.1.3, conntrack-tools 1.4.8) under Podman on WSL2, removed afterwards.

**Kernel: 6.18.33 (WSL2), not 6.12.** We compared the upstream v6.12 and v6.18 sources: `nf_nat_masquerade.c`, `nf_nat.h` and `nf_conntrack_proto_tcp.c` are identical, and the changes in `nf_nat_core.c` do not touch the code in section 2. Microsoft's own patches were not checked. Worth repeating on the router.

**Setup.** Three network namespaces: client, NAT router, server at 203.0.113.1 reachable over two 20 Mbit/s links (10 ms "cable", 25 ms "phone"), 2 ms delay on the LAN to resemble Wi-Fi. Forward chain accepts established and anything from the LAN; input chain drops unknown traffic. Four TCP connections start on the phone:

- *up*: client sends 21 bytes every 50 ms;
- *paced*: server sends 20 kB every 50 ms;
- *bulk*: server sends at full speed;
- *push*: server sends one line every 3 s, client never sends data.

The switch, in every case:

```sh
ip rule add pref 999 iif lan lookup 101   # 101 = cable
ip rule del pref 1000                     # was: iif lan lookup 102 (phone)
```

**Results.** Time from the switch until the client saw "Connection reset by peer". "Hangs" = still open and silent after 30 s, when we stopped.

| Case | up | paced | bulk | push |
|---|---|---|---|---|
| 1. Rule change only | 616 ms | hangs | hangs | hangs |
| 2. Rule change; firewall drops mid-stream packets | hangs | hangs | hangs | hangs |
| 3. Rule change + `conntrack -D -q 198.51.100.2` | 353 ms | hangs | hangs | hangs |
| 4. Rule change + reset for mid-stream packets | 578 ms | 61 ms | 29 ms | hangs |
| 5. As 4 + `conntrack -D` | 334 ms | 37 ms | 16 ms | hangs |
| 6. As 1, but the new line's network drops mid-stream packets | hangs | hangs | hangs | hangs |
| 7. Draining by mark | stays up | stays up | stays up | stays up |
| 7b. Drain ended: reset by mark | 120 ms | 20 ms | 10 ms | 1.0 s |
| 8. At once: reset by mark, server's packets let in | 134 ms | 111 ms | 104 ms | 2.8 s |
| 9. Old line dead for 5 s, then as 8 | 108 ms | hangs | hangs | hangs |

- **Case 4 depends on luck.** With no LAN delay, *paced* and *bulk* hung there too: the client had no second packet on its way. Case 8 reset all four with and without the delay.
- **Draining (7):** 2 s after the switch, a new connection was on the cable's address while the four old ones still used the phone's.
- **Kernel clean-up**, four entries before: `ip link set w2 down` left 0; carrier loss from the far end left 4; removing the address left 0.
- **UDP:** one client socket sending every 200 ms to an echo server got 39 of 40 answers. The server saw the source change from the phone's address to the cable's. One packet was lost and nothing hung.

The rules that matter:

```nft
# reset for mid-stream packets without an entry (cases 4, 5), after "established accept"
ct state new tcp flags & (fin|syn|rst|ack) != syn reject with tcp reset

# draining (7): the line is chosen per connection, on its first packet
iifname "lan" ct state new ct mark set 2      # 2 = phone; becomes 1 after the switch
iifname "lan" meta mark set ct mark           # with: ip rule add pref 900 fwmark 2 lookup 102

# end the drain, or move at once (7b, 8), before "established accept"
iifname "lan" ct mark 2 meta l4proto tcp reject with tcp reset
```

**Not tested:** real QUIC, WebRTC, WireGuard or games; a real phone or carrier NAT; flowtables; the router's own connections; kernel 6.12 itself.

## 4. What other products do on failback

| Product | Default for open connections when the primary returns | Source |
|---|---|---|
| Cisco Meraki MX | **Stay.** "'Graceful' (default selection)": existing flows "remain on the backup path until expiry". "Immediate" moves all ("flows will be disrupted") | [Meraki](https://documentation.meraki.com/SASE_and_SD-WAN/MX/Design_and_Configure/Configuration_Guides/Firewall_and_Traffic_Shaping/Connection_Monitoring_for_WAN_Failover) |
| Fortinet FortiGate | **Stay.** `snat-route-change` is "disabled by default"; sessions "keep using the same outbound interface, as long as the old route is still active". Enabled: "Sessions will fail back instantly" | [1](https://community.fortinet.com/fortigate-3/troubleshooting-tip-routing-changes-and-snat-snat-route-change-95931), [2](https://community.fortinet.com/fortigate-3/technical-tip-how-to-configure-sd-wan-with-primary-isp-and-failover-141985) |
| Peplink | **Stay.** Terminate Sessions on Link Recovery: "By default, this setting is disabled" | [Manual 8.1.2, p. 148](https://download.peplink.com/manual/peplink-balance-and-mediafast-firmware-manual-8.1.2.pdf) |
| GL.iNet | **Stay**, no option described. Connections "stay on WAN 2 until they end", because moving them "would interrupt those connections" | [GL.iNet](https://docs.gl-inet.com/router/en/4/interface_guide/multi-wan/) |
| OpenWrt mwan3 | **Stay** [inference]: the choice is saved in and restored from the connection mark. `flush_conntrack` can clear the *whole* table on `ifup`, `ifdown`, `connected` or `disconnected`; the shipped config sets none | [mwan3.sh](https://github.com/openwrt/packages/blob/master/net/mwan3/files/lib/mwan3/mwan3.sh), [config](https://github.com/openwrt/packages/blob/master/net/mwan3/files/etc/config/mwan3) |
| Teltonika | Default "none" for "Flush connections on" | [Teltonika](https://wiki.teltonika-networks.com/view/RUTX50_Failover) |
| pfSense | **Killed** for failover groups: "If unchecked (default), policy routing states on lower-priority gateways are killed when a higher-priority gateway recovers". The firewall's own states are kept. Announced for Plus 24.03 | [Docs](https://docs.netgate.com/pfsense/en/latest/config/advanced-misc.html), [blog](https://www.netgate.com/blog/netgate-to-enhance-gateway-recovery-in-pfsense-plus-version-24.03) |
| OPNsense | Per-gateway option "Failback States"; the metered-backup guide has you tick it, so presumably off by default [inference] | [Gateways](https://docs.opnsense.org/manual/gateways.html), [Multi-WAN](https://docs.opnsense.org/manual/how-tos/multiwan.html) |
| WatchGuard | Choice of "Immediate" or "Gradual"; default not stated on the page | [WatchGuard](https://www.watchguard.com/help/docs/help-center/en-US/Content/en-US/Fireware/multiwan/multi_wan_adv_set_c.html) |
| VyOS | "Existing sessions do not automatically fail over"; `flush-connections` is an option | [VyOS](https://docs.vyos.io/en/latest/configuration/loadbalancing/wan.html) |
| MikroTik | Route-based, no drain setting found. Warns that after a link returns, connections re-made on the backup can leave the primary *without* being masqueraded | [Failover](https://manual.mikrotik.com/docs/high-availability-solutions/load-balancing/failover-wan-backup), [NAT](https://manual.mikrotik.com/docs/firewall-and-quality-of-service/firewall/nat) |
| TP-Link Omada | Returns to the primary by default ("Always Link Primary"); says only that *new* sessions are redirected on failover | [Omada](https://support.omadanetworks.com/us/document/13198/) |
| ASUS | "Allow failback" is an option; open connections not mentioned | [ASUS](https://www.asus.com/support/faq/1057707/) |
| UniFi | Returns to the primary; open connections not mentioned [weak signal] | [UniFi](https://help.ui.com/hc/en-us/articles/360052548713) |
| EdgeRouter | `flush-on-active` clears *all* connections on any change; has to be enabled [weak signal] | [EdgeRouter](https://help.uisp.com/hc/en-us/articles/22591094650647-EdgeRouter-WAN-Load-Balancing) |
| Firewalla | Swaps back automatically; open connections not stated [weak signal] | [Firewalla](https://help.firewalla.com/hc/en-us/articles/360051575473) |

The last three sites refused automated reading, so those rows rest on search excerpts.

**Backups that cost money.**

- OPNsense describes this exact case: when the main line returns, "all states should just as quickly fail back", which "prevents sticky states on the metered ISP". That is the clearest vendor support for moving everything at once.
- Netgate gives the same reason ("perhaps even a metered connection"), but would spare voice: a VoIP group would "only kill states on gateway failure to avoid interrupting active calls".
- Meraki and GL.iNet cut the *checking* traffic on mobile lines: Meraki tests an idle cellular backup every 4 hours, and GL.iNet turns on "Low Data Mode" for cellular by default. Neither cuts connections because of it.
- Peplink can disconnect a line at its monthly allowance.
- We found no product that drains with a time limit [unverified that none exists].

## 5. Timing

### 5.1 Compared with others

| Product | Declares "no internet" after | Returns after |
|---|---|---|
| Meraki | No link: at once. Soft failure: "approximately five minutes" | "about 15 seconds" |
| Peplink | 3 failures, 5 s apart | 3 successes |
| ASUS | 12 failures, 5 s apart: "at least 60 seconds" ([older FAQ](https://www.asus.com/support/faq/1037368/)). Advises never fewer than 3 | 4 successes, "at least 20 seconds" |
| mwan3 | 5 failed rounds, 10 s apart ([mwan3track](https://github.com/openwrt/packages/blob/master/net/mwan3/files/usr/sbin/mwan3track)) | 5 good rounds |
| Teltonika | 3 failures, 3 s apart | 3 successes |
| pfSense | Over 20 % loss, averaged over 60 s ([gateway settings](https://docs.netgate.com/pfsense/en/latest/routing/gateway-configure.html)) | Not checked |
| **Proposal** | **about 10-64 s** | **60 s** |

The proposal's range [inference]: at worst the line dies just after a good check, so 30 s wait + 8 + 5 + 8 + 5 + 8 = 64 s. If every check times out, the best case is 34 s. If checks fail instantly it is 10-40 s.

- **Detection** is mid-field and reasonable. Most of the delay is the 30 s wait before the first failure. On an unmetered cable line that can be shorter.
- **Returning after 60 s** is slower than the consumer products. That is the right side to err on: returning early risks another break, while waiting costs a little data.
- **"Switch in a few seconds" will rarely apply to a cable line** [inference]. The router's cable goes to the modem, which usually keeps the port up while the cable network is out, and a DHCP lease outlives most outages. The checks do the real work.

### 5.2 One host or several?

Several. Every product here whose defaults we could read uses more than one, or accepts any:

- mwan3 ships four addresses, with "reliability" 2 for the primary;
- Teltonika two, and either one is enough;
- Meraki counts the internet test as good if *either* ping or HTTP works, over several hosts;
- Peplink with two URLs passes "if either one of the tests passed"; if DNS fails it tries public DNS servers, since the line may not be down;
- Omada uses "multiple built-in public domain names";
- UniFi marks a line down when two of three probes fail [weak signal].

With one host, that host's outage, or a DNS or certificate fault there, sends the household onto mobile data while the cable is fine. Choose hosts run by different companies. Also check that the backup itself works before switching: if both lines fail the check, stay put [inference].

### 5.3 A line that keeps going up and down

- General guidance on waiting before switching back exists for routers: Cisco's object tracking has `delay up` seconds, with 30 in its example ([Cisco](https://www.cisco.com/c/en/us/td/docs/ios-xml/ios/ipapp/configuration/15-mt/iap-15-mt-book/iap-eot.html)). VRRP by default returns to the preferred router ([RFC 9568](https://www.rfc-editor.org/rfc/rfc9568.html)). Neither gives a number for home internet lines.
- Growing penalties are an old idea: RFC 2439 suppresses an unstable route "until there is some degree of confidence that the route has stabilized" ([RFC 2439](https://www.rfc-editor.org/rfc/rfc2439.html)). RFC 7938 advises against that feature in data-centre BGP because of false positives; that reason does not carry over to one home line [inference].
- RFC 8445 (ICE) has no bearing on line switching.
- ASUS suggests raising the return count from 4 to as many as 20 for a line that flaps, or turning failback off. A Firewalla user asks for a delayed return for the same reason [weak signal].

## 6. Recommendation

### 6.1 Failback: three choices

| | For | Against |
|---|---|---|
| **At once** (with resets) | Simple. Mobile data stops immediately. OPNsense's advice for this case | A second interruption: downloads, SSH and some games break; calls hiccup |
| **Drained, no limit** | Nobody notices. Most common default | A long stream, VPN or backup can stay on paid data for hours |
| **Drained, 5-minute limit** | Short things finish. Data use has a ceiling | Marks and a timer to build. A long call still gets its hiccup, only later |

**Choose drained with a 5-minute limit.** Most connections are short and finish by themselves. The ceiling is modest: one 5 Mbit/s video stream for 5 minutes is about 190 MB. The 5 minutes is our judgement, not a standard [inference]; if the household's data is scarce, use 1-2 minutes.

At once is a fair first version if simplicity matters more. The reset rule and the connection marks are needed either way, so draining adds one policy rule and a timer.

### 6.2 Numbers

| Step | Value |
|---|---|
| Port or address lost | Switch after 2-3 s |
| Check while fine | Every 10 s on the cable, 5 s timeout |
| Check passes if | Either of two independent hosts answers |
| Fail over after | 3 failed rounds, 5 s apart: about 25-35 s |
| Before switching | The backup passes the same check |
| Checking an idle phone | Rarely: every few hours, and when needed |
| Go back after | 60 s of unbroken success; any failure restarts the count |
| Repeated failures | Wait 1, then 5, then 15 minutes; back to 1 after a day without a failure |
| Drain | 5 minutes, then reset. End it early if the phone goes away |

### 6.3 Ending connections

- **Out to the phone:** change the rule for everything at once; do not drain a dead line. Reset TCP packets from the LAN that carry the old line's mark, and mid-stream packets without an entry (needed when the kernel has already cleaned up).
- **Back to the cable:** new connections get the cable's mark. Old ones follow theirs to the phone. After 5 minutes, add the reset for the phone's mark, *keep the entries for a few seconds* so quiet connections are reached too, then remove the phone's mark rule and delete what is left.
- **UDP needs nothing special.** Once the mark rule is gone, the kernel drops the old entry on the next packet and makes a new one.
- Do not use `conntrack -F` (flush all). It also hits connections that have nothing to do with the switch.

### 6.4 Where the proposal is off

1. **"Moving everything at once" is a legitimate choice, but not the usual default**, and it is a second interruption.
2. **It says nothing about ending connections.** Done by route change alone, downloads and push connections hang. This matters more than at once versus drained.
3. **One check host is too few.**
4. **The 30 s interval makes detection up to 64 s**, just over the 30-60 s stated.
5. **No protection against a line that keeps failing**: with a fixed 60 s, a bad evening means repeated interruptions.
6. **It does not say the backup must be proven to work** before switching to it.

The three-failures rule, the 60 s wait and the automatic return are all sound.
