# Port forwarding and UPnP

Research for [#414](https://github.com/aquamoth/wrenway/issues/414), and for [#377](https://github.com/aquamoth/wrenway/issues/377) where the two meet. Read on 2026-12-24. Facts and options only: what Wrenway does is decided on the issue.

**How sure:** a claim with a link was read there, unless it is marked. **[E]**: read only as a search engine's excerpt of that page, which refused to load. **[2nd]**: a secondary source, such as a forum or a guide. **[I]**: our own inference. Nothing was run, and no console was tested.

**Left out:** makers and software from China (TP-Link, Huawei, Xiaomi and others), by the owner's rule.

## In short

- **Only a server at home really needs an open port:** a game server the household hosts, a web server, a NAS or media server reached without a relay, a WireGuard server. Calls, cameras with a cloud, and games on a relay need none.
- **Consoles work without one, with limits.** On plain NAT we expect the middle type (Moderate, Type 2, B): most matches work, hosting and strict opponents may not [I]. A console gets better by itself only with UPnP. A forward by hand does the same for one console.
- **Manual forwards and UPnP solve different problems.** A forward is a choice the owner makes once, for a server. UPnP is a permission: devices then open what they like, when they like.
- **Public advice is to have UPnP off** (NSA, CISA, UK NCSC, Canada's Cyber Centre). Half of the routers looked at ship it on all the same.
- **With today's safeguards** (LAN only, own address only, ports from 1024, leases that end) the old attacks from outside are gone. What stays: a hacked device at home can make itself reachable.
- **The ready-made package, miniupnpd, doesn't fit our HAL as it is.** It writes nftables itself, with a privilege that can't be limited to its own chain. NAT-PMP and PCP are small enough to write ourselves; UPnP's IGD is larger, and is the one consoles speak.
- **Without a public address nothing of this works,** and the router can tell from its own WAN address in the usual cases.

## What needs an open port

| What | Without an open port |
| --- | --- |
| A game server at home (Palworld, Minecraft Java [2nd], Valheim without crossplay) | Not reachable. [Palworld](https://docs.palworldgame.com/getting-started/requirements) needs UDP 8211. [Valheim](https://valheimgame.com/support/a-guide-to-dedicated-servers/) needs 2456–2457, but none with crossplay, which uses a relay |
| A web server | Not reachable |
| A WireGuard server | Not reachable: it needs one UDP port [I] |
| Plex | [Works through a relay](https://support.plex.tv/articles/216766168-accessing-a-server-through-relay/) at 2 Mbit/s at most [E]. Tries UPnP and NAT-PMP first [E] |
| Jellyfin | Its docs call direct forwarding ["not recommended!"](https://jellyfin.org/docs/general/post-install/networking/) and list a VPN |
| Home Assistant | [Its paid link](https://www.home-assistant.io/docs/configuration/remote/) needs none; else a forward or a VPN |
| A Synology NAS | [QuickConnect](https://global.download.synology.com/download/Document/Software/WhitePaper/Os/DSM/All/enu/Synology_QuickConnect_White_Paper_enu.pdf) goes direct, by hole punching, then by relay |
| BitTorrent | Downloads work; seeding suffers ([RFC 7021](https://www.rfc-editor.org/rfc/rfc7021.txt), measured behind a provider's NAT) |
| PC games on Steam's, Epic's or Unity's network | Work: [Steam](https://partner.steamgames.com/doc/features/multiplayer/steamdatagramrelay) and [Unity](https://docs.unity.com/en-us/relay/relay-servers) relay, [Epic](https://dev.epicgames.com/docs/epic-online-services/multiplayer/nat-p2p-interface/p2p-guide/customize-settings) relays when a direct path fails |
| Calls (Meet, Teams, Zoom, FaceTime, WhatsApp) | Work: none was found that asks a home for a forward |
| Cameras | [Axis](https://www.axis.com/technologies/axis-secure-remote-access) goes by its own servers [E]. No maker of consumer cameras was checked |

### Consoles, and what the player sees

| | Good | Middle | Bad |
| --- | --- | --- | --- |
| [Xbox](https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/live/xsapi-c/multiplayer_c/enums/xblnetworkaddresstranslationsetting?view=gdk-2610) | Open: connects with any console | Moderate: with Moderate or Open | Strict: with Open only |
| PlayStation ([PS4 manual](https://manuals.playstation.net/document/en/ps4/settings/nw_test.html); no PS5 page found) | Type 1: no router | Type 2: behind a router | Type 3: talking to other consoles may be impossible |
| [Switch and Switch 2](https://en-americas-support.nintendo.com/app/answers/detail/a_id/22541/) | A: preferred | B: works with most. C: trouble with stricter ones | D: with A only. F: with nobody |

- **Plain Linux NAT keeps a device's port** where it can and reuses its mapping ([kernel](https://raw.githubusercontent.com/torvalds/linux/master/net/netfilter/nf_nat_core.c)), but lets in only replies. So consoles should show the middle type [I]. One forum user got B this way [2nd].
- **Two consoles of the same kind** can want the same port. Several modern Xboxes do well with UPnP or PCP; several PlayStations can be a problem, since they don't try another port ([Netgate](https://docs.netgate.com/pfsense/en/latest/recipes/games.html) [2nd]). A manual forward can serve only one of them on a port.
- **Nintendo took down its advice to forward ports:** the [article](https://en-americas-support.nintendo.com/app/answers/detail/a_id/22272) says it is no longer available.

### Who asks for a port by itself

| | UPnP | NAT-PMP or PCP |
| --- | --- | --- |
| [Xbox](https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/networking/xnetworking/functions/xnetworkingquerypreferredlocaludpmultiplayerportasyncresult) | yes | not found |
| PlayStation 5 | yes [2nd] | not found |
| Switch, Switch 2 | apparently not [2nd] | not found |
| [Apps on macOS and iOS](https://raw.githubusercontent.com/apple-oss-distributions/mDNSResponder/main/mDNSShared/dns_sd.h) | yes | yes |
| [Tailscale](https://tailscale.com/blog/how-nat-traversal-works) (on a device at home; Wrenway's own plugin leaves it out) | yes | yes |
| [Syncthing](https://docs.syncthing.net/users/config.html), [Transmission](https://github.com/transmission/transmission/blob/main/docs/Port-Forwarding-Guide.md), Plex [E] | yes | NAT-PMP |

**So NAT-PMP and PCP alone help no console we know of.** The clean protocols serve computers; UPnP's IGD serves consoles too.

## UPnP IGD, NAT-PMP and PCP

| | UPnP IGD | NAT-PMP ([RFC 6886](https://www.rfc-editor.org/rfc/rfc6886.txt)) | PCP ([RFC 6887](https://www.rfc-editor.org/rfc/rfc6887.txt)) |
| --- | --- | --- | --- |
| How it talks | Multicast search, XML and SOAP over HTTP | Small UDP messages | Small UDP messages |
| Open a port to another device | [Version 1](http://upnp.org/specs/gw/UPnP-gw-WANIPConnection-v1-Service.pdf): yes. [Version 2](http://upnp.org/specs/gw/UPnP-gw-WANIPConnection-v2-Service.pdf) advises own address only, unless signed in | No | Only with an option that homes should refuse |
| Ends by itself | v1: may last forever, and most ask for that. v2: a week at most | Yes, two hours advised | Yes, a day at most advised |
| Says what it is for | Free text, chosen by the device | No | No |
| Proof of who asks | None in practice | The sender's address | The sender's address |

**One is limited to the asker's address, not to its needs.** None lets the router know which app asked, or whether a person wanted it.

### Known abuse

| What happened | Today, with the safeguards |
| --- | --- |
| UPnP answered on the internet side: [80 million addresses in 2013](https://www.rapid7.com/blog/post/2013/01/29/security-flaws-in-universal-plug-and-play-unplug-dont-play/) | Gone: answer on the LAN only |
| [45,113 routers with rules injected](https://www.akamai.com/blog/security/upnproxy-eternal-silence) from outside, to file sharing behind them | Gone the same way |
| A web page making the browser ask ([2008](https://www.gnucitizen.org/blog/hacking-the-interwebs/)) | Mostly gone: Flash is dead, and the server refuses a host name it doesn't know |
| [CallStranger](https://nvd.nist.gov/vuln/detail/CVE-2020-12695), 2020: the router made to send elsewhere | Gone: send events only to the asker, or none |
| Malware at home opening a port: [Conficker](https://www.usenix.org/legacy/event/leet09/tech/full_papers/porras/porras_html/index.html), [Qakbot](https://grahamcluley.com/universal-plug-n-pwn-pinkslipbot-malware-exploits-upnp-help-steal-credentials/) | **Stays.** It can make its own device reachable, on a high port |
| Bugs in the server itself (miniupnpd: remote code in 2013, more in 2017, 2019 and [2026](https://security-tracker.debian.org/tracker/source-package/miniupnpd)) | Stays, from the LAN only |
| The description shown unescaped in a web UI ([CVE-2026-61875](https://nvd.nist.gov/vuln/detail/CVE-2026-61875)) | Ours to get right |

The limit to ports from 1024 must hold for the device's own port too: otherwise outside 40000 may lead to its port 22.

## What other routers do

### Manual forwards

| Router | Aimed at | Follows the device |
| --- | --- | --- |
| [eero](https://eero.com/support/articles/how-do-i-set-up-port-forwarding) | a device | yes, with a reserved address |
| [Firewalla](https://github.com/firewalla/firewalla/blob/master/extension/portforward/portforward.js) | a device, by hardware address | yes; may also expire or keep a schedule |
| [Nest Wifi](https://support.google.com/googlehome/answer/6274503?hl=en) | a device | not found |
| [FRITZ!Box](https://assets.avm.de/files/docs/fritzbox/fritzbox-7590/fritzbox-7590_man_en_GB.pdf) | a device | a separate setting |
| UniFi [2nd], [ASUS](https://www.asus.com/support/faq/1037906/), [Linksys](https://support.linksys.com/kb/article/394-en/), OpenWrt, [OPNsense](https://docs.opnsense.org/manual/nat.html), [pfSense](https://docs.netgate.com/pfsense/en/latest/nat/port-forwards.html), MikroTik | an address | no: reserve it yourself |

Reaching the service at home by the public address works on [Nest Wifi](https://support.google.com/googlehome/answer/6274503?hl=en) and by default on OpenWrt; OPNsense and pfSense make it a choice.

### Ports opened by devices

| Router | From the start | Per | What it shows |
| --- | --- | --- | --- |
| [eero](https://eero.com/support/articles/what-are-the-advanced-networking-settings), [Nest Wifi](https://support.google.com/googlehome/answer/6274337?hl=en) | on | home | Nothing. Google: "you don't know which devices or applications have asked" |
| [Netgear](https://kb.netgear.com/24306/How-do-I-enable-Universal-Plug-and-Play-UPnP-on-my-NETGEAR-router) | on | home | A table of ports and addresses |
| ASUS [2nd], Linksys EA series [E] | on | home | not found |
| UniFi [2nd] | off | network | not found |
| **FRITZ!Box** [2nd] | off | **device** | Which devices may, and how many ports each has open [E] |
| **[Firewalla](https://github.com/firewalla/firewalla/blob/master/sensor/UPNPSensor.js)** | not found | network [E] | **An alert for each new port** |
| [OpenWrt](https://github.com/openwrt/packages/blob/master/net/miniupnpd/files/upnpd.config), [OPNsense](https://github.com/opnsense/plugins/tree/master/net/upnp) | off, an add-on | chosen networks | A list; OpenWrt closes one at a time, OPNsense all |
| [MikroTik](https://manual.mikrotik.com/docs/firewall-and-quality-of-service/upnp/) | off | chosen networks | Rules with the asker's address and text |

No product was found to show since when a port is open.

### Official advice

- **UPnP off:** [NSA](https://media.defense.gov/2023/Feb/22/2003165170/-1/-1/0/CSI_BEST_PRACTICES_FOR_SECURING_YOUR_HOME_NETWORK.PDF); [CISA](https://www.cisa.gov/news-events/news/home-network-security), unless there is a specific need; [UK NCSC](https://www.ncsc.gov.uk/sites/default/files/pdfs/publication/smart-security-cameras-using-them-safely-in-your-home.pdf), which notes that games may break; [Canada's Cyber Centre](https://www.cyber.gc.ca/en/guidance/universal-plug-play-itsap00008).
- **Germany's rules for home routers** ([BSI TR-03148](https://www.bsi.bund.de/SharedDocs/Downloads/DE/BSI/Publikationen/TechnischeRichtlinien/TR03148/TR03148.pdf?__blob=publicationFile&v=4)) say no forwards from the start, and that the router must show the ones the user set. They don't name UPnP.
- **The other side:** [pfSense's docs](https://docs.netgate.com/pfsense/en/latest/services/upnp.html) call these services insecure by nature, but also say that forwards made by hand tend to be too wide and are always open, where a device's may go when it is done.

## Without a public address

- **When:** another router in front (a private WAN address), or a provider that shares addresses (100.64.0.0/10, [RFC 6598](https://www.rfc-editor.org/rfc/rfc6598.txt)). Then no opening here is reachable, unless the router in front forwards too.
- **How the router knows:** from its own WAN address. A provider that shares addresses from another range goes unseen, unless something outside is asked which address it sees (STUN), which tells an outside service that we exist. miniupnpd refuses to open ports on a private WAN address by default ([config](https://raw.githubusercontent.com/miniupnp/miniupnp/master/miniupnpd/miniupnpd.conf)).
- **What the owner can do:** put the router in front in bridge mode, ask the provider for an address of one's own, or use a VPN such as our Tailscale plugin, which needs no opening.
- **How common on fixed lines:** no current number found. In 2017, 10% of the 60-odd European and US providers tested shared addresses to some extent ([CAIDA](https://www-old.caida.org/publications/papers/2017/tracking_big_nat_across/)).
- **IPv6** has no NAT, but its firewall needs an opening the same way. Wrenway has no IPv6 yet.

## How it fits Wrenway

### What is there

- Nothing is let in from the WAN: `inet` `input` and `forward` drop all but replies (`crates/debian-hal/src/render/nftables.rs`). No kind of opening exists in the contract.
- `docs/design/hal.md`, "Room to grow", leaves room for "ways in from the internet (port forwards, exposed services) with a registry of who uses which port".
- [`docs/blueprint.md`](../blueprint.md), map 4, puts "UPnP and NAT-PMP/PCP per access group" on the access group's page.
- [#32](https://github.com/aquamoth/wrenway/issues/32) suggests two primitives in the HAL, `Exposure1` (a port on the router itself) and `PortForward1`, with one registry, and UPnP/PCP as a feature of the HAL rather than a plugin.
- A plugin never talks to the HAL: it asks the core ([`docs/design/plugins.md`](../design/plugins.md)). So a WireGuard server's port goes core to HAL by the same way as a forward.
- A home router's own hardware runs no plugins ([ADR 0019](../adr/0019-a-home-routers-own-hardware-runs-openwrt-underneath.md)), so what is a plugin isn't there.

### What a forward touches [I]

- **Following a device.** The core knows a device by its hardware addresses and hears its leases. A device in another group gets another address within minutes, since leases last 2 to 4. A forward that names the device can have the core hand the HAL its address of the moment. A fixed address needs the reservations the DHCP area leaves for later.
- **Pause and the Black hole** go by hardware address in the bridge, so they cut a forwarded connection already.
- **Internet off doesn't.** It cuts by the group's mark, which a device's own connections get; one that comes from the internet has none. It must be marked with its device's group. But the bridge table then asks whether that group reaches itself, which Visitors and Untrusted don't, so a forwarded connection needs a rule of its own there.
- **Closing a port at once.** Replies pass before anything else, so an open connection outlives its forward. Either the HAL ends it in the connection table (the `conntrack` tool is only in the debug image), or a rule checks each packet of a forwarded connection against the forwards there are now.
- **From home by the public address.** Devices in different groups have different subnets, so the redirect alone is enough. In the same subnet the router must also put its own address as the sender, and the server then sees the router, not the device. Between groups the `to_<id>` chains would still refuse a group that doesn't reach the server's.
- **What the server sees from the internet** is the visitor's real address.

### Who speaks UPnP and PCP

| Way | For | Against |
| --- | --- | --- |
| **1. miniupnpd in a chain the HAL leaves alone** (as OpenWrt and pfSense do) | Least work; proven with consoles | It needs `CAP_NET_ADMIN`, which reaches the whole firewall ([#32](https://github.com/aquamoth/wrenway/issues/32), B1). The HAL no longer owns the whole ruleset. It knows addresses, not access groups |
| **2. miniupnpd in a network of its own**, the HAL copying what it opens | The package as it comes, without power over the firewall | It says yes before the HAL can say no. Its messages must be led in and out for every group's subnet |
| **3. miniupnpd with a firewall part of ours** (about 13 functions) | Its protocol code, our decisions | A C program of our own to build and patch, on two platforms |
| **4. Our own, in Rust** | One place decides, by device and group; short leases for all; no C parser | Consoles' quirks become ours to find. NAT-PMP and PCP are small; IGD adds the search, the XML and the SOAP (a Rust [simulator of it](https://github.com/erikh/upnpsim) takes about 1,400 lines) |

No Rust server ready for use was found: the crates are clients.

**miniupnpd** is by Thomas Bernard, [in Paris](https://github.com/miniupnp), BSD licence, [2.3.9 in Debian 13](https://tracker.debian.org/pkg/miniupnpd) and in OpenWrt 25.12. **Uncertain:** its second most active contributor since mid-2025 and one of Debian's two packagers state no location. Its caps on how long a port stays open cover PCP only ([source](https://github.com/miniupnp/miniupnp/blob/070420d/miniupnpd/pcpserver.c#L256)): a UPnP client gets a week. Its list of example STUN servers has one that seems to be Xiaomi's.

## Not found, or not checked

- Which NAT type each console shows behind Wrenway today. It takes a console to see.
- What a PlayStation 5 and a Switch 2 really send, from their makers. Whether consoles still fail with version 2 of IGD, as users [reported in 2017](https://forum.openwrt.org/t/miniupnp-with-igd2-not-compatible-with-consoles/2016) [2nd].
- FRITZ!Box's and Firewalla's settings as they come, from the makers themselves.
- Whether any router warns, as a forward is added, that there is no public address.
