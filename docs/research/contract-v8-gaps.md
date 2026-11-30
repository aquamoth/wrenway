# What contract v8 leaves unsaid on a real box

Research for [#66](https://github.com/aquamoth/wrenway/issues/66), on [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65). It feeds [Grilling: what the contract gains for the alpha](https://github.com/aquamoth/wrenway/issues/70), which decides. This file decides nothing.

## The question

What must a real Debian box do to run the first build's journeys (first boot from the captive portal to Activate, the daily view, the scan) that contract v8 doesn't say, because the hardware simulator never needed it?

## How it was answered

- Every citation is to `development` at `914f3be`.
- The contract is `crates/hal/src` (`CONTRACT_VERSION = 8`, `crates/hal/src/lib.rs:40`). The core's side is `crates/core/src` (the web server, the link to the HAL, the derivation of each area, the scan). The decided rules are `docs/design/first-boot.md`, `docs/design/hal.md`, `docs/blueprint.md` and `docs/development.md`.
- The hardware simulator prints and keeps each area it is handed, and enforces none of the traffic areas: it drops, redirects and limits nothing (`crates/simulator/src/hal.rs:42-71`; `crates/simulator/src/world.rs:327-345`). Only its alarm acts. So nothing below was ever exercised. A gap here is either something nobody does, or a rule the contract states that a real HAL can't follow as written.
- Linux and Debian facts come from the kernel documentation, the man pages of systemd 25x, nftables and timerfd, and the RFCs, each cited where it is used.

Each entry says what the box must do, who does it today, whether v8 carries it, and where it would naturally live. "Where it would live" lists the candidates. It doesn't pick one.

## Summary

| # | Gap | Who does it today | v8 carries it |
|---|---|---|---|
| 1 | Devices reach the appliance's setup before Activate | nobody; v8's black hole forbids it | no, it says the opposite |
| 2 | Plain HTTP to any address reaches the doorway | nobody | no |
| 3 | The unprivileged core on ports 80 and 443 | nobody | no |
| 4 | What "the appliance's management" is, and closing the WAN side | nobody | named, not defined |
| 5 | The LAN's own address and subnet, and what DHCP hands out | nobody | no (ports only) |
| 6 | HTTPS on the LAN addresses the certificate covers | the core, names only | no |
| 7 | Answering devices' DNS, `router.home.arpa`, steering before Activate | nobody | assumed, not carried |
| 8 | `router.local` over mDNS | nobody | no |
| 9 | NAT out of the WAN, one default route, the internet check per port | nobody | implied, partly |
| 10 | The box's own traffic, and hardware addresses in no list | nobody | no |
| 11 | The scan reaching the LAN from the box | the core, from command-line options | no |
| 12 | The box's time zone | nobody sets it | read only |
| 13 | NTP and whether the clock is synced | nobody | jumps yes, synced no |
| 14 | Printed port numbers to kernel interfaces, links up and down | nobody | numbers only |
| 15 | The DHCP server's leases across a reboot | nobody | contradicts "nothing between boots" |

## 1. Devices reach the appliance's setup before Activate

**What the box must do.** Until Activate, every device gets DHCP and is not routed, and its traffic is logged (`docs/design/first-boot.md:31`). But every device must still reach the appliance's setup. The first device opens it while nobody drives it. A second device opens it, sees "Setup is running on another device" and takes it over (`docs/design/first-boot.md:43-45`). A device that drives setup has its DHCP, the doorway, DNS and HTTPS to the core all working.

**Who does it today.** Nobody. The core hands every device's hardware address to `black_hole` until Activate. The only exception is the device driving setup once the password is saved (`crates/core/src/derive/reachability.rs:12-16`; tests at `:126-131` and `:147-160`). So before the password, the device that opens setup is black-holed too.

**What v8 says.** The opposite. A black-holed device's traffic "is logged and silently dropped, with no answer of any kind" (`crates/hal/src/areas/reachability.rs:14-17`). Only a paused device keeps DHCP (`:18-24`). A HAL that follows v8 to the letter gives a fresh box no DHCP and no setup page. The simulator never noticed, since it drops nothing.

**Where it would naturally live.** The first-boot meaning ("not routed, logged") and the black hole's meaning after Activate ("no answer of any kind", `CONTEXT.md:49-51`) are two different things under one field. Candidates:
- a separate pre-Activate state in the reachability area, such as a list or a group "not routed, reaches DHCP, DNS and management";
- a flag in some area that says the appliance is not yet activated, with the HAL applying first-boot rules;
- Untrusted-like placement before Activate, with the internet off.

Whichever it is, it also has to carry gap 2 (the captive portal applies to exactly these devices).

## 2. Plain HTTP to any address reaches the doorway (the captive portal)

**What the box must do.** "Every web request, on the setup Wi-Fi or on a port, lands on the appliance's setup in the device's own browser" (`CONTEXT.md:107-109`). A device's request to any address on TCP port 80 must reach the core's plain HTTP listener. The core already answers every host, path and method with the doorway (`crates/core/src/web/doorway.rs:1-8`, `:27-35`; `crates/core/tests/web/doorway.rs:17`). Phones and computers find a captive portal by fetching a known HTTP address of their vendor's. So the probe's name must resolve to something (gap 7), and the HTTP connection must be caught.

**Who does it today.** Nobody. The core serves the doorway on whatever address it is given. Nothing on the box sends other traffic there.

**What v8 says.** Nothing. No area names a redirect, and the black hole drops everything (gap 1).

**Where it would naturally live.** The catch itself is a firewall rule: nftables can redirect incoming TCP to a local port (`add rule nat prerouting tcp dport 22 redirect to :2222`, nft(8)), or DNAT it to an address. A redirect or DNAT keeps the source address, which matters: the core tells which device a request comes from by that address alone (`docs/development.md:219`; `crates/core/src/web/mod.rs:51`). A proxy would break it. Who it applies to (devices not yet activated, not black-holed devices after Activate) belongs with gap 1. A DHCP-announced portal URI doesn't help: RFC 8910 option 114 must point to an RFC 8908 API, which "MUST be accessed over HTTP using an https URI", and a client that can't validate the certificate "MUST NOT proceed" (RFC 8908 §4.1). The appliance's certificate is self-signed, so the OS probe is the only way in.

## 3. The unprivileged core on ports 80 and 443

**What the box must do.** Serve the doorway on port 80 and HTTPS on port 443, from a core that holds no privilege (`docs/adr/0002-only-the-hal-is-privileged.md:3`; `docs/design/hal.md:8`).

**Who does it today.** Nobody. The core binds one address each for HTTPS and HTTP, `127.0.0.1:8443` and `127.0.0.1:8080` unless given (`crates/core/src/main.rs:43-49`), with a plain `TcpListener::bind` (`:128-131`).

**What v8 says.** Nothing. It is about the core's own process, not an area.

**Where it would naturally live.** The ways Linux allows it:
- **`CAP_NET_BIND_SERVICE`** for the core: "Bind a socket to Internet domain privileged ports (port numbers less than 1024)" (capabilities(7)), given by systemd's `AmbientCapabilities=` (systemd.exec(5)). It is a capability, which ADR 0002 may count as a privilege.
- **`net.ipv4.ip_unprivileged_port_start`**: "a per-namespace sysctl. It defines the first unprivileged port in the network namespace", default 1024 (kernel `ip-sysctl`). Setting it low lets every user bind those ports, in the box's own namespace, which plugin services share.
- **systemd socket activation**: systemd binds and passes the sockets (`Accept=no`, systemd.socket(5)). The core would have to take passed sockets; today it binds its own.
- **A redirect by the HAL** from 80 and 443 to the core's own ports (nft(8), as in gap 2). Then the core's listening port isn't the one browsers use. The doorway builds its Continue address from the HTTPS listener's port (`crates/core/src/web/doorway.rs:19-24`), so it would send browsers to `router.local:8443` unless it is told the outside port.

The choice touches the image (the unit), the HAL (if it redirects) and the core (its options, or passed sockets). It also decides which addresses the core listens on, which is gap 4.

## 4. What "the appliance's management" is, and closing the WAN side

**What the box must do.** Let a group with management access reach the web UI and the REST API, keep the others out, and keep the WAN side out of everything.

**Who does it today.** Nobody. The core listens on the one address it is given (`crates/core/src/main.rs:43-49`). On a box it would have to listen on the LAN addresses or on all addresses, including the WAN's.

**What v8 says.** `management` is a boolean per group: "its web UI and its REST API" (`crates/hal/src/areas/reachability.rs:39-42`). It doesn't name the ports or the addresses. The HAL can't tell which local ports are management unless it knows how the core is served (gap 3). Nothing says the WAN side reaches nothing on the box. The image's static ruleset "boots closed" (`docs/design/hal.md:55`), but nothing says what opens it for DHCP, DNS and management on the LAN side.

**Where it would naturally live.** Candidates: fixed by the image and known to the HAL as a constant of the platform; handed over in an area (the ports the core serves on); or derived by the HAL from a socket-activation unit. The WAN rule could be the HAL's standing rule, since it is not policy the core decides.

## 5. The LAN's own address and subnet, and what DHCP hands out

**What the box must do.** Give its LAN ports an address and a subnet, and run a DHCP server there that hands out addresses from a pool, with the box as router and DNS server and a lease time.

**Who does it today.** Nobody. Nothing in the core knows a subnet: no `subnet` or VLAN appears in `crates/` at all. The REST design says a group's subnet is "allocated automatically" (`docs/design/rest-api.md:27`, `:45`). The prototype on `prototype/hal-hooks` carried a subnet per group (`org.wrenway.hal.Networks1.varlink`: `Network (group, vlan, subnet)`). v8 dropped it.

**What v8 says.** The networks area carries only the WAN port (`crates/hal/src/areas/networks.rs:3-12`). The DHCP area carries only the ports it serves (`crates/hal/src/areas/dhcp.rs:3-10`). No pool, no address, no reservations, no options.

Two things depend on the subnet:
- the scan's range (gap 11), which is a command-line option "until the core decides the networks itself" (`crates/core/src/main.rs:55-59`; `crates/core/src/scan.rs:20-21`);
- the certificate's addresses (gap 6).

Every port also runs a DHCP client, so the core can pick the WAN (`crates/hal/src/areas/networks.rs:6-7`; `docs/design/first-boot.md:63`). A LAN port therefore holds the box's own address, serves DHCP, and listens as a client at once. The HAL must not take a lease from its own server. This isn't said.

**Where it would naturally live.** Candidates: the core decides the subnet and hands it over in the networks area (as the prototype did), and the DHCP area gains the pool; or the HAL picks a fixed LAN subnet per platform for the alpha and reports it, for the scan and the certificate. A LAN subnet that clashes with the WAN lease (both in the same private range) needs someone to notice.

## 6. HTTPS on the LAN addresses the certificate covers

**What the box must do.** Serve HTTPS with a certificate that covers `router.local`, `router.home.arpa` "and the LAN addresses" (`docs/blueprint.md:81`).

**Who does it today.** The core covers the two names, `localhost` and the loopback addresses, and nothing else (`crates/core/src/web/certificate.rs:29-32`). It makes the certificate on its first start, before any network is known (`crates/core/src/main.rs:124-125`). It never replaces it (`docs/development.md:228`).

**What v8 says.** Nothing. The core has no LAN address to put in (gap 5).

**Where it would naturally live.** In the core, once it knows the LAN address. Either the address is fixed before the first start (so the first certificate can carry it), or adding it later means a new certificate, which the rule in `docs/development.md:228` forbids today. A browser that reaches the box by IP would warn about the name either way. Names are what the AI link uses (`docs/design/ai-link.md:49`).

## 7. Answering devices' DNS, `router.home.arpa`, and steering before Activate

**What the box must do.**
- Answer devices' DNS after Activate, so the internet works by name.
- Answer `router.home.arpa` with the box's LAN address (`docs/blueprint.md:80`). Names under `home.arpa` "are resolved using local resolvers on the homenet" and "MUST NOT be recursively forwarded" outside it (RFC 8375).
- Before Activate, answer the captive-portal probes of phones and computers so that gap 2 can catch them.

**Who does it today.** Nobody.

**What v8 says.** It assumes a DNS server: "Every device that isn't black-holed or paused reaches the appliance's DHCP and DNS" (`crates/hal/src/areas/reachability.rs:39-42`; also `internet_off.rs:8-10`). But v8 has no DNS area. `hal.md` lists one (filtering and Untrusted's logging, `docs/design/hal.md:32`), and the map puts it with map 4. The upstream servers to forward to come with the WAN lease, and `UpstreamLease` doesn't carry them (`crates/hal/src/observation.rs:79-95`). The HAL's own DHCP client knows them.

**Where it would naturally live.** Candidates: a minimal DNS area for the alpha (forward to the WAN's servers, answer `router.home.arpa`, the first-boot steering), with filtering and logging left for map 4; or the HAL's standing behaviour on the platform, with no area until map 4; or no DNS on the box for the alpha, handing out the WAN's servers in DHCP. The last loses `router.home.arpa` and the steering. Before Activate the core decides who is steered (gap 1), so the steering can't be purely the HAL's.

## 8. `router.local` over mDNS

**What the box must do.** Announce `router.local` on the LAN, never on the WAN (`docs/blueprint.md:80`). The doorway sends every browser there (`crates/core/src/web/doorway.rs:19-24`).

**Who does it today.** Nobody. The core makes the certificate for the name (`crates/core/src/web/certificate.rs:29-32`) and announces nothing. The tests map the name to the loopback by hand (`docs/development.md:38`).

**What v8 says.** Nothing. `hal.md` mentions mDNS only as discovery between access groups, under Room to grow (`docs/design/hal.md:91`).

**Where it would naturally live.** An mDNS responder on the box, from the image: Avahi, or systemd-resolved with `MulticastDNS=` on the LAN links. It announces the host name, so the image sets the host name to `router`. Which links are LAN changes with the WAN pick (`docs/design/first-boot.md:63-66`), so the HAL, which knows the WAN, would keep the responder off it. A second Wrenway behind the first, both answering as `router.local`, is a known open case (`docs/blueprint.md:123`).

## 9. NAT out of the WAN, one default route, and the internet check per port

**What the box must do.**
- Forward routed devices' traffic out of the WAN with masquerade, and turn on IP forwarding.
- Keep one default route, through the WAN's gateway. Every port runs a DHCP client, and each lease may name a gateway (`crates/hal/src/observation.rs:83-85`), so the other ports' leases must not install routes or DNS servers.
- Run the internet check on every port with a lease, not only the WAN: `UpstreamLease.internet` is per port (`crates/hal/src/observation.rs:87-94`). The core picks the WAN from the first lease that reaches the internet (`docs/design/first-boot.md:64`). That needs a check bound to each port and its gateway, beside the main routing table.

**Who does it today.** Nobody.

**What v8 says.** Partly, by implication. The WAN is "what the appliance routes out through" (`crates/hal/src/areas/networks.rs:10-11`), and a group's `internet` says whether its devices reach the internet (`crates/hal/src/areas/reachability.rs:37-38`). Masquerade, forwarding and the routing table are left to the HAL. The check "opens HTTPS to the host of the release manifest" (`crates/hal/src/observation.rs:88-89`; `docs/design/first-boot.md:71`). No release manifest exists yet (`docs/blueprint.md:114`), and nothing tells the HAL its host.

**Where it would naturally live.** NAT, forwarding and routing are the HAL's job from the WAN port (no business logic in it). The check's host is a fact of the release, so either a constant built into the HAL and image, or something the core hands over.

## 10. The box's own traffic, and hardware addresses in no list

**What the box must do.**
- Let the box's own traffic out and its answers back: NTP (gap 13), the internet check (gap 9), its own DNS lookups, and the scan (gap 11). The firmware check "is the router's own traffic, not the device's" (`docs/design/first-boot.md:55`).
- Decide what happens to a hardware address no list names: a device whose lease the core hasn't heard yet, or a switch with a fixed address that never asked for one.

**Who does it today.** Nobody.

**What v8 says.** Reachability is all about devices. "Every device is either in one of `groups` or in `black_hole`" (`crates/hal/src/areas/reachability.rs:6`). Nothing covers the box's own connections. Nothing covers an address in no list. A switch with a fixed address is unknown until a scan finds it. The black hole drops "everything" a device sends, which would include its answers to the box (gap 11).

**Where it would naturally live.** A standing rule of the HAL (the box's own outgoing connections and their answers always pass; addresses in no list get a default), written into the contract's comments. Or a field in the reachability area for the default.

## 11. The scan reaching the LAN from the box

**What the box must do.** Send SNMP to UDP port 161 of every LAN address, and get the answers back (`docs/design/first-boot.md:26`).

**Who does it today.** The core, with what it is told on the command line: `--scan-range` (`127.0.3.0/24` unless given) and `--snmp-port` (`1161` unless given) (`crates/core/src/main.rs:55-64`; `docs/development.md:85`). The client binds `0.0.0.0` on any port, so it needs no privilege for port 161 on the far side (`crates/snmp/src/client.rs:40-48`).

**What v8 says.** Nothing. "Discovery is the core's, not the HAL's" (`crates/core/src/scan.rs:4-5`). That is fine. What's missing:
- **The range.** It must be the LAN subnet (gap 5). Today an image would have to pass it on the command line, and it would go stale if the subnet changes.
- **The answers.** Before Activate every device the core has seen is black-holed (`crates/core/src/derive/reachability.rs:12-16`). A switch or access point on DHCP is first a seen device. Its SNMP answer to the box then comes from a black-holed address, which v8 says to drop with no answer. The core's comment counts on a switch being in its own group "since the appliance reads it over SNMP" (`:23-26`). But a switch becomes infrastructure only after the scan has read it. The first read is the problem. This depends on gap 10.
- **Presence.** The HAL reports presence from the neighbour table (`crates/hal/src/observation.rs:47-52`). A sweep makes the kernel ask for every address, which leaves incomplete and failed neighbour entries. Only reachable entries mean online, and the contract doesn't say so.

**Where it would naturally live.** The range, from wherever the subnet comes from (gap 5). The answers, from gap 10's rule. The presence rule, as a line in the observation's comment.

## 12. The box's time zone

**What the box must do.** Tell the time of day in the household's zone, so a schedule's "21:00" is 21:00 at home (`crates/hal/src/time.rs:23-27`).

**Who does it today.** Nobody sets it. The HAL reads it: "the OS's own setting on a real box" (`docs/development.md:224`). The simulator takes the computer's zone (`crates/simulator/src/world.rs:89-91`). No REST resource, wizard page or contract call sets it.

**What v8 says.** Read only. `ClockReading.zone` is an IANA name from the HAL (`crates/hal/src/time.rs:28-35`), and the HAL must send a reading "whenever ... the box's time zone changes" (`crates/hal/src/areas/alarm.rs:9-10`).

On Debian the zone is `/etc/localtime`, set through systemd-timedated's `SetTimezone()`, which needs the polkit action `org.freedesktop.timedate1.set-timezone` (org.freedesktop.timedate1(5)). That is privileged, so only the HAL could do it. The HAL "keeps nothing between boots" and the store is "the only source of truth" (`docs/design/hal.md:11`). A zone set on the OS would be state outside the store, on an image whose root is read-only (`docs/blueprint.md:71`).

**Where it would naturally live.** Candidates: the zone in the store, handed to the HAL as part of the clock (an area, like the alarm), with the HAL applying it at each boot; or a fixed zone built into the image for the alpha. Asking the owner for it is a UI question for the grilling, not here.

## 13. NTP, and whether the clock is synced

**What the box must do.** Set its clock from NTP over the WAN, and tell the core when the clock jumps.

**Who does it today.** Nobody. The image would run systemd-timesyncd. It takes its servers from `timesyncd.conf` and from DHCP on links that systemd-networkd manages, steps the clock on large offsets, and saves the time to disk on each sync (systemd-timesyncd(8)). It touches `/run/systemd/timesync/synchronized` after each sync (same page).

**What v8 says.**
- **Jumps: yes.** The HAL sends a reading when its clock jumps, "such as when NTP sets it" (`crates/hal/src/areas/alarm.rs:9-10`). On Linux, a timer armed with `TFD_TIMER_CANCEL_ON_SET` fails its read with `ECANCELED` when the real-time clock "undergoes a discontinuous change" (timerfd_create(2)). That fits the alarm.
- **Synced: no.** `hal.md` says the clock area gives "whether it is synced" (`docs/design/hal.md:37`). `ClockReading` has only the time and the zone (`crates/hal/src/time.rs:28-35`). A box that booted without network shows the RTC's time, and the core can't tell. The confirm window and schedules run on that clock.
- **NTP traffic** is the box's own (gap 10).

**Where it would naturally live.** NTP itself, in the image. "Synced" as a field of `ClockReading`, if the core needs it for the alpha.

## 14. Printed port numbers to kernel interfaces, links up and down

**What the box must do.** Map "port 1" and "port 2", as printed on the box, to the kernel's interfaces. The alpha's box has one on-board NIC and a USB NIC as its second port (#65). It also tells "no cable" from "cable but no internet" (`docs/design/first-boot.md:20`).

**Who does it today.** Nobody. The simulator names ports 1 to 4 (`crates/simulator/src/world.rs:18-20`).

**What v8 says.** Numbers only, everywhere. The handshake lists the box's ports "by the numbers printed on it" (`crates/hal/src/lib.rs:52-56`). The networks, DHCP and upstream observations name ports by number. The mapping is left to the HAL, which is per hardware model (`docs/design/hal.md:15`). The mapping has three problems:
- **Names.** systemd's default policy is `NamePolicy=keep kernel database onboard slot path` (`99-default.link`; systemd.link(5)). The on-board NIC gets an onboard or path name. A USB NIC gets a path name that follows the USB socket, or, under a MAC-based policy, `enx` and its hardware address, which "will change when the hardware is replaced" (systemd.net-naming-scheme(7)). A USB NIC has no printed number, so the image or the HAL decides which socket is port 2. A `.link` file can match by `Path=` and set `Name=` (systemd.link(5)).
- **Ports that come and go.** A USB NIC can be unplugged. The handshake's ports are read once per connection (`crates/core/src/engine.rs:1369`).
- **Links.** `hal.md` lists "links up and down" on the observation stream (`docs/design/hal.md:39`). v8's observation has none (`crates/hal/src/observation.rs:11-27`). An absent upstream lease means "no cable, the cable was pulled, or the far end is a device" (`:71-72`). So the check page can't say "no cable" for sure.

**Where it would naturally live.** The mapping, in the image (`.link` files per hardware model) or as a table in the HAL per model. A link observation and ports that change after the handshake, in the contract, if the alpha needs them.

## 15. The DHCP server's leases across a reboot

**What the box must do.** Keep a device on the same address across a reboot where it can. The core tells a device by its source address and its latest lease (`docs/development.md:219`).

**Who does it today.** Nobody.

**What v8 says.** Two rules pull apart. "The HAL keeps nothing between boots" (`docs/design/hal.md:11`). But "converge, don't reload" means leases survive (`docs/design/hal.md:10`). That holds within a run. Across a reboot, a DHCP daemon keeps its own lease file on `/var`. The contract doesn't say whether that file counts as state the HAL keeps. Reservations come from the core and aren't in v8 (gap 5).

**Where it would naturally live.** A sentence in `hal.md` saying whether a daemon's own lease file is allowed. Or reservations from the core in the DHCP area, so the store holds the truth.

## Not gaps

These were checked and v8 carries them well enough for the alpha:
- **Internet off with an end time** the HAL keeps by itself (`crates/hal/src/areas/internet_off.rs`).
- **Rate limits** per device by hardware address (`crates/hal/src/areas/rate_limits.rs`). The tc details are the HAL's.
- **The alarm** and clock readings on the observation stream (`crates/hal/src/areas/alarm.rs`).
- **Leases** reported to the core (`crates/hal/src/observation.rs:97-107`).
- **The HAL's socket** as a Unix socket, which the core reaches by path (`crates/core/src/main.rs:38-41`). Its unit, owner and permissions are the map's separate "HAL as a process on the image" question.
