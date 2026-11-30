# A resolver for the DNS area, and dnsmasq's footing

Findings for [Research: a resolver for the DNS area, and dnsmasq's footing](https://github.com/aquamoth/wrenway/issues/74), on the map [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65). They decide nothing. [Grilling: the Debian HAL's packages and how it converges each area](https://github.com/aquamoth/wrenway/issues/71) decides.

## How this was researched

- **Sources:** Debian's madison, packages.debian.org, sources.debian.org, the security tracker, the DSA list and `debian-security-support`; upstream man pages, source at release tags, release notes and mailing lists; CVE records on cve.org.
- **Versions read:** Unbound 1.26.2, dnsmasq 2.91 (Debian) and upstream git to 2026-11-25, Knot Resolver 5.7.5 (Debian) and 5.7.9/6.5.1 (upstream), PowerDNS Recursor 5.4.9, dnsdist 2.1.4, BIND 9.20.30.
- **[tested]:** behaviours marked so ran in a throwaway `debian:trixie` container (Debian 13.8 userland, packages from trixie and trixie-security) on a host with a 7.0 kernel and 32 cores. The host itself is not trixie. Clients were addresses on a dummy interface in `192.0.2.0/24`; a local dnsmasq on port 5353 played the upstream and logged what reached it, which shows cache hits and misses.
- **[unverified]:** anything not confirmed is marked so.
- **Recommendations:** the researcher's. The grilling decides.

## Telling groups apart: two ways

The resolver sees source IPs, not hardware addresses. Every candidate below fits one or both of these.

- **A listener per group.** nftables redirects each group's DNS by `ether saddr` to that group's port on the appliance. The resolver attaches policy to the port. Moving a device between groups is only an nftables set change; the resolver never hears of it. The resolver still sees the device's real source IP, so logs name the device.
- **Policy by source IP.** The HAL tells the resolver which IPs are in which group, from the DHCP leases. Moving a device means a resolver change. A device that sets its own static address escapes its group's DNS policy.

The first is stronger and needs nothing from the resolver at runtime except listening on many ports.

## Versions in trixie

| Package | trixie | trixie-security | trixie-backports | Security support |
|---|---|---|---|---|
| unbound | 1.26.2-0+deb13u1 | same | none | full; rebased in stable through DSAs |
| dnsmasq | 2.91-1+deb13u2 | 2.91-1+deb13u1 | none | full |
| knot-resolver (5.x) | 5.7.5-1 | none | none | full, but see section 3 |
| knot-resolver6 (6.x) | **not in trixie** | — | **none** | only forky/sid (6.5.0-2) |
| pdns-recursor | 5.2.13-0+deb13u1 | 5.4.9-1~deb13u1 | none | full; rebased to a new major in stable |
| bind9 | 1:9.20.30-1~deb13u1 | same | none | full |
| dnsdist | 1.9.16-0+deb13u1 | 2.1.4-1~deb13u1 | none | full |
| hickory-dns | 0.24.4-1+b2 | none | none | Rust package; see section 5 |

None of these is in `security-support.deb13`, the list of packages with limited support.

Sources: https://qa.debian.org/madison.php?package=unbound+dnsmasq+knot-resolver+knot-resolver6+pdns-recursor+bind9+dnsdist+hickory-dns&text=on · https://packages.debian.org/trixie-backports/knot-resolver6 ("Package not available in this suite") · https://salsa.debian.org/debian/debian-security-support/-/raw/master/security-support.deb13

## 1. Unbound 1.26.2

### How it meets the needs

- **Forwarding to the WAN lease's servers:** `unbound-control forward <addr> …` replaces the root forwarders at runtime, without a reload. The man page names this use: "You could pass the nameservers after a DHCP update" [tested]. https://manpages.debian.org/trixie/unbound/unbound-control.8.en.html
- **`router.home.arpa`:** a `local-zone` with `local-data`.
- **Captive groups:** a view holding `local-zone: "." redirect` and `local-data: ". 0 IN A <appliance>"` answers every name with the appliance at TTL 0 [tested]. Local zones are checked before the cache, so captive answers never leak into other groups.
  - Put `router.home.arpa` inside the captive view too, or set `view-first`. Without that, the view's built-in `home.arpa` zone answers NXDOMAIN [tested].
- **Filtering per group:** RPZ zones carry `tags:`. A tagged RPZ applies only to clients with that tag [tested]. Block lists handed over as DNS data fit this exactly: one RPZ file per list.
  - `unbound-control auth_zone_reload <rpz>` re-reads a changed RPZ file without touching the cache [tested].
  - `view_local_zone`/`view_local_data` add or remove single entries in a view at runtime [tested].
  - RPZ needs `module-config: "respip …"`.
- **Logging Untrusted's lookups:** `local-zone: "." inform` with `local-zone-tag: "." "untrusted"` logs only tagged clients. Each line names the client IP and port, the name and the type, e.g. `info: . inform 192.0.2.7@43207 b.example.com. A IN`. Cache hits are logged too [tested]. Untagged clients are not logged [tested].
- **Learning addresses from answers:** Unbound's `ipset` module writes only to legacy ipset, not to nftables sets, and Debian doesn't build it. Debian does build dnstap (`--enable-dnstap`, socket `/run/dnstap.sock`). With `dnstap-log-client-response-messages`, the HAL could receive every answer over a frame-streams socket and fill nftables sets itself [from docs and `unbound -V`; not tested]. https://github.com/NLnetLabs/unbound/blob/release-1.26.2/ipset/ipset.c#L158

### Policy per client

- **Per listener:** `interface-tag`, `interface-view` and `interface-action` take `<address>[@port]` [tested].
  - **Any `access-control*` line that covers a client overrides all `interface-*` options for it** (man page, and [tested]). So the LAN must not have a covering `access-control:` line; allow each listener with `interface-action: … allow` instead.
  - **`interface-*` doesn't work on loopback addresses**, because 127.0.0.0/8 is implicitly covered by the default access control (man page, and [tested]).
- **Per source IP:** `access-control-tag` and `access-control-view` [tested].

### Changing the mapping at runtime

- **`unbound-control fast_reload`** re-reads `access-control*`, `interface-action/tag/view`, views, local zones, RPZ and forwards, and keeps the cache. Moving a client from the `untrusted` tag to the `kids` tag took 1.6 ms; afterwards the client's cached names were still answered from cache with no upstream query, its lookups were no longer logged, and the `kids` RPZ applied [tested].
  - The man page calls `fast_reload` **experimental**.
  - Changing `define-tag` drops in-flight queries, unless tags are only appended.
- **`reload_keep_cache`** also kept the cache [tested]. A plain `reload` lost it [tested].
- **New listening ports need a restart.** `fast_reload` refuses an `interface:` change. **`reload_keep_cache` with a new `interface:` killed Unbound**: "cannot update ACL on non-configured interface … fatal error: Could not setup interface control list" [tested]. So with a listener per group, the ports must be bound at start, as a fixed pool larger than the number of groups. The right pool size is [unverified].
- `dump_cache`/`load_cache` exist, but the man page says loading is "to aid with debugging".

### Control interface from Rust

- Debian ships `remote-control` on the Unix socket `/run/unbound.ctl` (`/etc/unbound/unbound.conf.d/remote-control.conf`).
- On a Unix socket the protocol is plain text: the line `UBCT1 <command>`, answered in text (`daemon/remote.c`, around L4312–4347). A Rust process can speak it directly with `tokio::net::UnixStream`, or run `unbound-control`. Bulk commands (`local_datas`, `view_local_datas`) read the rest of the stream. https://github.com/NLnetLabs/unbound/blob/release-1.26.2/daemon/remote.c#L4337
- Statistics come from `stats_noreset`.

### Memory and CPU

- About 11–13 MB resident after start and a few queries, one thread, default caches [tested]. It grows towards the configured cache sizes.
- No NUC measurement exists. A household's query rate is tiny next to what one Unbound thread is built for, so CPU should not matter [unverified].

### Security record and maintenance

- **Debian:** DSAs for Unbound: one in 2024, two in 2025 and three in 2026 (DSA-6304-1 on 2026-05-27, DSA-6507-1 on 2026-09-19, DSA-6581-1 on 2026-10-23). The tracker lists 49 CVEs with 2026 IDs, all fixed in trixie. Debian rebased stable from 1.22.0 to 1.26.x through these. DSA-6581-1 came two days after upstream's 1.26.2 (2026-10-21). https://security-tracker.debian.org/tracker/source-package/unbound · https://salsa.debian.org/security-tracker-team/security-tracker/-/raw/master/data/DSA/list
- **Upstream:** NLnet Labs, a non-profit. Six releases in 2026 and five in 2025. Since 2025, two developers wrote about 92% of the commits (688 of 744). https://github.com/NLnetLabs/unbound/releases
- **Debian packaging:** a packaging team with two named uploaders.

## 2. dnsmasq's DNS (2.91)

- **The alpha's needs:** it can do them. `server=` and the D-Bus `SetServers` method change the upstream servers at runtime. `host-record=` answers `router.home.arpa`. A separate instance with `address=/#/<appliance>` and `local-ttl=0` answers everything for captive devices. https://manpages.debian.org/trixie/dnsmasq-base/dnsmasq.8.en.html · https://thekelleys.org.uk/gitweb/?p=dnsmasq.git;a=blob;f=dbus/DBus-interface;hb=v2.91
- **Policy per client:** none. Tags in dnsmasq select DHCP options, not DNS policy. Each group would need its own instance on its own port, each with its own cache. `log-queries` per instance would cover Untrusted.
- **Runtime changes:** SIGHUP "clears its cache" and re-reads hosts files; configuration lines need a restart. So a block-list change costs that group's cache.
- **Addresses from answers:** `--nftset=/<domain>/4#inet#<table>#<set>` fills nftables sets natively. It is the only candidate that does so.
- **Memory:** about 2 MB resident [tested].
- **Security and maintenance:** see section 6. Every 2026 CVE except the DHCPv6 and TFTP ones is in the DNS side.

## 3. Knot Resolver

### 5.7.5 (trixie)

- **Policy per client:** the `view` module matches by TSIG key, by source subnet (`view:addr`), or by destination address (`view:addr(subnet, rule, true)`), not by port. https://gitlab.nic.cz/knot/knot-resolver/-/blob/v5.7.5/modules/view/view.lua
  - A per-source rule that logged one client's lookups and a per-source `policy.suffix(policy.DENY, …)` both worked [tested].
  - Per-port policy would need custom Lua reading `req.qsource.dst_addr` [unverified].
- **Runtime changes:** each `kresd` process has a Lua console on a Unix socket (`<rundir>/control/<pid>`). Removing a view rule through it took effect at once, and cached answers stayed cached [tested]. Debian runs several `kresd@N` instances, so each change goes to every socket.
- **Cache:** LMDB on disk, shared between instances. It survived a restart of `kresd` [tested].
- **Rust:** write Lua statements to each control socket. The HAL would generate Lua code, which is fragile to get right.
- **Memory:** about 12.7 MB resident per process, plus the memory-mapped cache file [tested].
- **Security in Debian:** one DSA in 2024 (DSA-5633-1), none in 2025–2026. But **trixie is still at 5.7.5 (2025-04-24)**. Upstream has since released 5.7.6, 5.7.7, 5.7.8 and 5.7.9 (2026-10-22), with security fixes for crashes (denial of service) and DNSSEC correctness. They carry no CVE IDs, so the Debian tracker has nothing to track, and none of them reached trixie. https://gitlab.nic.cz/knot/knot-resolver/-/blob/v5.7.9/NEWS · https://security-tracker.debian.org/tracker/source-package/knot-resolver
- **Upstream:** CZ.NIC. 5.x is a "longterm support" branch (NEWS heading); its end date is [unverified].

### 6.x (not in trixie)

- 6.5.1 (2026-10-22) is in forky and sid only. Using it on trixie means CZ.NIC's own repository, outside Debian security support.
- **Policy per client:** views match `subnets`, `dst-subnet` and `protocols`, and set `tags`. Tags then select `local-data` rules and RPZ. No port matching. https://www.knot-resolver.cz/documentation/latest/config-views.html
- **Control:** a manager process with an HTTP API on a Unix socket, YAML configuration, `kresctl`. A reload restarts workers one at a time; the LMDB cache should survive that, as in 5.x [unverified for 6.x].
- **Security:** CVE-2026-66374, remote code execution in the DNS-over-QUIC path, fixed in 6.4.1 (2026-07-22). https://security-tracker.debian.org/tracker/CVE-2026-66374
- **Cadence:** about one 6.x release a month in 2026.

## 4. PowerDNS Recursor 5.4.9 (trixie-security)

- **Policy per client:** a Lua `gettag` hook sees each query's source and local address and returns a packet-cache tag and a list of policy tags. `preresolve` and `prerpz` then act on the tags [tested].
  - **RPZ `tags:` is not a filter.** It adds tags to queries that the policy matched (`mergePolicyTags`, `filterpo.cc` L832). A "kids" RPZ blocked every client until a `prerpz` hook called `dq:discardPolicy("kids")` for clients without the tag [tested]. https://github.com/PowerDNS/pdns/blob/rec-5.4.9/pdns/recursordist/filterpo.cc#L832
  - **The packet cache leaks between groups unless each group gets its own packet-cache tag.** With the same tag (0) for everyone, a blocked answer for one group was served to an unblocked client [tested]. With distinct tags per group it was not [tested].
  - Per-port mapping through `gettag`'s local address is [unverified].
- **Runtime changes:** `rec_control reload-lua-script` swapped the group mapping, and cached names stayed cached [tested]. `reload-zones`, `reload-yaml` and `reload-acls` exist.
- **Logging:** `pdnslog()` from Lua logged only Untrusted [tested]. Protobuf export with `taggedOnly` sends only tagged queries as structured messages [from docs]. https://github.com/PowerDNS/pdns/blob/rec-5.4.9/pdns/recursordist/docs/lua-config/protobuf.rst
- **Rust:** an HTTP JSON API (`webservice`) for statistics, cache flushes and some settings, plus `rec_control`. Policy itself lives in Lua.
- **Memory:** about 33 MB resident, six threads [tested].
- **Security in Debian:** three DSAs in 2024, three in 2025 and six in 2026. The tracker lists 30 CVEs with 2026 IDs.
  - **Debian ended pdns-recursor security support in bookworm early**, in DSA-6045-1 (2025-10-29): the fixes were "too intrusive to be backported". https://lists.debian.org/debian-security-announce/2025/msg00211.html
  - In trixie, DSA-6630-1 (2026-11-14) moved stable from 5.2 to **5.4.9**, a new major release, because upstream supports only the latest train fully. https://security-tracker.debian.org/tracker/DSA-6630-1
- **Upstream:** PowerDNS (Open-Xchange). A major release every six months; the previous train gets critical fixes for a year, then nothing. https://docs.powerdns.com/recursor/appendices/EOL.html

## 5. Others considered

- **BIND 9.20.30:** views with `match-clients`/`match-destinations`, RPZ per view, and `dnstap` per view. `rndc` for control. Each view has its own cache unless `attach-cache` is used. Whether `rndc reconfig` keeps caches when only an ACL changes is [unverified]. About 30 MB resident and 98 threads on the 32-core host [tested]. Six DSAs in 2026. Heavier than needed for a household.
- **dnsdist 2.1.4:** a DNS front end, not a resolver. It can look up a client's MAC in the kernel neighbour table and match rules on it (`dnsdist-mac-address.cc`, `getMACAddress` in `misc.cc`). That duplicates what the nftables redirect already does, at the cost of a second daemon. https://github.com/PowerDNS/pdns/blob/dnsdist-2.1.4/pdns/dnsdistdist/dnsdist-mac-address.cc
- **systemd-resolved:** a local stub, with no policy per client.
- **hickory-dns 0.24.4:** written in Rust, but its recursive resolver is young, and the trixie release notes limit security support for Rust packages [unverified for this package]. Not credible yet.
- **Not in Debian:** AdGuard Home, Pi-hole FTL, Blocky, CoreDNS. Out by the packages-from-Debian rule.

## 6. dnsmasq's footing

### The incident

- **2026-05-11:** CERT released six CVEs at once: CVE-2026-2291, -4890, -4891, -4892, -4893 and -5172. The upstream author called them "long-standing bugs which apply to pretty much all non-ancient versions". They had been pre-disclosed to vendors. https://lists.thekelleys.org.uk/pipermail/dnsmasq-discuss/2026q2/018471.html
  - **DNS:** heap overflow in name parsing, allowing cache poisoning (2291, CVSS 7.3); two DNSSEC crashes (4890, 4891); a client-subnet check bypass (4893); an out-of-bounds read in response parsing (5172).
  - **DHCPv6:** CVE-2026-4892 (CVSS 8.4), an overflow in the root-privileged `dhcp-script` helper with a long DHCPv6 client ID. DHCPv4 client IDs are too short to overflow it (the fix caps the hex dump at 100 bytes; a DHCPv4 client ID is at most 255 bytes, 765 hex characters, against a 5131-byte buffer). https://thekelleys.org.uk/gitweb/?p=dnsmasq.git;a=commit;h=10e6b5b83e80749cba7b090d7780b29f908f0571
  - **No DHCPv4 issue** was in the batch.
- **Cause:** the author describes "a revolution in AI-based security research", with many duplicate reports over the preceding months.
- **More followed:** CVE-2026-12725 and -12969 (DNS; published from 2026-06-22), then CVE-2026-93006 to -93011 (published 2026-10-29), then CVE-2026-133730 (DHCPv6 relay use-after-free, CVSS 7.5, published 2026-11-20). https://www.cve.org/CVERecord?id=CVE-2026-93007 · https://www.cve.org/CVERecord?id=CVE-2026-133730

### How upstream responded

- **Same day:** patches for each CVE (https://thekelleys.org.uk/dnsmasq/CVE/), a patched `2.92rel2` and fixes in git.
- **2026-06-04:** release 2.93, 24 days later. https://thekelleys.org.uk/dnsmasq/
- **Since then:** 47 commits after 2.93, including the October fixes, but **no release**; 2.93 is still the latest.
- **2026-11-25, a new process:** fixes are committed to git in public, without embargo, as soon as the reporter agrees. CVEs come afterwards and are mapped to commits. Embargo and a coordinated release only for "catastrophic" bugs. The author writes: "I'm not currently keeping on top of the flow, partly for personal reasons and partly because dealing with and fixing such reports is hard and unrewarding work." https://lists.thekelleys.org.uk/pipermail/dnsmasq-discuss/2026q4/018646.html

### How Debian responded

- **The May batch:** DSA-6264-1 on 2026-05-11, the day of disclosure, for bookworm and trixie (2.91-1+deb13u1, prepared under embargo on 2026-05-02). Bullseye LTS got DLA-4625-1. https://lists.debian.org/debian-security-announce/2026/msg00175.html
- **CVE-2026-12725 and -12969:** not a DSA. They came in the Debian 13.7 point release on 2026-09-12 (2.91-1+deb13u2), about 11 weeks after publication. https://www.debian.org/News/2026/20260912
- **The October batch:** CVE-2026-93007, -93008, -93009, -93011 and -133730 are **still open in trixie** on 2026-11-30, a month after publication. -93009 and -93011 are marked `no-dsa` (minor). dnsmasq is not on the security team's `dsa-needed` list, so these will probably wait for a point release [inferred]. https://security-tracker.debian.org/tracker/source-package/dnsmasq · https://salsa.debian.org/security-tracker-team/security-tracker/-/raw/master/data/dsa-needed.txt
- **Debian carries only CVE patches.** Upstream's non-CVE hardening fixes are absent from trixie, among them DHCPv4 ones from March 2026 (an off-by-one in the BOOTP filename field, a parse check in the lease file). https://sources.debian.org/src/dnsmasq/2.91-1+deb13u2/debian/patches/
- **Packaging:** the upstream author is the Debian maintainer, with one Debian uploader.

### The maintainer situation

- **One committer.** Every commit from 2023 to 2026 was committed by the upstream author. He wrote 62 of 72 commits in 2023, 98 of 118 in 2024, 134 of 158 in 2025 and 97 of 145 in 2026 so far. Others send patches by mail; a Pi-hole developer is the most frequent in 2026. [tested: `git log` of `https://thekelleys.org.uk/git/dnsmasq.git`]
- **Activity is up, not down:** 145 commits in 2026, the most recent on 2026-11-25.
- **No issue tracker:** only the mailing list. In the November thread a contributor asked for one, mentioning a patch waiting for weeks.
- **One release a year** before 2026 (2.90 in February 2024, 2.91 in March 2025, 2.92 in January 2026).

### Is anyone moving away?

- **OpenWrt:** no. `dnsmasq` is still in `DEFAULT_PACKAGES.router`, with `odhcpd-ipv6only` beside it. Its package saw seven commits in October and November 2026, including CVE cherry-picks and tighter sandboxing. odhcpd can serve DHCPv4 through `maindhcp`, off by default. https://github.com/openwrt/openwrt/blob/main/include/target.mk#L52-L60 · https://github.com/openwrt/openwrt/commits/main/package/network/services/dnsmasq · https://openwrt.org/docs/techref/odhcpd
- **Pi-hole:** no. FTL v6.9 (2026-11-11) still embeds dnsmasq and pulled in upstream's October fixes. https://github.com/pi-hole/FTL/tree/master/src/dnsmasq
- **NetworkManager:** still runs dnsmasq for shared connections and offers it as a DNS plugin. It has also gained a `dnsconfd` DNS plugin, an alternative rather than a replacement. https://gitlab.freedesktop.org/NetworkManager/NetworkManager/-/tree/main/src/core/dns
- **Distributions:** Debian forky/sid, Fedora, NixOS and openSUSE carry 2.93 (versions from the earlier base-OS research).
- No project announcing a move away from dnsmasq was found.

### Is a DHCP-only instance (`port=0`) exposed?

- The man page: port zero "completely disables DNS function, leaving only DHCP and/or TFTP". So every DNS CVE is out of reach.

| CVE (2026) | Area | trixie | Reaches a DHCPv4-only `port=0` instance? |
|---|---|---|---|
| 2291, 4890, 4891, 4893, 5172 | DNS, DNSSEC | fixed (DSA-6264-1) | no |
| 4892 | DHCPv6 client ID in `dhcp-script` helper | fixed (DSA-6264-1) | no: DHCPv6 and `dhcp-script` only |
| 6507 | DHCPv4 `--dhcp-split-relay` | not affected (code from 2.92) | no |
| 12725, 12969 | DNS, DNSSEC | fixed (13.7) | no |
| 93006 | TFTP | not affected | no |
| 93007, 93008, 93011 | DNS over TCP, CNAME caching, DNSSEC | **open** | no |
| 93009 | DHCPv6 FQDN option | **open**, no-dsa | no: DHCPv6 only |
| 93010 | DHCPv4 leasequery | not affected (code from 2.92) | no |
| 133730 | DHCPv6 relay | **open** | no: DHCPv6 relay only |

- **So none of the 16 CVEs of 2026 reaches a DHCPv4-only instance on trixie**, as long as it runs without DHCPv6, relay, TFTP, leasequery and `dhcp-script` (lease events over D-Bus instead).
- **What remains:** non-CVE DHCPv4 fixes not in trixie (above), and the risk that the next AI-found batch hits DHCPv4.

## Comparison

| | Unbound 1.26.2 | dnsmasq 2.91 DNS | Knot Resolver 5.7.5 | PowerDNS Recursor 5.4.9 |
|---|---|---|---|---|
| In trixie main | yes | yes | yes, lags upstream security fixes | yes, rebased to new majors |
| Captive (all names, TTL 0) | view with `redirect` [tested] | separate instance | Lua policy | Lua `preresolve` |
| Policy per listener port | `interface-tag/view` [tested] | one instance per port | destination address only | [unverified] |
| Policy per source IP | `access-control-tag/view` [tested] | no | `view:addr` [tested] | `gettag` [tested] |
| Block lists as DNS data | RPZ with `tags:` [tested] | `address=`/hosts files | RPZ via policy | RPZ plus a `prerpz` hook [tested] |
| Log one group's lookups | tagged `inform` [tested] | per instance | Lua [tested] | Lua or protobuf `taggedOnly` |
| Remap keeping the cache | `fast_reload` (experimental) [tested] | no (restart) | Lua console [tested] | `reload-lua-script` [tested] |
| New listener without restart | no; Unbound died [tested] | no | [unverified] | [unverified] |
| Fill nftables sets from answers | via dnstap to the HAL [unverified] | `--nftset` | [unverified] | Lua [unverified] |
| Control from Rust | text over Unix socket | D-Bus, signals | Lua over Unix sockets | HTTP API, `rec_control`, Lua |
| Idle RSS [tested] | ~11–13 MB | ~2 MB | ~13 MB per process + LMDB | ~33 MB |
| Debian DSAs 2024/2025/2026 | 1 / 2 / 3 | 0 / 0 / 1 | 1 / 0 / 0 | 3 / 3 / 6 |
| Upstream | NLnet Labs, ~6 releases a year | one author, ~1 a year | CZ.NIC, 5.x longterm | PowerDNS, a major every 6 months |

## What the researcher recommends, for the grilling to weigh

1. **Resolver: Unbound from trixie main, for both the alpha and map 4.** It is the only candidate that does every listed need natively and was shown to keep its cache while groups change. Debian follows its upstream closely.
2. **Groups by listener port, not by source IP.**
   - Bind a fixed pool of ports at start, one per access group with room to spare, all on a LAN address (not loopback).
   - Give each port `interface-action: allow` plus its group's `interface-tag`/`interface-view`. Write no `access-control` line that covers LAN clients.
   - nftables redirects each group's DNS by `ether saddr` to its port. Moving a device never touches Unbound.
   - Change a group's own policy with `fast_reload`, `view_local_*` or `auth_zone_reload`. Add ports only at a restart.
3. **The alpha:** port 53 for normal groups; a captive port whose view redirects `.` to the appliance at TTL 0 and also answers `router.home.arpa`; `unbound-control forward` on each WAN lease change.
4. **Map 4:** one RPZ file per block list, tagged per group; a tagged `inform` zone for Untrusted's log; dnstap into the HAL for learning addresses, to be proven first.
5. **Alternatives:** dnsmasq's DNS would do the alpha but not map 4 without one instance per group. Knot 5 works but is driven by generated Lua, and trixie lags its security fixes. Knot 6 isn't in Debian 13. PowerDNS is capable, but has the packet-cache pitfall, Lua for all policy, and an unsteady record of Debian support.
6. **dnsmasq as the DHCP server stays on acceptable footing**, as a DHCPv4-only `port=0` instance with no DHCPv6, relay, TFTP, leasequery or `dhcp-script`. In that shape none of 2026's CVEs reached it.
   - The footing is thin: one committer who says he is behind, no releases since June, and Debian slow on the October batch.
   - So pin that shape down in the HAL, watch the tracker for DHCPv4 entries, and keep Kea 3.0 as the known fallback ([#67](https://github.com/aquamoth/wrenway/issues/67)).

## Still unverified

- The nftables redirect to a group's port, end to end with Unbound's `interface-view`. Only queries sent straight to the ports were tested.
- `fast_reload` under real load, on trixie's 6.12 kernel; upstream calls it experimental.
- How many listening ports Unbound handles well, and the right pool size.
- dnstap from Unbound into a Rust HAL: the socket handshake, a crate to parse it, and the cost of streaming every answer.
- Log volume of a tagged `inform` zone for a busy Untrusted device, and where the HAL reads it (journal or `logfile`).
- CPU of each candidate on a NUC-class box.
- PowerDNS policy per listener port through `gettag`'s local address.
- Whether BIND keeps caches across `rndc reconfig`, and whether Knot 6 keeps its cache across a manager reload.
- When Debian will ship the October dnsmasq fixes, and the end date of Knot Resolver 5.x.
- Every [tested] item on a real trixie host with its own kernel, not in a container on a 7.0 kernel.
