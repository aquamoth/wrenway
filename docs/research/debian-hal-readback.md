# How the Debian HAL reads back each area

Findings and a recommended design for [Research: how the Debian HAL reads back each area](https://github.com/aquamoth/wrenway/issues/78), on the map [Map: the Debian HAL on the first platform](https://github.com/aquamoth/wrenway/issues/65). `docs/design/hal.md` already settles the rule: the HAL reads the real state back, compares it parsed (never as text), converges it back and reports it on the observation stream. This document says how, area by area, for contract v9 ([#70](https://github.com/aquamoth/wrenway/issues/70)) and the packages of [#71](https://github.com/aquamoth/wrenway/issues/71).

## How this was researched

- **Sources:** systemd at tag v257 (man pages and source), Linux at v6.12, and the trixie packages from sources.debian.org: nftables 1.1.3-1, dnsmasq 2.91-1+deb13u2, Unbound 1.26.2-0+deb13u1. Also iproute2 at v6.15.0, Unbound at `release-1.26.2`, and the `nftables` crate 0.6.3.
- **Earlier research:** [`research/debian-hal-mechanisms`](https://github.com/aquamoth/wrenway/blob/research/debian-hal-mechanisms/docs/research/debian-hal-mechanisms.md), [`research/dns-resolver-and-dnsmasq`](https://github.com/aquamoth/wrenway/blob/research/dns-resolver-and-dnsmasq/docs/research/dns-resolver-and-dnsmasq.md) and [`research/hal-prior-art`](https://github.com/aquamoth/wrenway/blob/research/hal-prior-art/docs/research/hal-prior-art.md).
- **[tested]:** run in two places, both on the host's 7.0 kernel, **not trixie's 6.12**:
  - an unprivileged user and network namespace (`unshare -rn`) with the host's older userland (nft 1.0.9, iproute2 6.1);
  - a throwaway `debian:trixie` container (Debian 13.8: nft 1.1.3, iproute2 6.15.0, Unbound 1.26.2), removed afterwards.
- **[from source]:** read in upstream code at the named tag, not run.
- **[unverified]:** not confirmed.
- **Decisions:** the choices that are easy to change later are made here, as recommendations. They are marked "Recommended".

## The design in short

- **What:** each area is read back through the tool that owns it, into small Rust types that hold only the compared fields. Counters, handles, statistics and lifetimes are never compared.
- **Against what:** data (set elements, addresses, ports, rates, forwarders) against the desired state. Rule shapes against a **baseline**: nft's own listing, taken right after the HAL's last convergence.
- **When:** right after each convergence; every 30 seconds; at once on an nftables change; and on the link events the HAL already follows.
- **Then:** converge the area back at once, then send one `drift` observation. The core logs it, for the alpha.
- **Restarts:** every daemon reads all of the HAL's state from files in `/run`, so a restart loses nothing. The HAL notices a restart by the unit's `InvocationID`.
- **The image needs three small settings** (last section of the design).

## Shared rules for every area

- **Parse into small types, ignore the rest.** Each readback goes into a `serde` struct with only the compared fields. `serde` skips unknown fields by default, so counters, handles and statistics fall away by themselves. This is how nmstate verifies: it compares only the keys it set (prior-art research, "Verify").
- **Data is compared with the desired state.** Sets are compared as sets (`BTreeSet`), so order never matters. Hardware addresses are lowercased first.
- **Rule shapes are compared with a baseline, not with what the HAL wrote.** nft rewrites rules when it loads them [tested, nft 1.1.3]:
  - it drops `meta l4proto udp` in front of `udp dport 53`;
  - it sorts anonymous sets (`{443, 80}` lists as `{80, 443}`);
  - it turns `ct state in {related, established}` into `==` with a sorted set;
  - it lowercases MACs and fills in `counter` values.
  - So after each convergence the HAL lists the ruleset once and keeps it, minus handles and counter values, as the baseline. Later readbacks are nft output against nft output, so they are equal unless something changed.
  - The prior-art research found the same trap with `meta hour` (P1): a text diff reports false drift.
- **The HAL owns everything in its domains.** Recommended, with no exceptions:
  - the whole nftables ruleset, every table of every family;
  - every routing rule except the kernel's three (priorities 0, 32766, 32767);
  - every file in `/run/systemd/network`, and its own dnsmasq and Unbound configuration files.
  - Anything else found there is drift and is removed. One `drop` in a foreign table is final ("P4" in the prior-art research), so a foreign table can't simply be ignored.
- **The files the HAL wrote are compared too.** They are parsed into an ordered list of (section, key, value), ignoring comments and blank lines. A file edited by hand but not loaded yet is drift as well: it would take effect at the next reload or restart.
- **Nothing is kept between boots.** The desired state and the baselines live in the HAL's memory. An area is read back only once the core has applied it since the HAL started.
- **Readback and convergence of an area run in one task**, one after the other, so a readback never sees a half-applied state.

## Networks: the WAN and the LAN subnet

What the HAL reads, and through which interface:

- **Routing rules:** `ip -j -N rule show`. With `-N`, `table` and `protocol` come as numbers, but still as JSON strings (`"table":"101"`) [tested, iproute2 6.1 and 6.15].
  - Matches when the set of (priority, `oif`, `iif`, table) equals the HAL's rules: the one rule that picks the WAN, plus one `oif` rule per port. The kernel's three default rules are expected too. Any other rule is drift.
- **The LAN address:** `ip -j addr show dev <bridge>`.
  - Matches when the bridge has exactly one IPv4 address, and its `local` and `prefixlen` are the LAN address and prefix.
  - Ignored: lifetimes, `label`, flags, and IPv6 link-local addresses (IPv6 is off).
- **networkd's own view:** `org.freedesktop.network1.Manager.Describe()` over D-Bus (`zbus`), which returns JSON.
  - Matches when every port and the bridge has `NetworkFile` equal to the HAL's file and `AdministrativeState` equal to `configured`.
  - `configuring` means not yet: check again on the next tick. `failed`, `unmanaged`, or another file means drift.
  - Describe has no bridge-master field [from source: the keys in [`networkd-json.c`](https://github.com/systemd/systemd/blob/v257/src/network/networkd-json.c)], so membership comes from `ip` (next section).
- **The files:** `/run/systemd/network/*`, parsed and compared with the HAL's rendering. A file that isn't the HAL's is drift.

Converging back: rewrite the files, `networkctl reload` (D-Bus `Reload`), and re-add the rules.

**A networkd trap the image must close (recommended):**

- By default, networkd v257 removes rules it didn't make **every time it configures any link**, not only when it starts.
  - `link_configure()` calls `link_drop_unmanaged_config()`, which calls `link_drop_routing_policy_rules()`. That function removes every rule no active `.network` file asks for. [from source: [networkd-link.c L1089–1103 and L1153–1162](https://github.com/systemd/systemd/blob/v257/src/network/networkd-link.c#L1089-L1162), [networkd-routing-policy-rule.c L803–860](https://github.com/systemd/systemd/blob/v257/src/network/networkd-routing-policy-rule.c#L803-L860)]
  - So with the default, a port joining the bridge, or a USB NIC replugged, would delete the HAL's WAN rule.
  - With `ManageForeignRoutingPolicyRules=no`, networkd ignores rules it didn't make ("Ignoring received"), so it never removes them. [from source: [L1262](https://github.com/systemd/systemd/blob/v257/src/network/networkd-routing-policy-rule.c#L1262); [networkd.conf(5)](https://github.com/systemd/systemd/blob/v257/man/networkd.conf.xml#L75-L83)]
- **Recommended:** the image ships a `networkd.conf` drop-in with `ManageForeignRoutingPolicyRules=no`. The HAL adds no routes, so `ManageForeignRoutes=` keeps its default.
- networkd leaves the HAL's managed neighbour entries alone: it tracks only `NUD_PERMANENT` ones [from source: [networkd-neighbor.c L561–567](https://github.com/systemd/systemd/blob/v257/src/network/networkd-neighbor.c#L561-L567)].

**Verifying after a convergence:** networkd applies files asynchronously. So the HAL waits until `AdministrativeState` is `configured` before it compares, within the core's time limit for the call. The property emits `PropertiesChanged` [from source: [networkd-link-bus.c L712](https://github.com/systemd/systemd/blob/v257/src/network/networkd-link-bus.c#L712)].

## The bridge membership

- **Reads:** `ip -j link show master <bridge>` gives the bridged interfaces, with `"master":"<bridge>"` on each [tested]. The HAL maps names back to port numbers through its port table (port 2 by USB path, [#69](https://github.com/aquamoth/wrenway/issues/69)).
- **Matches when** the bridged ports equal the served ports (the DHCP area's ports, minus the WAN), and no other port has a `master`.
- **Ignored:** STP and bridge-port details (`-d` output), MTU, flags.
- A port joining or leaving the bridge sends a link message [tested with `ip monitor`]. The HAL already follows link messages for carrier, so it sees these too.

## Reachability: groups, captive, paused and the black hole

All of it is in nftables: the inet table, the netdev table (black hole) and the bridge table.

- **Reads:** one `nft -j list ruleset`, which covers every family. It took about 5 ms with 1000 set and map elements on a fast desktop [tested, nft 1.1.3].
- **Matches when:**
  - **tables:** exactly the HAL's tables, by family and name;
  - **chains:** name, `type`, `hook`, `prio`, `policy` and `dev` equal the baseline;
    - nft prints `"policy": "accept"` even where none was set [tested];
    - nft 1.1.3 prints `dev` as a string for one device and an array for several; nft 1.0.9 omits it [tested];
  - **rules:** each chain's rules, in order, equal the baseline;
  - **set and map elements:** equal the desired state, compared as sets:
    - the group map (hardware address to `jump` chain);
    - paused, captive and black-holed addresses;
  - **named counters:** they exist, by name.
- **Ignored:** `handle` everywhere, packet and byte counts everywhere, `metainfo`, and the order of objects in the listing. nft 1.0.9 and 1.1.3 list objects in different orders [tested].
- **Element forms to parse** [tested]:
  - a plain set: bare values (`"elem": ["02:00:00:00:00:66"]`);
  - a set with per-element counters: `{"elem": {"val": "02:…", "counter": {…}}}`;
  - a map: `[key, value]` pairs, such as `["02:…", {"jump": {"target": "g_home"}}]`.

**In Rust (recommended):**

- The HAL keeps writing through the `nftables` crate, as #71 decided.
- It reads back into its own minimal `serde` types, with each rule's `expr` kept as `serde_json::Value`.
- Before comparing, it removes `handle`, turns `{"counter": {"packets": …, "bytes": …}}` into `{"counter": null}`, and takes `val` out of element objects. Then a plain `==` does the job.
- Why not the crate's own types: its `Chain.dev` is `Option<Cow<str>>`, which can't read the array form [from source: `nftables` 0.6.3 `schema.rs`].

**A kernel 6.12 trap:**

- When a device disappears (a USB NIC replugged, [#69](https://github.com/aquamoth/wrenway/issues/69)), 6.12 changes the netdev chains hooked on it:
  - a chain hooked only on that device is deleted;
  - a chain on several devices just drops that one.
  - [from source: [nft_chain_filter.c L321–353](https://elixir.bootlin.com/linux/v6.12/source/net/netfilter/nft_chain_filter.c#L321), `__nft_release_basechain` in nf_tables_api.c]
- Nothing is sent to nftables listeners, so no event shows it [from source].
- On 7.0 the chain stays and hooks the new device by its name [tested].
- So on trixie the black hole on a replugged port is gone until the HAL converges again. The link message for the new port therefore triggers a firewall readback (see "When the HAL reads back").

**Captive** also lives in Unbound's captive view (see the resolver section) and in the redirect rules, which are part of the rules above.

## Internet off

- **Reads:** the same `nft -j list ruleset`. The area is one set, holding the groups whose internet is off.
- **Matches when** its elements equal the desired groups whose `until` hasn't passed.
- **Recommended:** keep `until` on the HAL's own timer, not as nft element timeouts.
  - nft timeouts count on the kernel's monotonic clock, while `until` is a time by the HAL's clock. A clock jump at boot would put them apart [inferred].
  - Readback would also have to ignore `expires`, which changes every second.
  - With the HAL's timer, the readback is plain membership. When the timer removes a group, that is the HAL's own convergence, and it renews the baseline.

## Rate limits

- **Reads:** on the bridge (download) and on the WAN port (upload): `tc -j qdisc show dev X`, `tc -j class show dev X` and `tc -j filter show dev X`. The nft side of it (`meta priority` and the marks) is in the firewall readback.
- **Matches when:**
  - **qdiscs:** the root is `kind: htb`, `handle: "1:"`, with the HAL's `options.default`. There is one `fq_codel` leaf per class, whose `parent` is that class.
  - **classes:** `handle`, `root` or `parent`, `rate` and `ceil` equal the desired ones.
    - `rate` and `ceil` are in **bytes per second**, so kbit/s × 125. 2000 kbit read back as `250000` [tested, iproute2 6.15].
  - **filters:** only the entries that have `options`. The bare entry per `pref` is the chain head [tested]. For each: `kind: fw`, `options.fw.mark`, `options.classid`, `pref` and `protocol`.
- **Ignored:** `burst`/`cburst` (worked out by tc), `prio`, `leaf`, `refcnt`, `direct_packets_stat`, fq_codel's defaults, and all statistics. Never pass `-s`.
- **This needs trixie's iproute2 6.15** [tested]:
  - 6.1 prints classes as text even with `-j`, and invalid JSON for `fw` (`"options":{handle 0x10 classid 1:10 }`).
  - 6.15 prints both as valid JSON. [from source: [f_fw.c at v6.15.0](https://git.kernel.org/pub/scm/network/iproute2/iproute2.git/tree/tc/f_fw.c?h=v6.15.0)]
- **What resets it:** a device that is recreated loses its qdiscs, and so does a `tc qdisc del` by hand. Both make a readback fail, and the HAL rebuilds the area.

## DHCP: dnsmasq

- **No D-Bus method reads dnsmasq's configuration or leases back.** It offers `GetVersion`, `SetServers…`, `AddDhcpLease`, `DeleteDhcpLease` and metrics, plus the three lease signals. [from source: [DBus-interface, 2.91](https://sources.debian.org/src/dnsmasq/2.91-1%2Bdeb13u2/dbus/DBus-interface/)]
- **So the HAL reads two things:**
  1. **Its configuration file in `/run`**, parsed into (key, value) lines and compared with the rendering.
     - This also enforces #71's locked shape at run time: a hand-added `dhcp-script`, `enable-tftp`, DHCPv6 range or relay line is drift.
  2. **Its unit**, over D-Bus (`org.freedesktop.systemd1.Unit`):
     - `ActiveState` must be `active`;
     - `InvocationID` must be the one from when the HAL last started it. [from source: both emit change signals, [dbus-unit.c L883 and L937](https://github.com/systemd/systemd/blob/v257/src/core/dbus-unit.c#L883)]
- **The rules:**
  - The file differs: rewrite it, then restart dnsmasq.
  - A new `InvocationID` with the right file: a restart, not drift. Read the lease file again, as at start, since D-Bus doesn't replay leases.
  - The unit failed: restart it. If it fails again, report the drift with `repaired: false`.
- The served ports are bridge membership (networks), and the range follows the LAN subnet. dnsmasq itself has nothing else to compare.

## The resolver's forwarders: Unbound

The resolver is a standing HAL rule ([#70](https://github.com/aquamoth/wrenway/issues/70)), not an area. It is read back like one.

- **Reads:** Unbound's control socket. It speaks plain text (`UBCT1 <command>`), so the HAL can talk to it directly or run `unbound-control`.
  - **`forward`** with no arguments prints the root forwarders, space-separated, or `off (using root hints)` [tested; from source: [remote.c L2681–2731](https://github.com/NLnetLabs/unbound/blob/release-1.26.2/daemon/remote.c#L2681-L2731)].
    - The order isn't kept: two addresses came back reversed [tested].
    - Ports aren't printed: `198.51.100.54@5353` came back as `198.51.100.54` [tested].
    - **Matches when** the set of addresses equals the WAN lease's DNS servers. `off` parses as the empty set.
  - **`list_local_data`**, keeping only `router.home.arpa.`: its `A` record is the LAN address [tested].
  - **`view_list_local_data captive`**, keeping only `.` and `router.home.arpa.`: both have an `A` record with the LAN address and TTL 0 [tested].
    - The view also lists Unbound's built-in zones (`home.arpa.`, the reverse zones, and others). They are ignored [tested].
- **The configuration file and the unit:** as for dnsmasq.
- **A restart puts the forwarders back to the file's `forward-zone`** [tested: set by `forward`, then gone after a restart].
  - **Recommended:** the HAL writes the current forwarders into its `/run` configuration as well as sending `forward`. Then a restart loses only the cache.
- **Unbound sends no event on a change.** A hand-typed `unbound-control forward …` is caught only by the timer.

## The alarm and the clock

- **Nothing to read back.**
  - The alarm is a timerfd inside the HAL.
  - Under v9 the box runs on UTC, and there is no zone and no "synced" field.
  - timesyncd has nothing that the HAL sets.
- A clock set by hand is a clock jump. The cancel-on-set timerfd already reports it as a clock reading ([#71](https://github.com/aquamoth/wrenway/issues/71)).

## Presence (not an area, but state the HAL sets)

- The managed neighbour entries vanish when a port loses carrier (earlier research, [tested]).
- The HAL already follows the neighbour stream, so it re-adds an entry when an event shows it gone. No timer is needed.

## When the HAL reads back

Recommended, as the smallest set that catches both a hand edit over the debug profile's SSH and a restart:

1. **Right after each convergence.** This is verification, not drift.
   - A mismatch fails the `apply_*` call with `HalError`, as any failed convergence does.
   - It waits for asynchronous effects first: networkd's `configured`, a unit's `active`.
   - It saves the baseline.
2. **Every 30 seconds**, every area that has been applied.
   - This is the floor that catches everything:
     - edits made with any tool, `unbound-control` included;
     - files edited but not loaded yet;
     - daemon restarts (a new `InvocationID`);
     - netlink messages lost to `ENOBUFS`.
   - The tool runs took about 10 ms in all on a fast desktop [tested]. A NUC-class box will be a few times slower [unverified], which is still far below 1% of one core.
   - The interval is one constant, easy to change.
3. **At once on an nftables change.**
   - **Why this one event:** a single command can open or close the whole box. `nft flush ruleset` opens it. The static ruleset closes it, the debug SSH included. That makes it the one drift that is a security hole or a lockout, not a slow inconvenience.
   - **How:** a `NETLINK_NETFILTER` socket bound to the group `NFNLGRP_NFTABLES`. Any message counts. The firewall is read back after 1 second without new messages.
   - **Who changed it:** each change ends in a "new generation" message that carries the PID and command name of the process behind it [from source: [nf_tables_api.c L9218–9242](https://elixir.bootlin.com/linux/v6.12/source/net/netfilter/nf_tables_api.c#L9218); tested: `# new generation 3 by process … (nft)`]. The HAL puts it in the drift's `detail`.
   - **Privilege:** joining the group needs `CAP_NET_ADMIN`, since nfnetlink doesn't let others receive [from source: [nfnetlink.c L769–774](https://elixir.bootlin.com/linux/v6.12/source/net/netfilter/nfnetlink.c#L769)]. The HAL has it.
   - **Its own changes** wake it too. The readback then finds no drift, which costs a few milliseconds.
   - This catches nothing that 6.12 does to a chain when its device disappears (above).
4. **On the link events the HAL already follows** (carrier, and a port that appears after a replug). They trigger a readback of networks, the firewall and the rate limits, after the same 1-second quiet period.

**Left out on purpose:**

- `tc monitor` (`RTNLGRP_TC`), the address and rule groups of rtnetlink, networkd's `PropertiesChanged`, and systemd's unit signals (they need `Subscribe()`, [org.freedesktop.systemd1(5)](https://github.com/systemd/systemd/blob/v257/man/org.freedesktop.systemd1.xml#L1430-L1433)).
- Each would cut the delay for a drift that is not a security hole from up to 30 seconds to about 1 second. All of them were seen working as plain monitors [tested: `ip monitor`, `tc monitor`]. Any one is easy to add later.

**A fight:** if something keeps changing the same state, the HAL converges it back each time and reports each time. PolyWAN backs off and reports an ownership conflict (prior-art research), but that is not needed for the alpha.

**On the debug image:** to experiment by hand without the HAL undoing it, stop the HAL. A manual stop isn't restarted by systemd.

## Daemon restarts

Nothing is upgraded in place on the image: `/usr` is read-only and checked by verity ([#73](https://github.com/aquamoth/wrenway/issues/73)). So a restart comes only from a crash or from a person.

| What restarts | What it loses | How the HAL notices | What the HAL does |
|---|---|---|---|
| dnsmasq | nothing: its configuration is in `/run`, its leases in `/var` | `InvocationID`, on the timer | re-reads the lease file |
| Unbound | its cache; the forwarders only if they weren't in the file (recommended above: they are) | `InvocationID`, on the timer | reads the forwarders back |
| systemd-networkd | its DHCP leases (with `KeepConfiguration=no`, the default, it drops them on stop and asks again); the HAL's rules, unless `ManageForeignRoutingPolicyRules=no` | `InvocationID`, plus the rule and link readback | re-adds anything missing; keeps a lease's first-obtained time when the address and server are the same ([#67](https://github.com/aquamoth/wrenway/issues/67)) |
| `nftables.service` | everything: `restart` and `reload` load the static ruleset, which starts with `flush ruleset`; `stop` runs `nft flush ruleset` and leaves the box open | the nftables event | converges the firewall |
| the HAL itself | its baselines and desired state (memory only) | the core reconnects | the core re-applies every area ([`hal.md`](https://github.com/aquamoth/wrenway/blob/development/docs/design/hal.md)), which rebuilds the baselines |

Sources: [Debian's `nftables.service`](https://sources.debian.org/src/nftables/1.1.3-1/debian/nftables.service/) (`ExecReload=/usr/sbin/nft -f /etc/nftables.conf`, `ExecStop=/usr/sbin/nft flush ruleset`); [`KeepConfiguration=` in systemd.network(5)](https://github.com/systemd/systemd/blob/v257/man/systemd.network.xml#L1288-L1306).

- **How the HAL notices a restart:** on each timer tick it reads `InvocationID` and `ActiveState` of the units it uses, with `Properties.Get`. No `Subscribe()` is needed for that.
- **Recommended for `nftables.service`:** an image drop-in with `RefuseManualStart=yes`, `RefuseManualStop=yes` and an empty `ExecStop=`.
  - It still loads the closed ruleset at boot, as a dependency.
  - A person's `systemctl restart`, `reload` or `stop` is refused, so the box can't be opened or locked by accident. [systemd.unit(5)](https://github.com/systemd/systemd/blob/v257/man/systemd.unit.xml#L992-L1006)
  - Nothing flushes the ruleset at shutdown either.
  - Running `nft -f /etc/nftables.conf` by hand still works, and the nftables event catches it.

## The contract addition

Recommended: fold it into contract v9, which isn't built yet, so it costs no version of its own. It is one new optional field on `Observation`, as `observation.rs` says new kinds should be:

```rust
// The HAL found the box no longer as the core last handed it, and converged it back (or tried
// to). It is about its moment, so a core that starts observing later doesn't hear it.
#[serde(default, skip_serializing_if = "Option::is_none")]
pub drift: Option<Drift>,

pub struct Drift {
    // The area that drifted, by the name of its hook: "networks", "reachability",
    // "internet_off", "rate_limits" or "dhcp"; or "standing" for the HAL's standing rules
    // (the resolver's forwarders, NAT, the box's own traffic).
    pub area: String,
    // What differed, in the HAL's words, for the log: "set paused: 02:00:00:00:00:03 missing;
    // changed by process 4242 (nft)".
    pub detail: String,
    // When the HAL saw it, by its clock.
    pub seen: Time,
    // Whether converging back worked. When it didn't, the HAL tries again at its next readback.
    pub repaired: bool,
}
```

- **One observation per area per readback** that found a difference.
- **What the core does for the alpha:** logs it, `warn` when repaired and `error` when not. Nothing is stored, and nothing is shown. Later, it can tell the owner, as adopted switches do.
- **Why report it at all**, rather than only reconverge and log in the HAL:
  - `hal.md` already says so.
  - It costs one optional field.
  - The behaviour suite plays the core over Varlink, so it can change state inside the container, then expect a `drift` observation and the state put back. That is how a HAL proves it handles drift.
- **The hardware simulator** needs nothing until a test wants it (lockstep).

## What the image needs

1. A `networkd.conf` drop-in: `ManageForeignRoutingPolicyRules=no`.
2. An `nftables.service` drop-in: `RefuseManualStart=yes`, `RefuseManualStop=yes`, `ExecStop=` (empty).
3. The HAL's Unbound configuration in `/run` carries the current forwarders.

Each is one line or one file, and easy to change.

## Questions for the owner

None.

## Still unverified

- Every [tested] item on trixie's own 6.12 kernel. Above all, that a netdev chain is released when its device goes away, which the 6.12 source says and 7.0 doesn't do.
- The readback cost on the NUC-class box.
- networkd's `Describe()` JSON and its `AdministrativeState` changes on 257.13. They were read from v257 source only. The behaviour suite can check them, with networkd in a systemd container.
- That `ManageForeignRoutingPolicyRules=no` keeps the HAL's rules across a bridge change, a replug and a networkd restart.
- Whether a networkd restart takes the bridge's LAN address away for a moment, and whether Unbound and dnsmasq, bound to it, still answer afterwards.
- That `zbus` keeps delivering dnsmasq's lease signals after dnsmasq restarts under the same well-known name. Also whether dnsmasq signals the leases it loads from its file at start.
- That two listings of a large ruleset with no change in between are always equal once handles and counters are stripped. This was seen only for small rulesets.
- The `NFNLGRP_NFTABLES` socket in Rust (`netlink-sys`): not built.
