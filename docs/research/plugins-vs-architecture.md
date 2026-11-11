# OPNsense and pfSense plugins against the proposed plugin architecture

Research date: 2026-11-11. Ticket: #32.

**Question.** Would the common OPNsense and pfSense plugins fit the plugin architecture proposed so far? Where do real plugins break it, so the model can change before it settles?

**How to read this.** Every claim links to a primary source: upstream code at a named tag or commit, or upstream docs. **[tested]** means I ran it myself on 2026-11-11. **[from source]** means I read it in upstream code or docs but did not run it. **[unverified]** means I found no primary source. Analysis and opinion are labelled as such. Terms follow `CONTEXT.md`: owner, household member, access group, Untrusted, plugin, HAL, revision, rollback.

**What was read.**

- OPNsense: `opnsense/plugins` at tag 26.7.9 (commit `a01a2e8`) and `opnsense/core` at 26.7.9.
- pfSense: `pfsense/FreeBSD-ports` on `devel` at commit `a621624`, where every `pfSense-pkg-*` lives.
- Upstream, for how each daemon behaves on Linux: cs-firewall-bouncer v0.0.38, miniupnpd 2.3.11, FRR 10.7.1, Suricata 8.0.8, the AdGuard Home wiki, Tailscale's docs, Zenarmor's docs, Linux v7.3.
- Prior art: Home Assistant's developer docs for apps (formerly add-ons) at commit `50b5188`.
- Tests ran in an unprivileged user and network namespace (`unshare -rn`) with nft 1.0.9 on a 7.0 kernel. Nothing on the host was changed.

**Popularity.** Neither project publishes install counts that I could find **[unverified]**. The survey therefore takes the ticket's list, which matches the plugins each project gives its own forum boards and documentation pages. Several of them are not plugins on OPNsense any more: WireGuard, Suricata (the IDS page), OpenVPN client export and DNS blocklists are in `opnsense/core` ([WireGuard models][opn-core-wg], [IDS template][opn-core-ids], [Export.xml][opn-core-ovpn-export], [blocklists.py][opn-core-blocklists]). AdGuard Home is in neither official catalogue; on OPNsense it comes from a third-party repository **[unverified]**.

## TL;DR

- **The declarative half of the model fits most plugins.** OPNsense already works this way: a plugin's `<name>_firewall($fw)` hook hands the firewall typed rules (FRR registers 20 `pass` rules) and the core renders them ([frr.inc][opn-frr-fw]). That is our "HAL part hands the HAL its contributions", and it works for every plugin whose rules follow from its settings. Only ddclient and Wake-on-LAN fit with no change at all; most need one of the changes below.
- **Six problems break the model as written:**
  1. **`CAP_NET_ADMIN` cannot be split.** The same capability guards routes and netfilter ([rtnetlink.c][k-rtnl-cap], [nfnetlink.c][k-nfnl-cap]). Any plugin daemon holding it in the host's network namespace can flush the HAL's tables **[tested]**. "The HAL is the only writer of netfilter" is a convention for Tailscale, FRR, miniupnpd and CrowdSec's bouncer, not a guarantee.
  2. **Daemons change the firewall at run time.** miniupnpd, ACME's HTTP-01 check, CrowdSec, Suricata's block list and pfBlockerNG all write rules or table entries while running. OPNsense gives them *anchors*, sub-rulesets they write themselves ([miniupnpd.inc][opn-upnp-fw], [acmeclient.inc][opn-acme-anchor]). A one-off contributions document can't express that.
  3. **The primitive hooks have no way in from the internet.** There is no exposure of an appliance port to the WAN, no port forward and no routes. A WireGuard or OpenVPN server, ACME, HAProxy, nginx, UPnP and FRR all need one of them.
  4. **Inline data-path plugins put a userspace process in every packet's path.** Suricata, Snort and Zenarmor do this through NFQUEUE on Linux. Without `bypass`, a stopped IPS drops every queued packet **[tested]**. With it, traffic flows uninspected **[tested]**. Flowtables (P2) blind them too.
  5. **Some plugins take over a function the HAL owns.** AdGuard Home binds port 53 and can serve DHCP ([wiki][agh-nosu]). pfBlockerNG edits the core's Unbound options and loads a Python module into the resolver ([pfblockerng.inc][pf-pfb-unbound]). Either way, per-group DNS policy and "fails alone" are both gone.
  6. **Some plugins want root, sudo or remote commands.** OPNsense's Zabbix agent can turn on `system.run[*]` together with `zabbix ALL=(ALL) NOPASSWD: ALL` ([zabbix_agentd.conf][opn-zabbix-run], [sudo_rules][opn-zabbix-sudo]): a remote root shell. Telegraf can run as root to read pf ([telegraf][opn-telegraf-root]).
- **Four more problems fit only after a change:**
  - large mutable state and external side effects don't belong in revisions (CrowdSec, ntopng, AdGuard Home, Tailscale's node identity, ACME);
  - plugins depend on each other and share certificates (ntopng needs Redis, ACME restarts its consumers);
  - several UIs are far too large for a phone-first UI: HAProxy's model has 673 typed fields, and pfBlockerNG is about 34,000 lines of PHP;
  - multicast relays deliberately cross access groups.
- **Prior art doesn't meet "fails alone" either.** OPNsense calls each plugin's firewall hook in-process with no `try` around the call ([plugins.inc][opn-core-plugins-fw]). Home Assistant comes closest: a capability list per app, a security rating, an authenticated "ingress" proxy for an app's own UI, a watchdog URL and backup excludes ([configuration.md][ha-conf], [security.md][ha-sec]).
- **For this project's niche, the plugins worth having are few:** Tailscale, WireGuard, dynamic DNS, UPnP/PCP for game consoles (as a HAL feature, not miniupnpd as shipped), mDNS between chosen groups, Wake-on-LAN, ad and tracker blocking (as DNS feeds, not a second resolver) and optional metrics exporters. HAProxy, nginx, FRR, Zabbix, Zenarmor and inline IPS fall outside it.

## The model under test, as rules

Labels used in the verdicts. From [Grilling: the HAL contract](https://github.com/aquamoth/wrenway/issues/16), [swappable HAL in Rust][swappable], [plugin OS components][plugin-os], [the hooks prototype][proto] and the owner's comment on [#31](https://github.com/aquamoth/wrenway/issues/31).

- **R1.** The HAL is a separate process with `CAP_NET_ADMIN`, and the only writer of netfilter.
- **R2.** The HAL's primitive hooks cover: networks and VLANs, reachability between access groups, internet off for a group, rate limits, DNS policy per group, DHCP, RADIUS answers, and counters. Feature hooks are optional, and the core has a base implementation of each.
- **R3.** Every external plugin part is a separate low-trust process. A failing plugin fails alone.
- **R4.** A plugin's HAL part serves a namespaced Varlink interface and hands the HAL firewall contributions, which the HAL validates.
- **R5.** OS components are signed sysext images on `/var`. Plugin daemons start after `boot-complete.target`. Nothing is installed with `apt`, and the image is read-only.
- **R6.** A plugin's settings are part of revisions and go through the 90 s confirm window. Its REST routes sit under `/api/v1/plugins/<plugin>/`.
- **R7.** There is no root shell outside developer mode.

## How OPNsense and pfSense let plugins reach the system

- **OPNsense: typed rules plus anchors.**
  - A plugin's `<name>_firewall($fw)` hook calls `registerFilterRule(priority, rule)` for static rules. FRR uses it for OSPF, BGP, BFD and RIP, and CrowdSec for four `block quick` rules ([frr.inc][opn-frr-fw], [crowdsec.inc][opn-crowdsec-fw]) **[from source]**.
  - For rules that change at run time, a plugin calls `registerAnchor()`, and its daemon or script then loads the anchor with `pfctl -a`. ACME, miniupnpd, Zabbix agent, relayd and ftp-proxy all do this ([acmeclient.inc][opn-acme-anchor], [miniupnpd.inc][opn-upnp-fw], [zabbixagent.inc][opn-zabbix-fw]) **[from source]**.
  - Hooks run in-process. `plugins_firewall()` guards the `include` of each plugin file with `try`, but not the call of its hook, so nothing there catches an exception one plugin throws while the ruleset is built ([plugins.inc][opn-core-plugins-fw]) **[from source]**. Plugin back ends run through configd, which runs as root **[unverified]**.
- **pfSense: packages edit the core's own config.** pfBlockerNG reads and rewrites `unbound/custom_options` in the core config ([pfblockerng.inc][pf-pfb-unbound]). It creates aliases and calls the core's `filter_configure()` ([pfblockerng.inc][pf-pfb-filter]). Suricata and Snort write blocked hosts into the shared pf table `snort2c` ([suricata_defs.inc][pf-suricata-table], [snort.inc][pf-snort-expire]) **[from source]**. There is no contract beyond the PHP functions.
- **Analysis.** OPNsense's split, static typed rules plus a runtime sub-ruleset the plugin owns, is the right shape. Its flaw is that the plugin writes the anchor with root rights, so nothing confines it to its own anchor. Our version must keep the split but put the HAL between the plugin and the kernel (B1, B2).

## The survey

Verdicts: **fits** (the model as written works), **fits with a change** (works once the named change is made), **breaks** (the plugin as shipped contradicts a rule; it might fit after a change). "B" numbers are the breaking problems below. Evidence for each row is in the notes after the table.

| Plugin | What it does | Hooks it needs | OS components and privileges | Data path / replaces a HAL function | UI | Config and state | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **WireGuard** | VPN tunnels; road warrior or site to site | networks (a `wg` interface), reachability for the tunnel's group, inbound UDP from the WAN | none; kernel and networkd | no / no | small: peers, keys, QR | private keys are secrets | **fits with a change**: inbound exposure (B3) |
| **Tailscale** | mesh VPN, subnet router, exit node | its interface as a group, policy routes, firewall rules handed to the HAL | sysext; `CAP_NET_ADMIN` for TUN, routes and rules, or none in userspace mode | no / no, with `--accept-dns=false` | small: login, routes, exit node | auth key is a secret; node identity is state | **fits with a change**: privileges (B1), identity state (B7) |
| **OpenVPN client export** | builds client bundles for an OpenVPN server | reads the server's CA, certificates and keys | none extra | no / no | small: one page | none of its own; reads keys | **fits with a change**: dependency on the server and the certificate store (B8); the server itself needs B3 |
| **ACME** | Let's Encrypt certificates by HTTP-01, TLS-ALPN-01 or DNS-01 | temporary WAN port 80 redirect; cert store; restart of consumers | sysext (acme.sh or similar); a listener on 80 | no / partly: it can replace the appliance's own certificate | large: 426 model fields | DNS API secrets, account keys and certificates are state | **breaks**: runtime redirect (B2), WAN port 80 (B3), state (B7), consumers (B8) |
| **HAProxy** | reverse proxy and load balancer | listeners on WAN 80/443; certificates | sysext; binds low ports | no / no | very large: 673 model fields | config big but declarative; stats | **breaks**: WAN listener and port clash with management (B3); UI (B9) |
| **nginx** (and Caddy) | web server, reverse proxy, WAF | as HAProxy | sysext; binds low ports | no / no | large: 380 model fields | as HAProxy | **breaks**: as HAProxy (B3, B9) |
| **FRR** | OSPF, BGP, RIP, BFD | a routes area; firewall rules for the protocols | sysext; zebra needs `NET_ADMIN`, `SYS_ADMIN`, `NET_RAW` | no / yes: routing, which no HAL area owns | large: 240 model fields | config declarative; routes are runtime | **breaks**: privileges (B1), no routing area (B3), P10 |
| **CrowdSec** | log-driven ban lists, shared community lists | a block set the HAL rules reference; log access | sysext; the bouncer writes nft itself | no / no | small in OPNsense: 11 fields; console in vendor cloud | decisions DB, machine credentials | **breaks** as shipped (B1, B2); fits once sets are HAL-owned, plus B7 |
| **Zenarmor** | closed-source L7 firewall and filtering | inline queue on every interface | vendor packages; netmap module or NFQUEUE | **yes**: inline / overlaps DNS-style filtering | large, own UI; vendor cloud | reports DB | **breaks**: data path (B4), closed, vendor cloud |
| **Suricata** | IDS or inline IPS | an NFQUEUE rule in the HAL's forward path, or a block set | sysext; `CAP_NET_ADMIN` and `CAP_NET_RAW` for NFQUEUE [unverified] | **yes**: inline / no | very large on pfSense: ~27k lines of PHP | rule feeds, EVE logs | **breaks** as shipped (B4); fits with an inspection hook |
| **Snort** | IDS or inline IPS | as Suricata | as Suricata | **yes** / no | very large: ~26k lines | as Suricata | **breaks**: as Suricata (B4) |
| **pfBlockerNG** | IP and DNS block lists, GeoIP, block page | DNS policy and firewall sets fed with lists | lighttpd, a virtual IP for the block page, a Python module inside Unbound | no / **yes**: rewrites the resolver's config | very large: ~34k lines | lists of up to millions of entries | **breaks**: replaces DNS (B5), runtime tables (B2), UI (B9). Its *function* fits as feeds |
| **AdGuard Home** | filtering DNS resolver with its own UI; optional DHCP | DNS and DHCP areas | binary; `CAP_NET_BIND_SERVICE`, `CAP_NET_RAW` | no / **yes**: DNS on port 53, optionally DHCP | own web app | query log and statistics files | **breaks**: replaces DNS (B5), state (B7), own UI (B9) |
| **ntopng** | flow and traffic analysis | read-only packet capture on chosen interfaces | sysext; `CAP_NET_RAW` [unverified]; needs Redis | passive only / no | own web app | Redis plus a time-series DB in `/var/db/ntopng` | **fits with a change**: state (B7), Redis dependency (B8), ingress UI (B9) |
| **ddclient** | dynamic DNS updates | WAN address from the observation stream | sysext; unprivileged | no / no | small: 25 fields | provider passwords are secrets | **fits** (secrets per B7) |
| **Telegraf** | metrics agent | read-only counters, including firewall | sysext; optionally root to read pf | no / no | medium | output credentials are secrets | **fits with a change**: read-only observation API instead of root (B6) |
| **Netdata** | live monitoring with its own UI | read-only system and network metrics; a listener | sysext; helper plugins want extra capabilities [unverified] | no / no | own web app; vendor cloud claim | its own database | **fits with a change**: privileges (B6), state (B7), ingress UI (B9) |
| **node_exporter** | Prometheus host metrics | a listener reachable from chosen groups | sysext; unprivileged | no / no | tiny: address and port | none | **fits with a change**: a port claim (B3) |
| **Zabbix agent** | monitoring agent, optional remote commands | a listener; outbound to a server | sysext; optional `sudo` to root | no / no | medium | PSK secrets | **breaks**: remote root commands (B6) |
| **Wake-on-LAN** | sends magic packets to sleeping devices | send on a group's interface | none or `CAP_NET_RAW` [unverified] | no / no | tiny: pick a device | none | **fits**, best as a HAL verb |
| **iperf** | speed test server | a listener reachable from chosen groups | sysext; unprivileged | no / no | tiny | none | **fits with a change**: a port claim (B3) |
| **Avahi / mdns-repeater** | relays mDNS between networks | listeners on several groups' interfaces | Debian package in a sysext; unprivileged | no / crosses group separation | tiny | none | **fits with a change**: cross-group discovery as group policy (B10) |
| **UPnP IGD / NAT-PMP / PCP** (miniupnpd) | lets devices open their own port forwards | runtime port forwards from the WAN | sysext; writes nft itself (`NETLINK_NETFILTER`) | no / yes: port forwarding, which no HAL area owns | small | mappings are runtime state | **breaks**: writes netfilter (B1), runtime rules (B2), no port forwards (B3) |

### Evidence per plugin

- **WireGuard.** Core in OPNsense ([models][opn-core-wg]), a package on pfSense ([pfSense-pkg-WireGuard][pf-wg]). [plugin-os-components][plugin-os] found it needs no OS component on Debian because networkd drives it **[from source]**.
- **Tailscale.**
  - OPNsense registers `tailscale0` as a volatile device that can't be configured ([tailscale.inc][opn-tailscale-dev]). It stores a pre-auth key in the config ([Authentication.xml][opn-tailscale-key]) **[from source]**.
  - pfSense keeps `tailscaled.state` in a state directory of its own, outside `config.xml` ([tailscale_common.inc][pf-tailscale-state]) **[from source]**.
  - Netfilter modes and routing were tested in [plugin-os-components][plugin-os].
  - Userspace mode needs no TUN device ([userspace networking][ts-userspace]), and subnet routers and exit nodes still work in it ([kernel vs netstack][ts-netstack]) **[from source]**.
- **OpenVPN client export.** pfSense's exporter decodes each client's private key from the core's certificate store and writes it into the bundle ([openvpn-client-export.inc][pf-ovpn-export]). On OPNsense the exporter is in core ([Export.xml][opn-core-ovpn-export]) **[from source]**.
- **ACME.**
  - For HTTP-01, OPNsense writes `rdr pass … port 80 -> 127.0.0.1 port <local>` into its anchor with `pfctl -a acme-client -f`. Afterwards it flushes the anchor and reloads the whole filter ([HttpOpnsense.php][opn-acme-rdr]) **[from source]**.
  - DNS-01 has one validator per DNS provider, each needing that provider's API credentials ([LeValidation/][opn-acme-dns]) **[from source]**.
- **HAProxy, nginx.** Field counts are typed fields in each plugin's model XML ([HAProxy.xml][opn-haproxy-model], [nginx models][opn-nginx-model]). Neither registers firewall rules **[from source]**, so on OPNsense the owner must add WAN rules by hand (analysis).
- **FRR.**
  - Firewall rules come from the hook ([frr.inc][opn-frr-fw]).
  - zebra asks for `NET_ADMIN`, `SYS_ADMIN` and `NET_RAW` ([zebra/main.c][frr-zebra-caps]). bgpd asks for `BIND`, `NET_RAW`, `NET_ADMIN` and `SYS_ADMIN` ([bgp_main.c][frr-bgp-caps]). The unit starts as root ([frr.service.in][frr-unit]) **[from source]**.
- **CrowdSec.**
  - The OPNsense plugin adds two pf aliases and four `block` rules ([crowdsec.inc][opn-crowdsec-fw]).
  - On Linux, the bouncer's default config creates its own `crowdsec` and `crowdsec6` tables with a chain at priority −10 on `input` and `forward`. It can also run `set-only` against an existing set ([crowdsec-firewall-bouncer.yaml][csfb-nft]) **[from source]**.
- **Zenarmor.**
  - On OPNsense it is only a vendor repository entry ([sunnyvalley Makefile][opn-sunnyvalley]).
  - On Linux it needs netmap, installed by hand, or NFQUEUE ([NFQ support][zen-nfq]).
  - netmap is used by one process per interface, so it can't share an interface with Suricata in IPS mode ([FAQ][zen-faq]) **[from source]**.
- **Suricata, Snort.**
  - pfSense runs inline mode with `--netmap`, Snort with `--daq netmap` ([suricata.inc][pf-suricata-netmap], [snort.inc][pf-snort-netmap]). In legacy mode an `alert-pf` output adds offenders to a pf table ([suricata_yaml_template.inc][pf-suricata-alertpf]). OPNsense core does the same with netmap ([IDS template][opn-core-ids]).
  - On Linux, Suricata's docs put a `queue` rule in a forward chain ([IPS guide][suri-nfq]). Its `fail-open` option makes the kernel accept packets when Suricata can't keep pace ([suricata.yaml.in][suri-failopen]) **[from source]**.
- **pfBlockerNG.**
  - It rewrites Unbound's `custom_options` in the core config and patches `module-config` to add `python` ([pfblockerng.inc][pf-pfb-unbound]).
  - It runs its own lighttpd block-page server on a virtual IP ([lighttpd][pf-pfb-lighttpd], [VIP][pf-pfb-vip]).
  - It drives the core's filter reload or `pfctl` table replaces ([filter][pf-pfb-filter]) **[from source]**.
  - The line counts are PHP, `.inc` and Python under the package's `files/` **[from source]**.
- **AdGuard Home.**
  - It needs `CAP_NET_BIND_SERVICE` and `CAP_NET_RAW` to run without root ([Getting started][agh-nosu]).
  - It identifies clients by IP, MAC or ClientID, and its `ctag` rules filter by client tag ([Clients][agh-clients]). It keeps a query log and statistics on disk ([Configuration][agh-conf]) **[from source]**.
- **ntopng.**
  - OPNsense passes `-i <interface>` for capture and `-d /var/db/ntopng` for data ([ntopng.conf][opn-ntopng-conf]).
  - Its UI checks that the separate `os-redis` plugin is present ([ServiceController.php][opn-ntopng-redis]) **[from source]**.
- **ddclient, Telegraf, Netdata, node_exporter, Zabbix.**
  - ddclient's password field is "update only" ([DynDNS.xml][opn-ddclient-pw]).
  - Telegraf runs as `root:wheel` when the owner ticks a box ([telegraf][opn-telegraf-root]), so that `inputs.pf` can read pf ([telegraf.conf][opn-telegraf-pf]).
  - Netdata and node_exporter bind a listen address ([netdata.conf][opn-netdata-bind], [node_exporter][opn-nodeexp-listen]).
  - Zabbix has `AllowKey=system.run[*]` and a sudoers line granting everything ([zabbix_agentd.conf][opn-zabbix-run], [sudo_rules][opn-zabbix-sudo]) **[from source]**.
- **Wake-on-LAN, iperf, mDNS.**
  - OPNsense's WoL runs `wol -i <broadcast> <mac>` through configd ([actions_wol.conf][opn-wol]).
  - iperf launches `iperf3 -s -p <port>` ([server.py][opn-iperf]).
  - pfSense's Avahi writes `enable-reflector=` ([avahi.inc][pf-avahi]), and OPNsense's mdns-repeater takes a list of interfaces ([mdnsrepeater][opn-mdns]) **[from source]**.
- **UPnP.**
  - miniupnpd's nft back end opens a `NETLINK_NETFILTER` socket itself ([nftnlrdr_misc.c][mupnp-nl]). It writes into table `filter` by default, with chains `miniupnpd`, `prerouting_miniupnpd` and `postrouting_miniupnpd` ([miniupnpd.conf][mupnp-conf]) **[from source]**.
  - On OPNsense it gets `rdr`, `fw` and `nat` anchors ([miniupnpd.inc][opn-upnp-fw]).

## Breaking problems

### B1. `CAP_NET_ADMIN` can't be split, so R1 can't be enforced

**What breaks.**

- R1 assumes the HAL is the only process able to write netfilter. On Linux one capability guards both route changes and netfilter changes. rtnetlink refuses any non-GET without `CAP_NET_ADMIN` ([rtnetlink.c][k-rtnl-cap]). nfnetlink, which carries nftables, refuses any message without it ([nfnetlink.c][k-nfnl-cap]) **[from source]**.
- A daemon that needs routes, rules or a TUN device therefore also holds the power to rewrite the firewall. That covers Tailscale in kernel mode, FRR, and the HAL part of any VPN plugin.
- **[tested]** In the host namespace, a process with `CAP_NET_ADMIN` ran `nft flush ruleset` and the HAL's table was gone.
- miniupnpd and CrowdSec's bouncer go further: they *are* netfilter writers by design ([nftnlrdr_misc.c][mupnp-nl], [bouncer config][csfb-nft]).
- R4's validation is then only advice. The HAL validates what a plugin hands it, but nothing stops the plugin from writing the kernel directly.

**Candidate changes.**

1. **No plugin process gets `CAP_NET_ADMIN` in the host's network namespace.** Its HAL part asks the HAL for interfaces, routes, policy rules and firewall entries, and the HAL validates and applies them. This is R4 extended from the firewall to routes and links.
2. **A daemon that must hold the capability gets a network namespace of its own.**
   - **[tested]** A process in a child namespace created a link and ran `nft flush ruleset`. The parent's table and links were untouched.
   - The HAL connects the namespace with a veth pair and treats it as one more network.
   - This suits Tailscale in kernel mode: it gets its own routes, TUN and rule prefs, and the HAL routes the tailnet's prefixes to the veth.
   - It doesn't suit FRR, whose purpose is to program the host's routes.
3. **Prefer modes that need no capability.** Tailscale's userspace mode needs no TUN, and still supports subnet routers and exit nodes ([kernel vs netstack][ts-netstack]). The likely cost is throughput and the loss of real source addresses on proxied flows **[unverified]**.
4. **Filter the netfilter socket when the capability is unavoidable.** seccomp filters see a syscall's arguments ([seccomp.h][k-seccomp-data]). A filter can therefore refuse `socket(AF_NETLINK, *, NETLINK_NETFILTER)` (protocol 12), while still allowing `NETLINK_ROUTE` (protocol 0) ([netlink.h][k-netlink-proto]).
   - systemd's `RestrictAddressFamilies=` and `SystemCallFilter=` can't express this, so the plugin launcher must install the filter itself **[from source]**.
   - SELinux has separate classes for the two sockets ([classmap.h][k-selinux-classes]), but Debian ships AppArmor.
   - The old iptables `setsockopt` path must also be closed, for example by not shipping `ip_tables` modules **[unverified]**.
   - This needs a prototype.

**Recommendation (analysis).**

- Make change 1 the rule.
- Allow change 2 for a daemon that needs its own routing, with Tailscale as the first case.
- Keep change 4 as defence in depth for the HAL's own helper processes.
- Drop R1's wording "only writer" in favour of "the only process with `CAP_NET_ADMIN` in the host network namespace". That can be checked: a conformance test can list the capabilities of every unit's process.

### B2. Daemons change the firewall at run time

**What breaks.** R4 has the HAL part hand over contributions, which suits rules fixed by settings. But five surveyed plugins add and remove entries while running:

| Plugin | Runtime change | On OPNsense/pfSense |
| --- | --- | --- |
| miniupnpd | port forwards that LAN devices request | own anchors ([miniupnpd.inc][opn-upnp-fw]) |
| ACME HTTP-01 | port 80 redirect for a few seconds | anchor plus full reload ([HttpOpnsense.php][opn-acme-rdr]) |
| CrowdSec | ban list, thousands of addresses with expiry | pf table ([crowdsec.inc][opn-crowdsec-fw]) |
| Suricata/Snort (legacy mode) | offending hosts | pf table `snort2c` with expiry ([snort.inc][pf-snort-expire]) |
| pfBlockerNG | IP feeds refreshed on a schedule | aliases and `pfctl` replaces ([pfblockerng.inc][pf-pfb-filter]) |

- These entries are not settings, so they don't belong in revisions or the 90 s window.
- A full reload wipes timed set elements (P5 in [hal-prior-art][hal-prior-art]). ACME's "flush the anchor, then reload the filter" would cost the HAL its pauses and counters.

**Candidate changes.**

1. **HAL-owned plugin sets.**
   - A plugin's contributions declare named, typed sets in its namespace: addresses, prefixes, or address-and-port pairs, each with a size limit and optional timeouts.
   - They also declare the rules that reference those sets.
   - At run time the plugin calls `Sets1.Add`, `Remove` or `Replace`. The HAL applies the elements as set operations, which keeps counters and other sets intact.
   - This covers CrowdSec (the bouncer's `set-only` mode already writes into a set it didn't create ([config][csfb-nft]), though it needs the capability; a small adapter calling the HAL replaces it), Suricata's block list and pfBlockerNG's IP feeds.
2. **HAL-owned maps for forwards.** nft can look up a DNAT target in a map. UPnP and PCP then become map elements (external port → LAN address and port) added through the HAL, with the HAL enforcing which groups may ask, which ports and how many.
   - This needs a UPnP/PCP responder that calls the HAL instead of writing netfilter. miniupnpd as shipped can't, because it writes nft itself (B1).
   - Options: a patched back end, a small responder of our own, or a HAL feature hook `PortMapping1` with the core's base implementation.
3. **A delegated chain inside the HAL's table, for rule-shaped contributions.**
   - **[tested]** A regular chain that the HAL's base chain jumps to can `accept`, and that ends the base chain even though a `drop` follows the jump.
   - **[tested]** A drop in a *later* base chain of the HAL still wins.
   - So the HAL decides where the jump sits, and a contribution can't get past a check the HAL places in a later chain. The HAL still has to write the chain itself (B1).
4. **Short-lived exposures as verbs with an expiry.** ACME's redirect becomes "expose port 80 on the WAN to this local port for 120 s", and the HAL removes it by itself. This matches the runtime verbs that expire by themselves in hal-prior-art's hybrid shape.

**Recommendation (analysis).**

- Add changes 1, 2 and 4 to the firewall contract.
- Sets and maps are not part of revisions. The settings that create them are. After a reload, the HAL asks each plugin to send its elements again, as it would after a crash.

### B3. Nothing reaches the appliance from the internet

**What breaks.**

- R2's primitive hooks are all about the household's own groups: reachability between them, internet off, rate limits, DNS and DHCP.
- None exposes a port on the appliance to the WAN, forwards a WAN port to a device, or adds routes. Yet:
  - a WireGuard or OpenVPN server needs inbound UDP;
  - ACME HTTP-01 needs WAN port 80 (B2);
  - HAProxy, nginx and Caddy need WAN 80 and 443;
  - UPnP needs forwards;
  - FRR needs a routing area and protocol rules ([frr.inc][opn-frr-fw]);
  - iperf, node_exporter and Netdata need a port reachable from chosen groups.
- Ports also collide. The appliance's web UI and captive portal already want 80 and 443 on the inside. A reverse proxy wants them on the outside, and so does ACME HTTP-01.
- Neither OPNsense plugin for HAProxy or nginx registers any rule ([haproxy.inc][opn-haproxy-inc]) **[from source]**, so the owner has to add them by hand (analysis).

**Candidate changes.**

1. **A primitive `Exposure1`:**
   - a listener (protocol, port, appliance address or interface);
   - who may reach it: the internet, a set of access groups, or both;
   - an optional expiry.
   This is how WireGuard, an iperf server or an exporter is made reachable.
2. **A primitive `PortForward1`:** the internet's port P goes to a device's port Q. Static forwards are settings in revisions; dynamic ones come through the map in B2.
3. **A port registry in the HAL.**
   - Every listener, the core's own included, claims (address, protocol, port).
   - A conflict is a typed refusal that names the holder.
   - The appliance's management ports are claimed first and can't be taken over, which also protects the lockout rules.
4. **A routes area, only if a routing plugin is ever wanted:** static routes plus reserved route tables and rule prefs per plugin. Tailscale already needs that reservation ([plugin-os-components][plugin-os]). FRR would need it, plus networkd configured to leave foreign routes alone (P10).

**Recommendation (analysis).** Changes 1–3 are needed for the first official plugins (WireGuard, Tailscale), not only for exotic ones. Put routes in only as reserved tables for VPN plugins, and leave dynamic routing out of scope.

### B4. Inline data-path plugins sit in every packet's path

**What breaks.**

- On Linux, Suricata, Snort and Zenarmor inspect traffic inline through NFQUEUE: a `queue` rule hands each packet to a userspace process for its verdict ([IPS guide][suri-nfq], [Zenarmor NFQ][zen-nfq]).
- The `queue` rule sits in the forward path, which R1 gives to the HAL, so the plugin must ask for it.
- The bigger issue is R3, "fails alone":
  - **[tested]** With `queue num 7` and nothing listening, every matching packet was dropped.
  - **[tested]** With `queue num 7 bypass`, it passed. Suricata's guide describes the same behaviour, and warns that the blocking feature is then gone ([IPS guide][suri-nfq]).
  - Separately, a listener that can't keep pace drops packets unless it set `fail-open` ([suricata.yaml.in][suri-failopen]).
  - So a crashed or slow IPS takes the household's internet with it, unless the HAL always adds `bypass` and the plugin always uses fail-open.
- Flowtables move established flows off the forward hook (P2 in [hal-prior-art][hal-prior-art]), so an IPS behind one sees only each flow's first packets.
- netmap, which pfSense and OPNsense use for inline mode ([suricata.inc][pf-suricata-netmap], [IDS template][opn-core-ids]), is an out-of-tree module on Linux ([Zenarmor NFQ][zen-nfq]). It is exclusive per interface ([FAQ][zen-faq]).
- A sysext can't make the signed Debian kernel load an unsigned module under Secure Boot **[unverified]**.
- One thing works in our favour. An IPS verdict can only drop. A `drop` is final in nft and an `accept` is not (P4), so an inline plugin can never widen what the HAL allows.

**Candidate changes.**

1. **A HAL hook `Inspect1`.**
   - The plugin asks for inspection of named groups' traffic, by direction, and gets queue numbers back.
   - The HAL always sets `bypass`.
   - The HAL turns off the flowtable fast path for inspected traffic.
   - The HAL places the queue after its own verdicts, so only allowed traffic is inspected.
   - When the plugin fails its health check, the HAL removes the queue rule.
2. **Only NFQUEUE.** No netmap, and no AF_PACKET bridge mode, which needs two interfaces bridged and doesn't fit a routed appliance.
3. **IDS-only first.** Passive capture (`CAP_NET_RAW`, read-only, as ntopng does) has no availability risk at all.

**Recommendation (analysis).** Specify change 1 so the model has an answer. Don't plan an official inline plugin (see the niche section). Zenarmor is out anyway: closed source, a vendor cloud, and netmap or NFQUEUE.

### B5. Plugins that replace a function the HAL owns

**What breaks.** R2 makes DNS policy per access group a HAL primitive. The Linux HAL implements it with Unbound tags, and logs Untrusted's lookups through a tagged `inform` zone (P3 in [hal-prior-art][hal-prior-art]).

- **AdGuard Home** wants port 53 and can be the DHCP server ([Getting started][agh-nosu]). If it takes port 53, the HAL's DNS area is dead, and the same goes for DHCP if it serves that.
  - Its per-client settings and `ctag` rules ([Clients][agh-clients]) could express per-group policy if something fed it the group of each address. But then it implements a HAL area, not a plugin feature.
  - Chained behind Unbound instead, it would see every query as coming from the appliance, unless client identity is passed through **[unverified]**.
- **pfBlockerNG** edits the resolver's own config and loads a Python module into the resolver process ([pfblockerng.inc][pf-pfb-unbound]). A bug in that module is a bug in the household's DNS. That breaks R3 as surely as AdGuard Home breaks R2.
- **Fails alone is the core issue.** If a plugin serves the household's DNS or DHCP, its crash is the household's outage.

**Candidate changes.**

1. **Feeds, not resolvers.** The DNS primitive takes block and allow lists as data: domain lists or RPZ, per group, refreshed out of band. A blocklist plugin only fetches, parses and hands lists to the HAL.
   - This is what pfBlockerNG's DNSBL and AdGuard Home's filters are for. OPNsense's core already ships a list fetcher for Unbound ([blocklists.py][opn-core-blocklists]).
   - The lists are cached data, not revision content (B7).
2. **Area providers with a fallback.** A plugin may claim a whole primitive area, such as DNS, if it passes that area's conformance suite. The HAL keeps its built-in implementation ready. When the provider fails its health check, the HAL takes the port back and serves the last confirmed policy. Only then is "fails alone" kept.
3. **Never inject code into HAL-run daemons.** Python modules in Unbound and hook scripts in Kea are out.

**Recommendation (analysis).** Change 1 now. It gives the household ad blocking without a second resolver. Change 3 as a rule. Change 2 only if someone needs it, since it doubles the DNS conformance work.

### B6. Root, sudo and remote commands

**What breaks.** R7 forbids a root shell outside developer mode. Shipped plugins hand one out:

- Zabbix: `AllowKey=system.run[*]` with `zabbix ALL=(ALL) NOPASSWD: ALL` ([zabbix_agentd.conf][opn-zabbix-run], [sudo_rules][opn-zabbix-sudo]).
- Telegraf optionally runs as root to read pf ([telegraf][opn-telegraf-root]).
- OPNsense's back ends run through configd as root **[unverified]**.

The reasons are usually reading something privileged: firewall counters, conntrack, other daemons' logs.

**Candidate changes.**

1. **A privilege manifest per plugin part**, like Home Assistant's: a closed list of capabilities, devices and namespaces, from which a rating is derived and shown to the owner. Home Assistant lists `NET_ADMIN`, `NET_RAW`, `SYS_ADMIN` and others, with `host_network` and `full_access` as separate switches ([configuration.md][ha-conf]). Its docs rate apps from 1 to 6, and tell the owner not to run a 1 unless they are sure of the source ([security.md][ha-sec]).
2. **A read-only observation API from the HAL.** Firewall and group counters, conntrack summaries, interface statistics and DNS log lines. An exporter plugin then needs no capability at all.
3. **Never `sudo`, and never remote command execution.** The plugin installer refuses a manifest that asks for either.

**Recommendation (analysis).** All three. Change 2 has to exist anyway, because the core needs the same data for time online.

### B7. State that doesn't belong in a revision

**What breaks.** R6 puts a plugin's settings in revisions and backups. Much of what plugins keep is not settings:

- **Secrets:** Tailscale's pre-auth key ([Authentication.xml][opn-tailscale-key]), ddclient's password ([DynDNS.xml][opn-ddclient-pw]), ACME's DNS API credentials ([LeValidation/][opn-acme-dns]), Telegraf's output credentials.
- **Identity:** Tailscale's node state ([tailscale_common.inc][pf-tailscale-state]), ACME's account key, CrowdSec's machine credentials. Restoring these on a second appliance probably clones that identity **[unverified]**.
- **Large mutable data:**
  - ntopng's Redis and time series ([ntopng.conf][opn-ntopng-conf]);
  - AdGuard Home's query log and statistics ([Configuration][agh-conf]);
  - CrowdSec's decisions;
  - IDS rule feeds and logs;
  - pfBlockerNG's lists.
- **External side effects that no rollback undoes:** issuing a certificate, pushing an address to a DNS provider, logging in to a tailnet, enrolling with a vendor console. A rollback of the revision that enabled ACME doesn't un-issue the certificate. Nor should it.

**Candidate changes.**

1. **Four classes of plugin data, declared in the manifest:**
   - **settings:** in revisions, through the confirm window;
   - **secrets:** in revisions but encrypted, write-only through the REST API, never readable by an agent through MCP;
   - **state:** in the plugin's own directory on `/var`, outside revisions, with a declared backup policy (include, exclude, or "regenerate on restore");
   - **cache and feeds:** never backed up.
   Home Assistant's per-app `data` directory and `backup_exclude` globs are the nearest prior art ([configuration.md][ha-conf]).
2. **Actions, separate from settings.** "Issue now", "log in", "enroll" are commands with a job and progress stream, recorded in the log but not in a revision. The settings they use are in the revision.
3. **A quota per plugin on `/var`,** and a default retention for logs and time series. A home box's storage is small.

### B8. Plugins depend on each other and share things

**What breaks.**

- ntopng's UI checks for the separate `os-redis` plugin ([ServiceController.php][opn-ntopng-redis]).
- OpenVPN client export needs the OpenVPN server and the keys in the core's certificate store ([openvpn-client-export.inc][pf-ovpn-export]).
- ACME's certificates are consumed by HAProxy, nginx and the appliance's own web UI.
- The model says nothing about one plugin depending on another, or about a shared certificate store.
- Under "fails alone", a failing dependency must not take its dependants' settings with it.

**Candidate changes.**

1. **Declared dependencies with version ranges.** A failed dependency marks its dependants degraded, never broken.
2. **A core-owned certificate store hook `Certificates1`.** Producers (ACME, a local CA) write into it, and consumers subscribe and are told to reload. The appliance's own certificate is one consumer, and the lockout rules decide whether a plugin may replace it.
3. **Bundle common services, such as a Redis, into the plugin that needs them,** rather than sharing one.

### B9. UIs that don't fit a phone-first web UI

**What breaks.**

- R6 gives each plugin REST routes under `/api/v1/plugins/<plugin>/` and a web UI part. Some plugins' UIs are products in their own right:
  - HAProxy 673, ACME 426, nginx 380 and FRR 240 typed model fields ([HAProxy.xml][opn-haproxy-model]);
  - pfBlockerNG, Suricata and Snort at 26,000–34,000 lines of PHP each;
  - ntopng, AdGuard Home and Netdata as complete web apps on their own ports.
- Rewriting them is out of the question.
- Exposing their own UIs bypasses the appliance's accounts and its management access rule.

**Candidate changes.**

1. **Three UI tiers:**
   - a settings schema that the core renders, for small plugins (most of the table);
   - the plugin's own page bundle in the web UI part;
   - for daemons with their own app, an authenticated reverse proxy from the management UI to the daemon, bound to loopback. This is Home Assistant's `ingress`, which identifies the signed-in user with headers ([configuration.md][ha-conf], [security.md][ha-sec]).
2. **The proxy tier only for owners,** and only from groups with management access.

### B10. Multicast relays cross access groups (fits with a change)

**What breaks.** Avahi's reflector and mdns-repeater copy service announcements between interfaces ([avahi.inc][pf-avahi], [mdnsrepeater][opn-mdns]). That deliberately breaks the separation between groups, which the reachability primitive is meant to own. Wake-on-LAN across groups and an IGMP proxy are similar.

**Candidate change.** Make "discovery between groups" an attribute of a pair in the reachability matrix ("the TV group's services are announced to Family phones"), enforced by the HAL. The HAL either runs the relay itself or admits a plugin's relay only on the interfaces of the pairs that allow it. Unicast reachability still has to allow the resulting connections.

## Prior art compared

| | OPNsense | pfSense | Home Assistant apps | Proposed here |
| --- | --- | --- | --- | --- |
| Isolation | none; PHP in the core and configd as root | none | containers, AppArmor, rating 1–6 | separate process per part; B1 adds namespaces and a manifest |
| Firewall from plugins | typed rules plus anchors the plugin writes | edits core config | not applicable (`host_network` switch) | typed contributions plus HAL-owned sets and maps (B2) |
| Big UIs | MVC pages per plugin | PHP pages per package | `ingress` proxy to the app's own UI | three tiers (B9) |
| State and backup | everything in `config.xml`, plugin data on disk unmanaged | `config.xml` plus ad hoc dirs | `data` dir per app, `backup_exclude` | four classes (B7) |
| Health | service status only | Service Watchdog package | `watchdog` URL | trial per version ([plugin-os-components][plugin-os]) plus health per part |

## Which plugins matter for this niche

The niche: households with one technical owner, and household members who only use a phone. Opinion, ordered by value:

- **Worth official plugins or built-in features:**
  - **WireGuard and Tailscale.** Remote access home, and the first official plugins already planned. They need B1 (Tailscale), B3 (WireGuard's inbound port) and B7 (identity and keys).
  - **Ad and tracker blocking per group** as DNS feeds (B5 change 1). It is the most wanted household feature of both pfBlockerNG and AdGuard Home **[unverified]**, and it fits the group model natively.
  - **Dynamic DNS.** Small, and needed by a WireGuard server on a changing address.
  - **UPnP/PCP for chosen groups.** Game consoles want it **[unverified]**. It is a household request, but only as a HAL feature with per-group limits (B2 change 2, B3), never miniupnpd writing nft.
  - **mDNS between chosen groups** (B10). Casting from phones to a TV in another group.
  - **Wake-on-LAN** as a HAL verb, and **iperf** as a speed-test aid. Tiny.
- **Fine as third-party plugins once B6 exists:** node_exporter, Telegraf, Netdata and ntopng, for an owner who likes graphs. Each needs the read-only observation API and a quota.
- **Marginal:**
  - **CrowdSec.** A household exposes few or no services. Once WireGuard is exposed, a shared ban list is cheap with B2's sets.
  - **ACME.** Only for an owner exposing services. Prefer DNS-01, which needs no WAN listener.
- **Out of the niche:**
  - **HAProxy, nginx and Caddy:** hosting services is a different product.
  - **FRR:** no household runs dynamic routing.
  - **Zabbix:** an enterprise monitoring agent, and B6 forbids its main feature.
  - **Suricata, Snort and Zenarmor:** mostly encrypted traffic, a CPU cost on small boxes **[unverified]**, an availability risk (B4), and in Zenarmor's case a closed engine and a vendor cloud.

## Open questions

- Does a seccomp filter on `socket(AF_NETLINK, *, NETLINK_NETFILTER)` really stop every netfilter write path on Debian 13's kernel? The old iptables `setsockopt` path and `nf_tables` compat need checking (B1, change 4).
- How much does Tailscale lose in userspace mode on the first platform? Throughput, and source addresses on subnet-routed flows (B1, change 3).
- Can miniupnpd's nft back end be pointed at a HAL-owned map, or is a small PCP/UPnP responder simpler (B2, change 2)?
- How does an inline IPS on NFQUEUE perform on the first platform's hardware, with `bypass` and `fail-open`? Only relevant if an IPS is ever wanted (B4).
- Does AdGuard Home behind Unbound keep client identity in any supported way (B5)?

## Sources

This project:

[hal-prior-art]: https://github.com/aquamoth/wrenway/blob/research/hal-prior-art/docs/research/hal-prior-art.md
[plugin-os]: https://github.com/aquamoth/wrenway/blob/research/plugin-os-components/docs/research/plugin-os-components.md
[swappable]: https://github.com/aquamoth/wrenway/blob/research/swappable-hal-in-rust/docs/research/swappable-hal-in-rust.md
[proto]: https://github.com/aquamoth/wrenway/blob/prototype/hal-hooks/prototypes/hal-hooks/README.md

- [hal-prior-art.md][hal-prior-art] (P2–P5, P10), [plugin-os-components.md][plugin-os], [swappable-hal-in-rust.md][swappable], [hal-hooks README][proto]

OPNsense plugins (tag 26.7.9):

[opn-frr-fw]: https://github.com/opnsense/plugins/blob/26.7.9/net/frr/src/etc/inc/plugins.inc.d/frr.inc#L59-L417
[opn-acme-anchor]: https://github.com/opnsense/plugins/blob/26.7.9/security/acme-client/src/etc/inc/plugins.inc.d/acmeclient.inc#L37-L46
[opn-acme-rdr]: https://github.com/opnsense/plugins/blob/26.7.9/security/acme-client/src/opnsense/mvc/app/library/OPNsense/AcmeClient/LeValidation/HttpOpnsense.php#L116-L145
[opn-acme-dns]: https://github.com/opnsense/plugins/tree/26.7.9/security/acme-client/src/opnsense/mvc/app/library/OPNsense/AcmeClient/LeValidation
[opn-crowdsec-fw]: https://github.com/opnsense/plugins/blob/26.7.9/security/crowdsec/src/etc/inc/plugins.inc.d/crowdsec.inc#L27-L109
[opn-upnp-fw]: https://github.com/opnsense/plugins/blob/26.7.9/net/upnp/src/etc/inc/plugins.inc.d/miniupnpd.inc#L41-L53
[opn-zabbix-fw]: https://github.com/opnsense/plugins/blob/26.7.9/net-mgmt/zabbix-agent/src/etc/inc/plugins.inc.d/zabbixagent.inc#L37-L46
[opn-zabbix-run]: https://github.com/opnsense/plugins/blob/26.7.9/net-mgmt/zabbix-agent/src/opnsense/service/templates/OPNsense/ZabbixAgent/zabbix_agentd.conf#L25-L30
[opn-zabbix-sudo]: https://github.com/opnsense/plugins/blob/26.7.9/net-mgmt/zabbix-agent/src/opnsense/service/templates/OPNsense/ZabbixAgent/sudo_rules#L4-L6
[opn-telegraf-root]: https://github.com/opnsense/plugins/blob/26.7.9/net-mgmt/telegraf/src/opnsense/service/templates/OPNsense/Telegraf/telegraf#L2-L5
[opn-telegraf-pf]: https://github.com/opnsense/plugins/blob/26.7.9/net-mgmt/telegraf/src/opnsense/service/templates/OPNsense/Telegraf/telegraf.conf#L317-L318
[opn-ntopng-conf]: https://github.com/opnsense/plugins/blob/26.7.9/net/ntopng/src/opnsense/service/templates/OPNsense/Ntopng/ntopng.conf#L1-L18
[opn-ntopng-redis]: https://github.com/opnsense/plugins/blob/26.7.9/net/ntopng/src/opnsense/mvc/app/controllers/OPNsense/Ntopng/Api/ServiceController.php#L52-L56
[opn-tailscale-dev]: https://github.com/opnsense/plugins/blob/26.7.9/security/tailscale/src/etc/inc/plugins.inc.d/tailscale.inc#L56-L64
[opn-tailscale-key]: https://github.com/opnsense/plugins/blob/26.7.9/security/tailscale/src/opnsense/mvc/app/models/OPNsense/Tailscale/Authentication.xml#L9
[opn-ddclient-pw]: https://github.com/opnsense/plugins/blob/26.7.9/dns/ddclient/src/opnsense/mvc/app/models/OPNsense/DynDNS/DynDNS.xml#L112-L115
[opn-netdata-bind]: https://github.com/opnsense/plugins/blob/26.7.9/net-mgmt/netdata/src/opnsense/service/templates/OPNsense/Netdata/netdata.conf#L11
[opn-nodeexp-listen]: https://github.com/opnsense/plugins/blob/26.7.9/sysutils/node_exporter/src/opnsense/service/templates/OPNsense/NodeExporter/node_exporter#L49-L56
[opn-wol]: https://github.com/opnsense/plugins/blob/26.7.9/net/wol/src/opnsense/service/conf/actions.d/actions_wol.conf#L1-L6
[opn-iperf]: https://github.com/opnsense/plugins/blob/26.7.9/benchmarks/iperf/src/opnsense/scripts/iperf/server.py#L174-L182
[opn-mdns]: https://github.com/opnsense/plugins/blob/26.7.9/net/mdns-repeater/src/opnsense/service/templates/OPNsense/MDNSRepeater/mdnsrepeater#L7-L17
[opn-haproxy-model]: https://github.com/opnsense/plugins/blob/26.7.9/net/haproxy/src/opnsense/mvc/app/models/OPNsense/HAProxy/HAProxy.xml
[opn-haproxy-inc]: https://github.com/opnsense/plugins/blob/26.7.9/net/haproxy/src/etc/inc/plugins.inc.d/haproxy.inc
[opn-nginx-model]: https://github.com/opnsense/plugins/tree/26.7.9/www/nginx/src/opnsense/mvc/app/models/OPNsense/Nginx
[opn-sunnyvalley]: https://github.com/opnsense/plugins/blob/26.7.9/vendor/sunnyvalley/Makefile

- frr.inc ([frr_firewall][opn-frr-fw]); acme-client ([firewall hook][opn-acme-anchor], [HTTP-01][opn-acme-rdr], [validators][opn-acme-dns]); [crowdsec.inc][opn-crowdsec-fw]; [miniupnpd.inc][opn-upnp-fw]; Zabbix agent ([firewall hook][opn-zabbix-fw], [remote commands][opn-zabbix-run], [sudo][opn-zabbix-sudo]); Telegraf ([rc][opn-telegraf-root], [pf input][opn-telegraf-pf]); ntopng ([conf][opn-ntopng-conf], [Redis check][opn-ntopng-redis]); Tailscale ([device][opn-tailscale-dev], [auth key][opn-tailscale-key]); [ddclient][opn-ddclient-pw]; [Netdata][opn-netdata-bind]; [node_exporter][opn-nodeexp-listen]; [WoL][opn-wol]; [iperf][opn-iperf]; [mdns-repeater][opn-mdns]; [HAProxy model][opn-haproxy-model], [HAProxy hooks][opn-haproxy-inc]; [nginx models][opn-nginx-model]; [Zenarmor vendor repo][opn-sunnyvalley].

OPNsense core (tag 26.7.9):

[opn-core-plugins-fw]: https://github.com/opnsense/core/blob/26.7.9/src/etc/inc/plugins.inc#L244-L259
[opn-core-ids]: https://github.com/opnsense/core/blob/26.7.9/src/opnsense/service/templates/OPNsense/IDS/suricata.yaml#L344-L408
[opn-core-wg]: https://github.com/opnsense/core/tree/26.7.9/src/opnsense/mvc/app/models/OPNsense/Wireguard
[opn-core-ovpn-export]: https://github.com/opnsense/core/blob/26.7.9/src/opnsense/mvc/app/models/OPNsense/OpenVPN/Export.xml
[opn-core-blocklists]: https://github.com/opnsense/core/blob/26.7.9/src/opnsense/scripts/unbound/blocklists.py

- [plugins_firewall()][opn-core-plugins-fw]; [IDS Suricata template][opn-core-ids]; [WireGuard models][opn-core-wg]; [OpenVPN export model][opn-core-ovpn-export]; [Unbound blocklists][opn-core-blocklists].

pfSense packages (FreeBSD-ports `devel`, commit a621624):

[pf-pfb-unbound]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/net/pfSense-pkg-pfBlockerNG/files/usr/local/pkg/pfblockerng/pfblockerng.inc#L2092-L2295
[pf-pfb-lighttpd]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/net/pfSense-pkg-pfBlockerNG/files/usr/local/pkg/pfblockerng/pfblockerng.inc#L1743-L1756
[pf-pfb-vip]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/net/pfSense-pkg-pfBlockerNG/files/usr/local/pkg/pfblockerng/pfblockerng.inc#L824-L825
[pf-pfb-filter]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/net/pfSense-pkg-pfBlockerNG/files/usr/local/pkg/pfblockerng/pfblockerng.inc#L10376-L10397
[pf-suricata-netmap]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-suricata/files/usr/local/pkg/suricata/suricata.inc#L123
[pf-suricata-table]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-suricata/files/usr/local/pkg/suricata/suricata_defs.inc#L71
[pf-suricata-alertpf]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-suricata/files/usr/local/pkg/suricata/suricata_yaml_template.inc#L44-L51
[pf-snort-netmap]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-snort/files/usr/local/pkg/snort/snort.inc#L561-L563
[pf-snort-expire]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-snort/files/usr/local/pkg/snort/snort.inc#L837
[pf-avahi]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/net/pfSense-pkg-Avahi/files/usr/local/pkg/avahi/avahi.inc#L74
[pf-ovpn-export]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-openvpn-client-export/files/usr/local/pkg/openvpn-client-export.inc#L475-L477
[pf-tailscale-state]: https://github.com/pfsense/FreeBSD-ports/blob/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/security/pfSense-pkg-Tailscale/files/usr/local/pkg/tailscale/tailscale_common.inc#L38-L39
[pf-wg]: https://github.com/pfsense/FreeBSD-ports/tree/a621624266b19a7f48b1f94a60821d2c2fc6ee4c/net/pfSense-pkg-WireGuard

- pfBlockerNG ([Unbound edits][pf-pfb-unbound], [lighttpd][pf-pfb-lighttpd], [VIP][pf-pfb-vip], [filter][pf-pfb-filter]); Suricata ([netmap][pf-suricata-netmap], [pf table][pf-suricata-table], [alert-pf][pf-suricata-alertpf]); Snort ([netmap][pf-snort-netmap], [expiry][pf-snort-expire]); [Avahi][pf-avahi]; [OpenVPN client export][pf-ovpn-export]; [Tailscale][pf-tailscale-state]; [WireGuard][pf-wg].

Upstream daemons:

[csfb-nft]: https://github.com/crowdsecurity/cs-firewall-bouncer/blob/v0.0.38/config/crowdsec-firewall-bouncer.yaml#L36-L53
[mupnp-conf]: https://github.com/miniupnp/miniupnp/blob/miniupnpd_2_3_11/miniupnpd/miniupnpd.conf#L95-L104
[mupnp-nl]: https://github.com/miniupnp/miniupnp/blob/miniupnpd_2_3_11/miniupnpd/netfilter_nft/nftnlrdr_misc.c#L72-L105
[frr-zebra-caps]: https://github.com/FRRouting/frr/blob/frr-10.7.1/zebra/main.c#L103-L107
[frr-bgp-caps]: https://github.com/FRRouting/frr/blob/frr-10.7.1/bgpd/bgp_main.c#L105-L106
[frr-unit]: https://github.com/FRRouting/frr/blob/frr-10.7.1/tools/frr.service.in
[suri-nfq]: https://github.com/OISF/suricata/blob/suricata-8.0.8/doc/userguide/ips/setting-up-ipsinline-for-linux.rst?plain=1#L136-L175
[suri-failopen]: https://github.com/OISF/suricata/blob/suricata-8.0.8/suricata.yaml.in#L2065-L2081
[agh-nosu]: https://github.com/AdguardTeam/AdGuardHome/wiki/Getting-Started#running-without-superuser
[agh-clients]: https://github.com/AdguardTeam/AdGuardHome/wiki/Clients
[agh-conf]: https://github.com/AdguardTeam/AdGuardHome/wiki/Configuration
[ts-userspace]: https://tailscale.com/kb/1112/userspace-networking
[ts-netstack]: https://tailscale.com/kb/1177/kernel-vs-userspace-routers
[zen-nfq]: https://www.zenarmor.com/docs/guides/nfq-support
[zen-faq]: https://www.zenarmor.com/docs/support/faq-compatibility

- [cs-firewall-bouncer config][csfb-nft]; miniupnpd ([conf][mupnp-conf], [nft back end][mupnp-nl]); FRR ([zebra caps][frr-zebra-caps], [bgpd caps][frr-bgp-caps], [unit][frr-unit]); Suricata ([IPS on Linux][suri-nfq], [fail-open][suri-failopen]); AdGuard Home ([without superuser][agh-nosu], [clients][agh-clients], [configuration][agh-conf]); Tailscale ([userspace networking][ts-userspace], [kernel vs netstack][ts-netstack]); Zenarmor ([NFQ support][zen-nfq], [FAQ][zen-faq]).

Linux (v7.3):

[k-rtnl-cap]: https://github.com/torvalds/linux/blob/v7.3/net/core/rtnetlink.c#L7064
[k-nfnl-cap]: https://github.com/torvalds/linux/blob/v7.3/net/netfilter/nfnetlink.c#L659-L662
[k-netlink-proto]: https://github.com/torvalds/linux/blob/v7.3/include/uapi/linux/netlink.h#L9-L21
[k-seccomp-data]: https://github.com/torvalds/linux/blob/v7.3/include/uapi/linux/seccomp.h#L62-L66
[k-selinux-classes]: https://github.com/torvalds/linux/blob/v7.3/security/selinux/include/classmap.h#L101-L115

- [rtnetlink capability check][k-rtnl-cap]; [nfnetlink capability check][k-nfnl-cap]; [netlink protocol numbers][k-netlink-proto]; [seccomp_data][k-seccomp-data]; [SELinux netlink classes][k-selinux-classes].

Home Assistant developer docs (commit 50b5188):

[ha-conf]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/apps/configuration.md?plain=1#L154-L218
[ha-sec]: https://github.com/home-assistant/developers.home-assistant/blob/50b518898989b67bb76b69827f227aa6f0acd32a/docs/apps/security.md?plain=1#L5-L41

- [App configuration][ha-conf]; [App security][ha-sec].

## Tests run

All in `unshare -rn` (an unprivileged user and network namespace), nft 1.0.9, kernel 7.0. ICMP echo to 127.0.0.1 on the `output` hook stands in for forwarded traffic.

1. `queue num 7` with no listener: the echo was **dropped**. With `queue num 7 bypass`: it **passed** (B4).
2. A HAL base chain jumps to a regular chain that accepts ICMP, followed by `drop` in the base chain: **passed**. Adding a second HAL base chain at priority 10 that drops ICMP: **dropped** (B2, change 3).
3. A child network namespace created a dummy link and ran `nft flush ruleset`: the parent's `inet hal` table and links were **untouched**. The same flush run in the parent's namespace **removed** the table (B1).
